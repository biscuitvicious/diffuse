use std::{collections::HashMap, thread::available_parallelism};

use super::*;
use crate::{counts::FileCounts, parse::parse_diff, wire::PipelineOutput};

#[test]
fn test_file_sequencer_in_order_reassembly() {
    let mut seq = FileSequencer::new();

    let make_file = |name: &str| OutputFile {
        path: PathBuf::from(name),
        old_path: None,
        old_mode: None,
        new_mode: None,
        status: crate::parse::FileStatus::Modified,
        new_line_count: 0,
        old_line_count: 0,
        new_content: Vec::new(),
        old_content: Vec::new(),
        hunks: Vec::new(),
        raw_hunks: Vec::new(),
        counts: FileCounts {
            adds: 0,
            dels: 0,
            movs: 0,
            mods: 0,
            notes: 0,
            ..Default::default()
        },
        fences: Vec::new(),
        notes: Vec::new(),
        content_runs: Vec::new(),
        is_binary: false,
        old_bytes: None,
        new_bytes: None,
        raw_source: None,
        load_state: crate::wire::FileLoadState::Loaded,
    };

    // Receive out of order: 2, 0, 1, 4, 3
    let r2 = seq.push(ProcessedFile {
        idx: 2,
        file: make_file("f2"),
    });
    assert!(r2.is_empty(), "cannot emit 2 before 0 and 1");

    let r0 = seq.push(ProcessedFile {
        idx: 0,
        file: make_file("f0"),
    });
    assert_eq!(r0.len(), 1, "emits 0 immediately");
    assert_eq!(r0[0].path, Path::new("f0"));

    let r1 = seq.push(ProcessedFile {
        idx: 1,
        file: make_file("f1"),
    });
    assert_eq!(r1.len(), 2, "emits 1 and buffered 2");
    assert_eq!(r1[0].path, Path::new("f1"));
    assert_eq!(r1[1].path, Path::new("f2"));

    let r4 = seq.push(ProcessedFile {
        idx: 4,
        file: make_file("f4"),
    });
    assert!(r4.is_empty(), "cannot emit 4 before 3");

    let r3 = seq.push(ProcessedFile {
        idx: 3,
        file: make_file("f3"),
    });
    assert_eq!(r3.len(), 2, "emits 3 and buffered 4");
    assert_eq!(r3[0].path, Path::new("f3"));
    assert_eq!(r3[1].path, Path::new("f4"));
    assert!(seq.is_empty());
}

#[test]
fn test_priority_job_queue_order() {
    let q = PriorityJobQueue::new();

    let make_job = |idx: usize| FileJob {
        idx,
        file: DiffFile {
            path: PathBuf::from(format!("file_{idx}.rs")),
            old_path: None,
            old_mode: None,
            new_mode: None,
            status: crate::parse::FileStatus::Modified,
            hunks: Vec::new(),
            raw_hunks: Vec::new(),
            new_line_count: 0,
            old_line_count: 0,
            new_content: Vec::new(),
            old_content: Vec::new(),
            no_content: false,
            is_binary: false,
            has_file_headers: false,
            old_bytes: None,
            new_bytes: None,
        },

        new_content: None,
        old_content: None,
        diff_fallback: None,
    };

    // Push out of order
    q.push(make_job(5));
    q.push(make_job(1));
    q.push(make_job(0));
    q.push(make_job(3));
    q.close();

    assert_eq!(q.pop().unwrap().idx, 0);
    assert_eq!(q.pop().unwrap().idx, 1);
    assert_eq!(q.pop().unwrap().idx, 3);
    assert_eq!(q.pop().unwrap().idx, 5);
    assert!(q.pop().is_none());
}

#[test]
fn test_streaming_pipeline_concurrent_reassembly() {
    let diff = r#"diff --git a/a.rs b/a.rs
index 000..111 100644
--- a/a.rs
+++ b/a.rs
@@ -1,1 +1,1 @@
-fn a() {}
+fn a_mod() {}
diff --git a/b.rs b/b.rs
index 222..333 100644
--- a/b.rs
+++ b/b.rs
@@ -1,1 +1,1 @@
-fn b() {}
+fn b_mod() {}
diff --git a/c.rs b/c.rs
index 444..555 100644
--- a/c.rs
+++ b/c.rs
@@ -1,1 +1,1 @@
-fn c() {}
+fn c_mod() {}
"#;
    let files = parse_diff(diff).unwrap();
    let new_content: HashMap<PathBuf, String> = [
        (PathBuf::from("a.rs"), "fn a_mod() {}\n".to_string()),
        (PathBuf::from("b.rs"), "fn b_mod() {}\n".to_string()),
        (PathBuf::from("c.rs"), "fn c_mod() {}\n".to_string()),
    ]
    .into_iter()
    .collect();

    // Run sequential baseline
    let baseline = crate::pipeline::run_pipeline_full(
        diff,
        Some(new_content.clone()),
        None,
        PipelineOptions::default(),
    );

    // Run concurrent streaming pipeline
    let (producer, consumer) = spawn_streaming_pipeline(Some(4), PipelineOptions::default());

    for (idx, f) in files.into_iter().enumerate() {
        let nc = new_content.get(&f.path).map(|s| Arc::new(s.clone()));
        producer.push(FileJob {
            idx,
            file: f,
            new_content: nc,
            old_content: None,
            diff_fallback: Some(Arc::new(diff.to_string())),
        });
    }
    producer.finish();

    let streamed_files: Vec<OutputFile> = consumer.collect();
    assert_eq!(streamed_files.len(), 3);
    assert_eq!(streamed_files[0].path, Path::new("a.rs"));
    assert_eq!(streamed_files[1].path, Path::new("b.rs"));
    assert_eq!(streamed_files[2].path, Path::new("c.rs"));

    let streamed_out = PipelineOutput {
        files: streamed_files,
        branch: String::new(),
        untracked_skipped: Vec::new(),
    };

    // Assert identical output to full pipeline
    assert_eq!(
        serde_json::to_string(&streamed_out).unwrap(),
        serde_json::to_string(&baseline).unwrap(),
        "streaming pipeline output must match run_pipeline_full byte-for-byte"
    );
}

#[test]
fn test_stream_diff_pipeline_helper() {
    let diff = "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1,1 +1,1 @@\n-const X: i32 = 1;\n+const X: i32 = 2;\n";
    let mut new_content = HashMap::new();
    new_content.insert(PathBuf::from("x.rs"), "const X: i32 = 2;\n".to_string());

    let consumer = stream_diff_pipeline(
        diff,
        Some(new_content),
        None,
        PipelineOptions::default(),
        Some(2),
    );
    let files: Vec<OutputFile> = consumer.collect();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, Path::new("x.rs"));
    assert_eq!(files[0].counts.mods, 1);
}

#[test]
fn test_default_worker_count() {
    let cpus = available_parallelism().map(|p| p.get()).unwrap_or(4);
    let expected = cpus.saturating_sub(2).max(1);
    assert_eq!(default_worker_count(), expected);
}

#[test]
fn test_stream_diff_reader_mapped_preserves_order() {
    let diff = "\
diff --git a/a.rs b/a.rs
--- a/a.rs
+++ a/a.rs
@@ -1,1 +1,1 @@
-const A: i32 = 1;
+const A: i32 = 2;
diff --git a/b.rs b/b.rs
--- a/b.rs
+++ a/b.rs
@@ -1,1 +1,1 @@
-const B: i32 = 1;
+const B: i32 = 2;
diff --git a/c.rs b/c.rs
--- a/c.rs
+++ a/c.rs
@@ -1,1 +1,1 @@
-const C: i32 = 1;
+const C: i32 = 2;
";
    let (consumer, parse_outcome) = stream_diff_reader_mapped(
        std::io::Cursor::new(diff.as_bytes()),
        PipelineOptions::default()
            .with_include_raw_hunks(false)
            .with_retain_content(false),
        Some(3),
        None,
        None,
        |idx, file| (idx, file.path, file.counts.mods),
    );
    let items: Vec<(usize, PathBuf, usize)> = consumer.collect();
    parse_outcome.recv().unwrap().unwrap();
    assert_eq!(
        items,
        vec![
            (0, PathBuf::from("a.rs"), 1),
            (1, PathBuf::from("b.rs"), 1),
            (2, PathBuf::from("c.rs"), 1),
        ]
    );
}

#[test]
fn test_stream_diff_reader_populates_raw_diff_source_and_no_content() {
    let diff = "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1,1 +1,1 @@\n-const X: i32 = 1;\n+const X: i32 = 2;\n";
    let cursor = std::io::Cursor::new(diff.as_bytes());
    let (consumer, parse_outcome) =
        stream_diff_reader(cursor, PipelineOptions::default(), Some(2), None, None);
    let files: Vec<OutputFile> = consumer.collect();
    parse_outcome
        .recv()
        .expect("reader thread must report its terminal parse outcome")
        .expect("valid test diff must parse");
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, Path::new("x.rs"));
    match files[0].raw_source.as_ref() {
        Some(crate::wire::RawFileSource::Raw { path, diff: d, .. }) => {
            assert_eq!(path, Path::new("x.rs"));
            assert_eq!(d.as_str(), diff);
        }
        other => panic!("expected RawFileSource::Raw, got: {other:?}"),
    }
}

#[test]
fn test_stream_diff_reader_batch_mapped_matches_streaming_including_empty_added_chunks() {
    // Include: normal file, empty added file (skipped by is_valid_diff_file),
    // larger modified file, and pure rename file so LPT reorders execution
    // while Sequencer preserves exact 0..N-1 file indices.
    let diff = concat!(
        "diff --git a/a.rs b/a.rs\n",
        "--- a/a.rs\n",
        "+++ b/a.rs\n",
        "@@ -1,1 +1,1 @@\n",
        "-let a = 1;\n",
        "+let a = 2;\n",
        "diff --git a/empty.txt b/empty.txt\n",
        "new file mode 100644\n",
        "index 0000000..e69de29\n",
        "diff --git a/big.rs b/big.rs\n",
        "--- a/big.rs\n",
        "+++ b/big.rs\n",
        "@@ -1,4 +1,4 @@\n",
        "-fn one() {}\n",
        "-fn two() {}\n",
        "-fn three() {}\n",
        "-fn four() {}\n",
        "+fn one_v2() {}\n",
        "+fn two_v2() {}\n",
        "+fn three_v2() {}\n",
        "+fn four_v2() {}\n",
        "diff --git a/old_name.rs b/new_name.rs\n",
        "similarity index 100%\n",
        "rename from old_name.rs\n",
        "rename to new_name.rs\n",
    );

    let (c_stream, err_stream) = stream_diff_reader_mapped(
        std::io::Cursor::new(diff.as_bytes()),
        PipelineOptions::default(),
        Some(2),
        None,
        None,
        |idx, f| (idx, f),
    );
    let expected: Vec<(usize, OutputFile)> = c_stream.collect();
    err_stream.recv().unwrap().unwrap();

    for jobs in [1usize, 4usize] {
        let (c_batch, err_batch) = stream_diff_reader_batch_mapped(
            std::io::Cursor::new(diff.as_bytes()),
            PipelineOptions::default(),
            Some(jobs),
            None,
            None,
            |idx, f| (idx, f),
        );
        let actual: Vec<(usize, OutputFile)> = c_batch.collect();
        err_batch.recv().unwrap().unwrap();
        assert_eq!(actual, expected, "batch mismatch at jobs={jobs}");
        let indices: Vec<(usize, &Path)> =
            actual.iter().map(|(i, f)| (*i, f.path.as_path())).collect();
        assert_eq!(
            indices,
            vec![
                (0, Path::new("a.rs")),
                (1, Path::new("big.rs")),
                (2, Path::new("new_name.rs")),
            ],
            "empty added chunk must not shift subsequent file indices"
        );
    }
}

#[test]
fn test_stream_diff_reader_batch_mapped_fallbacks_and_corrupt_hunk_refusal() {
    // 1. Empty input
    let (c_empty, err_empty) = stream_diff_reader_batch_mapped(
        std::io::Cursor::new(b""),
        PipelineOptions::default(),
        Some(2),
        None,
        None,
        |idx, f| (idx, f.path),
    );
    assert!(c_empty.collect::<Vec<_>>().is_empty());
    err_empty.recv().unwrap().unwrap();

    // 2. Non-git unified diff (no `diff --git ` header) falls back cleanly and
    //    matches `stream_diff_reader` (0 files emitted).
    let non_git = "--- a/plain.txt\n+++ b/plain.txt\n@@ -1,1 +1,1 @@\n-old\n+new\n";
    let (c_ng, err_ng) = stream_diff_reader_batch_mapped(
        std::io::Cursor::new(non_git.as_bytes()),
        PipelineOptions::default(),
        Some(2),
        None,
        None,
        |idx, f| (idx, f.path),
    );
    assert!(c_ng.collect::<Vec<_>>().is_empty());
    err_ng.recv().unwrap().unwrap();

    // 3. Single-file git diff falls back to the sequential path cleanly.
    let single =
        "diff --git a/only.rs b/only.rs\n--- a/only.rs\n+++ b/only.rs\n@@ -1,1 +1,1 @@\n-a\n+b\n";
    let (c_single, err_single) = stream_diff_reader_batch_mapped(
        std::io::Cursor::new(single.as_bytes()),
        PipelineOptions::default(),
        Some(2),
        None,
        None,
        |idx, f| (idx, f.path),
    );
    assert_eq!(
        c_single.collect::<Vec<_>>(),
        vec![(0, PathBuf::from("only.rs"))]
    );
    err_single.recv().unwrap().unwrap();

    // 4. `git show`-style preamble before the first `diff --git ` header still
    //    splits and emits every file in order.
    let with_preamble = concat!(
        "commit 1234567890abcdef\n",
        "Author: Test <test@example.com>\n\n",
        "    Commit message\n\n",
        "diff --git a/p1.rs b/p1.rs\n",
        "--- a/p1.rs\n",
        "+++ b/p1.rs\n",
        "@@ -1,1 +1,1 @@\n",
        "-a\n",
        "+b\n",
        "diff --git a/p2.rs b/p2.rs\n",
        "old mode 100644\n",
        "new mode 100755\n",
        "diff --git a/bin.dat b/bin.dat\n",
        "Binary files a/bin.dat and b/bin.dat differ\n",
    );
    let (c_pre, err_pre) = stream_diff_reader_batch_mapped(
        std::io::Cursor::new(with_preamble.as_bytes()),
        PipelineOptions::default(),
        Some(2),
        None,
        None,
        |idx, f| (idx, f.path),
    );
    assert_eq!(
        c_pre.collect::<Vec<_>>(),
        vec![
            (0, PathBuf::from("p1.rs")),
            (1, PathBuf::from("p2.rs")),
            (2, PathBuf::from("bin.dat")),
        ]
    );
    err_pre.recv().unwrap().unwrap();

    // 5. Paths with spaces (where `parse_diff_git_paths` leaves `p_b = None`
    //    until `---`/`+++` populates it) still split in parallel without
    //    falling back to sequential parsing.
    let spaced = concat!(
        "diff --git a/docs/Data Structures.md b/docs/Data Structures.md\n",
        "--- a/docs/Data Structures.md\n",
        "+++ b/docs/Data Structures.md\n",
        "@@ -1,1 +1,1 @@\n",
        "-1\n",
        "+2\n",
        "diff --git a/docs/Deleted File.md b/docs/Deleted File.md\n",
        "deleted file mode 100644\n",
        "--- a/docs/Deleted File.md\n",
        "+++ /dev/null\n",
        "@@ -1,1 +0,0 @@\n",
        "-gone\n",
        "diff --git a/ok.rs b/ok.rs\n",
        "--- a/ok.rs\n",
        "+++ b/ok.rs\n",
        "@@ -1,1 +1,1 @@\n",
        "-3\n",
        "+4\n",
    );
    assert_eq!(
        split_git_diff_chunks(spaced).map(|c| c.len()),
        Some(3),
        "paths containing spaces must remain on the parallel split path"
    );
    let (c_sp, err_sp) = stream_diff_reader_batch_mapped(
        std::io::Cursor::new(spaced.as_bytes()),
        PipelineOptions::default(),
        Some(2),
        None,
        None,
        |idx, f| (idx, f.path),
    );
    assert_eq!(
        c_sp.collect::<Vec<_>>(),
        vec![
            (0, PathBuf::from("docs/Data Structures.md")),
            (1, PathBuf::from("docs/Deleted File.md")),
            (2, PathBuf::from("ok.rs")),
        ]
    );
    err_sp.recv().unwrap().unwrap();

    // 6. Corrupt hunk on file #1 of 3 emits file #0, refuses file #1, and stops
    //    before #2
    let corrupt = concat!(
        "diff --git a/good0.rs b/good0.rs\n",
        "--- a/good0.rs\n",
        "+++ b/good0.rs\n",
        "@@ -1,1 +1,1 @@\n",
        "-a\n",
        "+b\n",
        "diff --git a/bad1.rs b/bad1.rs\n",
        "--- a/bad1.rs\n",
        "+++ b/bad1.rs\n",
        "@@ -1,5 +1,1 @@\n",
        "-only_one_old\n",
        "+only_one_new\n",
        "diff --git a/good2.rs b/good2.rs\n",
        "--- a/good2.rs\n",
        "+++ b/good2.rs\n",
        "@@ -1,1 +1,1 @@\n",
        "-x\n",
        "+y\n",
    );
    let (c_bad, err_bad) = stream_diff_reader_batch_mapped(
        std::io::Cursor::new(corrupt.as_bytes()),
        PipelineOptions::default(),
        Some(4),
        None,
        None,
        |idx, f| (idx, f.path),
    );
    let emitted: Vec<(usize, PathBuf)> = c_bad.collect();
    assert_eq!(emitted, vec![(0, PathBuf::from("good0.rs"))]);
    assert!(
        err_bad.recv().unwrap().is_err(),
        "corrupt hunk must surface HunkCountMismatch"
    );
}

#[test]
fn test_stream_diff_reader_batch_mapped_loads_old_and_new_dir_snapshots() {
    let tmp = tempfile::tempdir().unwrap();
    let old_dir = tmp.path().join("old");
    let new_dir = tmp.path().join("new");
    std::fs::create_dir_all(&old_dir).unwrap();
    std::fs::create_dir_all(&new_dir).unwrap();
    std::fs::write(old_dir.join("a.rs"), "let a = 1;\nlet keep = 0;\n").unwrap();
    std::fs::write(new_dir.join("a.rs"), "let a = 2;\nlet keep = 0;\n").unwrap();
    std::fs::write(old_dir.join("b.rs"), "let b = 1;\n").unwrap();
    std::fs::write(new_dir.join("b.rs"), "let b = 2;\n").unwrap();

    let diff = concat!(
        "diff --git a/a.rs b/a.rs\n",
        "--- a/a.rs\n",
        "+++ b/a.rs\n",
        "@@ -1,1 +1,1 @@\n",
        "-let a = 1;\n",
        "+let a = 2;\n",
        "diff --git a/b.rs b/b.rs\n",
        "--- a/b.rs\n",
        "+++ b/b.rs\n",
        "@@ -1,1 +1,1 @@\n",
        "-let b = 1;\n",
        "+let b = 2;\n",
    );

    let (c_batch, err_batch) = stream_diff_reader_batch_mapped(
        std::io::Cursor::new(diff.as_bytes()),
        PipelineOptions::default().with_retain_content(true),
        Some(2),
        Some(old_dir),
        Some(new_dir),
        |idx, f| (idx, f),
    );
    let files: Vec<(usize, OutputFile)> = c_batch.collect();
    err_batch.recv().unwrap().unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].1.old_content, vec!["let a = 1;", "let keep = 0;"]);
    assert_eq!(files[0].1.new_content, vec!["let a = 2;", "let keep = 0;"]);
    assert_eq!(files[1].1.old_content, vec!["let b = 1;"]);
    assert_eq!(files[1].1.new_content, vec!["let b = 2;"]);
}

#[test]
fn test_stream_diff_reader_with_paths_sequential_rename_and_all_filtered() {
    let rename_diff = concat!(
        "diff --git a/old.rs b/new.rs\n",
        "similarity index 100%\n",
        "rename from old.rs\n",
        "rename to new.rs\n",
        "diff --git a/other.rs b/other.rs\n",
        "--- a/other.rs\n",
        "+++ b/other.rs\n",
        "@@ -1 +1 @@\n",
        "-a\n",
        "+b\n",
    );

    // Sequential reader matches rename by old_path and reports missing spec.
    let (seq_c, seq_out) = stream_diff_reader_with_paths(
        std::io::Cursor::new(rename_diff.as_bytes()),
        vec!["old.rs".into(), "nope.rs".into()],
        PipelineOptions::default(),
        Some(2),
        None,
        None,
    );
    let seq_files: Vec<PathBuf> = seq_c.map(|f| f.path).collect();
    assert_eq!(seq_files, vec![PathBuf::from("new.rs")]);
    let outcome = seq_out.recv().unwrap();
    assert!(outcome.parse_result.is_ok());
    assert_eq!(outcome.unmatched_pathspecs, vec!["nope.rs"]);

    // Batch reader filters all chunks out cleanly when nothing matches.
    let (batch_c, batch_out) = stream_diff_reader_batch_mapped_with_paths(
        std::io::Cursor::new(rename_diff.as_bytes()),
        vec!["nonexistent.rs".into()],
        PipelineOptions::default(),
        Some(2),
        None,
        None,
        |idx, f| (idx, f.path),
    );
    assert!(batch_c.collect::<Vec<_>>().is_empty());
    let b_outcome = batch_out.recv().unwrap();
    assert!(b_outcome.parse_result.is_ok());
    assert_eq!(b_outcome.unmatched_pathspecs, vec!["nonexistent.rs"]);

    // Single-file fallback in batch reader also filters & tracks unmatched.
    let single =
        "diff --git a/only.rs b/only.rs\n--- a/only.rs\n+++ b/only.rs\n@@ -1 +1 @@\n-1\n+2\n";
    let (sc, so) = stream_diff_reader_batch_mapped_with_paths(
        std::io::Cursor::new(single.as_bytes()),
        vec!["missing_only.rs".into()],
        PipelineOptions::default(),
        Some(2),
        None,
        None,
        |idx, f| (idx, f.path),
    );
    assert!(sc.collect::<Vec<_>>().is_empty());
    assert_eq!(
        so.recv().unwrap().unmatched_pathspecs,
        vec!["missing_only.rs"]
    );
}

struct GatedBufRead {
    rx: std::sync::mpsc::Receiver<Vec<u8>>,
    buf: Vec<u8>,
    pos: usize,
}

impl GatedBufRead {
    fn new(rx: std::sync::mpsc::Receiver<Vec<u8>>) -> Self {
        Self {
            rx,
            buf: Vec::new(),
            pos: 0,
        }
    }
}

impl io::Read for GatedBufRead {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let avail = io::BufRead::fill_buf(self)?;
        let n = avail.len().min(out.len());
        out[..n].copy_from_slice(&avail[..n]);
        io::BufRead::consume(self, n);
        Ok(n)
    }
}

impl io::BufRead for GatedBufRead {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        while self.pos >= self.buf.len() {
            match self.rx.recv() {
                Ok(next) => {
                    self.buf = next;
                    self.pos = 0;
                }
                Err(_) => return Ok(&[]),
            }
        }
        Ok(&self.buf[self.pos..])
    }

    fn consume(&mut self, amt: usize) {
        self.pos = (self.pos + amt).min(self.buf.len());
    }
}

#[test]
fn stream_diff_reader_emits_first_file_before_second_file_finishes() {
    use std::time::Duration;

    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    let (consumer, outcome_rx) = stream_diff_reader_with_paths(
        GatedBufRead::new(rx),
        Vec::new(),
        PipelineOptions::default(),
        Some(2),
        None,
        None,
    );
    let out_rx = consumer.into_receiver();

    // Send all of `a.rs` plus the `b.rs` header line so `a.rs` completes while
    // `b.rs` remains blocked before its body/EOF.
    tx.send(
        concat!(
            "diff --git a/a.rs b/a.rs\n",
            "--- a/a.rs\n",
            "+++ b/a.rs\n",
            "@@ -1 +1 @@\n",
            "-old_a\n",
            "+new_a\n",
            "diff --git a/b.rs b/b.rs\n",
        )
        .as_bytes()
        .to_vec(),
    )
    .unwrap();

    let first = out_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("first file must stream before second file finishes");
    assert_eq!(first.path, PathBuf::from("a.rs"));

    // Release the rest of `b.rs` and close the input stream.
    tx.send(
        concat!(
            "--- a/b.rs\n",
            "+++ b/b.rs\n",
            "@@ -1 +1 @@\n",
            "-old_b\n",
            "+new_b\n",
        )
        .as_bytes()
        .to_vec(),
    )
    .unwrap();
    drop(tx);

    let second = out_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("second file must arrive after input completes");
    assert_eq!(second.path, PathBuf::from("b.rs"));
    assert!(out_rx.recv().is_err(), "stream must end after second file");
    assert!(outcome_rx.recv().unwrap().parse_result.is_ok());
}
