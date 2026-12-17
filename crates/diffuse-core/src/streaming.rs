//! Asynchronous streaming worker pool and in-order reassembly sequencer.
//!
//! Provides priority job dispatching across worker threads (prioritizing early
//! files on screen) and in-order sequential stream reassembly for consumer TUI
//! or line-by-line CLI pagers.

use std::{
    cmp,
    collections::{BTreeMap, BinaryHeap, HashMap},
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc::{Receiver, channel},
    },
    thread::{JoinHandle, available_parallelism, spawn},
};

use diffuse_parse::{
    FileStatus, ParseDiffOptions, hunk_path, parse_diff_git_paths, parse_diff_lines_with_options,
    parse_hunk_header, path_is_empty, unquote_git_path,
};

use crate::{
    parse::{DiffFile, HunkCountMismatch},
    pipeline::{PipelineOptions, process_single_diff_file},
    wire::OutputFile,
};

/// A self-contained diff job representing a single file in a changeset.
#[derive(Debug, Clone)]
pub struct FileJob {
    pub idx: usize,
    pub file: DiffFile,
    pub new_content: Option<Arc<String>>,
    pub old_content: Option<Arc<String>>,
    pub diff_fallback: Option<Arc<String>>,
}

/// Priority wrapper for `FileJob`.
///
/// In `BinaryHeap` (a max-heap), we invert index comparison so that jobs with
/// smaller indices (`idx = 0, 1, 2...`) have the highest priority.
#[derive(Debug)]
struct PrioritizedJob(FileJob);

impl PartialEq for PrioritizedJob {
    fn eq(&self, other: &Self) -> bool {
        self.0.idx == other.0.idx
    }
}
impl Eq for PrioritizedJob {}

impl Ord for PrioritizedJob {
    fn cmp(&self, other: &Self) -> cmp::Ordering {
        // Reverse order: smaller idx => Ordering::Greater
        other.0.idx.cmp(&self.0.idx)
    }
}

impl PartialOrd for PrioritizedJob {
    fn partial_cmp(&self, other: &Self) -> Option<cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// A processed diff item with its sequence index.
#[derive(Debug)]
pub struct ProcessedItem<T> {
    pub idx: usize,
    pub item: T,
}

/// A processed diff file with its sequence index.
#[derive(Debug)]
pub struct ProcessedFile {
    pub idx: usize,
    pub file: OutputFile,
}

impl From<ProcessedFile> for ProcessedItem<OutputFile> {
    fn from(pf: ProcessedFile) -> Self {
        Self {
            idx: pf.idx,
            item: pf.file,
        }
    }
}

/// Inner state of the priority job queue.
struct QueueState {
    heap: BinaryHeap<PrioritizedJob>,
    is_closed: bool,
    active_workers: usize,
    max_workers: usize,
}

/// Thread-safe priority job queue for worker threads.
pub struct PriorityJobQueue {
    inner: Mutex<QueueState>,
    cond: Condvar,
}

impl PriorityJobQueue {
    pub fn new() -> Self {
        Self::with_max_workers(usize::MAX)
    }

    fn with_max_workers(max_workers: usize) -> Self {
        Self {
            inner: Mutex::new(QueueState {
                heap: BinaryHeap::new(),
                is_closed: false,
                active_workers: 0,
                max_workers: max_workers.max(1),
            }),
            cond: Condvar::new(),
        }
    }

    /// Push a job into the priority queue and wake an available worker.
    pub fn push(&self, job: FileJob) {
        let mut state = self.inner.lock().unwrap();
        if state.is_closed {
            return;
        }
        state.heap.push(PrioritizedJob(job));
        self.cond.notify_one();
    }

    /// Push a job and, if the active Rayon worker count is below `max_workers`,
    /// atomically claim a worker slot and return `true` so the caller spawns a
    /// non-blocking Rayon drain task.
    fn push_and_claim_worker(&self, job: FileJob) -> bool {
        let mut state = self.inner.lock().unwrap();
        if state.is_closed {
            return false;
        }
        state.heap.push(PrioritizedJob(job));
        if state.active_workers < state.max_workers {
            state.active_workers += 1;
            true
        } else {
            false
        }
    }

    /// Pop the next highest-priority job, or atomically release this worker's
    /// active slot when the heap is empty. Because both happen under the same
    /// mutex as [`Self::push_and_claim_worker`], no pushed job can ever be
    /// stranded without an active worker.
    fn pop_or_release_worker(&self) -> Option<FileJob> {
        let mut state = self.inner.lock().unwrap();
        if let Some(job) = state.heap.pop() {
            Some(job.0)
        } else {
            state.active_workers = state.active_workers.saturating_sub(1);
            None
        }
    }

    fn release_worker(&self) {
        let mut state = self.inner.lock().unwrap();
        state.active_workers = state.active_workers.saturating_sub(1);
    }

    /// Mark the queue as closed (no more jobs will be added).
    pub fn close(&self) {
        let mut state = self.inner.lock().unwrap();
        state.is_closed = true;
        self.cond.notify_all();
    }

    /// Pop the highest priority (lowest index) job, blocking until available.
    pub fn pop(&self) -> Option<FileJob> {
        let mut state = self.inner.lock().unwrap();
        loop {
            if let Some(job) = state.heap.pop() {
                return Some(job.0);
            }
            if state.is_closed {
                return None;
            }
            state = self.cond.wait(state).unwrap();
        }
    }

    /// Check if the queue is marked closed.
    pub fn is_closed(&self) -> bool {
        self.inner.lock().map(|s| s.is_closed).unwrap_or(true)
    }

    /// Pop the highest priority job without blocking, if available.
    pub fn try_pop(&self) -> Option<FileJob> {
        let mut state = self.inner.lock().ok()?;
        state.heap.pop().map(|j| j.0)
    }
}

impl Default for PriorityJobQueue {
    fn default() -> Self {
        Self::new()
    }
}

/// Reassembles out-of-order completed items into strict in-order sequential
/// output.
#[derive(Debug)]
pub struct Sequencer<T> {
    next_expected_idx: usize,
    buffer: BTreeMap<usize, T>,
}

impl<T> Default for Sequencer<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Sequencer<T> {
    pub fn new() -> Self {
        Self {
            next_expected_idx: 0,
            buffer: BTreeMap::new(),
        }
    }

    /// Insert a processed item and drain any contiguous sequential items ready.
    pub fn push_item(&mut self, item: ProcessedItem<T>) -> Vec<T> {
        self.buffer.insert(item.idx, item.item);
        let mut ready = Vec::new();
        while let Some(v) = self.buffer.remove(&self.next_expected_idx) {
            ready.push(v);
            self.next_expected_idx += 1;
        }
        ready
    }

    /// Check if the reassembly buffer is completely drained.
    pub fn is_empty(&self) -> bool {
        self.buffer.is_empty()
    }

    /// Returns the next expected sequence index.
    pub fn next_expected(&self) -> usize {
        self.next_expected_idx
    }
}

/// Reassembles out-of-order completed files into strict in-order sequential
/// output.
pub type FileSequencer = Sequencer<OutputFile>;

impl FileSequencer {
    /// Insert a processed file and drain any contiguous sequential files ready.
    pub fn push(&mut self, item: ProcessedFile) -> Vec<OutputFile> {
        self.push_item(item.into())
    }
}

/// Streaming producer to submit file jobs to the unified Rayon worker pool.
pub struct StreamingProducer {
    queue: Arc<PriorityJobQueue>,
    /// Spawns a non-blocking Rayon worker task and owns the keep-alive
    /// sequencer sender until `finish()` / `Drop`.
    spawn_worker: Box<dyn Fn() + Send + Sync>,
}

impl StreamingProducer {
    pub fn push(&self, job: FileJob) {
        if self.queue.push_and_claim_worker(job) {
            (self.spawn_worker)();
        }
    }

    pub fn finish(self) {
        self.queue.close();
    }
}

impl Drop for StreamingProducer {
    fn drop(&mut self) {
        self.queue.close();
    }
}

type FileMapFn<T> = Arc<dyn Fn(usize, OutputFile) -> T + Send + Sync>;

/// Streaming consumer receiving sequentially ordered items (defaulting to
/// [`OutputFile`]).
pub struct StreamingConsumer<T = OutputFile> {
    rx: Receiver<T>,
    _sequencer_handle: JoinHandle<()>,
}

impl<T> StreamingConsumer<T> {
    pub fn receiver(&self) -> &Receiver<T> {
        &self.rx
    }

    pub fn into_receiver(self) -> Receiver<T> {
        self.rx
    }
}

impl<T: Send + 'static> Iterator for StreamingConsumer<T> {
    type Item = T;

    fn next(&mut self) -> Option<Self::Item> {
        self.rx.recv().ok()
    }
}

/// Returns the default worker count for the streaming pipeline:
/// `available_parallelism().max(1)`.
pub fn default_worker_count() -> usize {
    // Leave one core for the UI / main thread so backend work cannot starve
    // interactive rendering.
    // Leave at least two cores free for the interactive UI thread and the OS
    // so streaming never starves rendering.
    available_parallelism()
        .map(|p| p.get().saturating_sub(2).max(1))
        .unwrap_or(2)
        .max(1)
}

/// Initializes the global rayon thread pool to `workers` threads (if not
/// already initialized).
pub fn init_thread_pool(workers: usize) {
    let builder = rayon::ThreadPoolBuilder::new().num_threads(workers);
    #[cfg(unix)]
    let builder = builder.start_handler(|_| {
        // Give the interactive UI thread (nice 0) priority over the backend
        // workers so streaming never starves rendering.
        unsafe {
            libc::setpriority(libc::PRIO_PROCESS, 0, 10);
        }
    });
    let _ = builder.build_global();
}

/// Spawns an asynchronous streaming pipeline on the shared Rayon thread pool:
/// up to `worker_count` non-blocking Rayon tasks drain `PriorityJobQueue` in
/// index order, run `process_single_diff_file`, and immediately apply `map_fn`
/// before in-order reassembly.
pub fn spawn_streaming_pipeline_mapped<T, F>(
    worker_count: Option<usize>,
    opts: PipelineOptions,
    map_fn: F,
) -> (StreamingProducer, StreamingConsumer<T>)
where
    T: Send + 'static,
    F: Fn(usize, OutputFile) -> T + Send + Sync + 'static,
{
    let num_workers = worker_count
        .map(|c| c.max(1))
        .unwrap_or_else(default_worker_count);

    let queue = Arc::new(PriorityJobQueue::with_max_workers(num_workers));
    let (processed_tx, processed_rx) = channel::<ProcessedItem<T>>();
    let (output_tx, output_rx) = channel::<T>();

    let opts_arc = Arc::new(opts);
    let map_arc: FileMapFn<T> = Arc::new(map_fn);

    let sequencer_handle = spawn(move || {
        let mut sequencer = Sequencer::new();
        while let Ok(item) = processed_rx.recv() {
            let ready = sequencer.push_item(item);
            for out_item in ready {
                if output_tx.send(out_item).is_err() {
                    return;
                }
            }
        }
    });

    let tx_holder = Mutex::new(processed_tx);
    let q_for_spawn = Arc::clone(&queue);
    let spawn_worker: Box<dyn Fn() + Send + Sync> = Box::new(move || {
        let q = Arc::clone(&q_for_spawn);
        let p_tx = tx_holder.lock().unwrap().clone();
        let opts = Arc::clone(&opts_arc);
        let mapper = Arc::clone(&map_arc);
        rayon::spawn(move || {
            while let Some(job) = q.pop_or_release_worker() {
                let out_file = process_single_diff_file(
                    job.file,
                    job.new_content.as_deref().map(|s| s.as_str()),
                    job.old_content.as_deref().map(|s| s.as_str()),
                    job.diff_fallback.clone(),
                    &opts,
                );
                let mapped = mapper(job.idx, out_file);
                if p_tx
                    .send(ProcessedItem {
                        idx: job.idx,
                        item: mapped,
                    })
                    .is_err()
                {
                    q.release_worker();
                    break;
                }
            }
        });
    });

    let producer = StreamingProducer {
        queue,
        spawn_worker,
    };

    let consumer = StreamingConsumer {
        rx: output_rx,
        _sequencer_handle: sequencer_handle,
    };

    (producer, consumer)
}

/// Spawns an asynchronous streaming pipeline producing ordered [`OutputFile`]s.
#[tracing::instrument(level = "trace", skip(opts), fields(workers = worker_count, visual_context = opts.visual_context, expand_lines = opts.expand_lines))]
pub fn spawn_streaming_pipeline(
    worker_count: Option<usize>,
    opts: PipelineOptions,
) -> (StreamingProducer, StreamingConsumer<OutputFile>) {
    spawn_streaming_pipeline_mapped(worker_count, opts, |_idx, file| file)
}

/// Convenience helper to parse a diff and immediately spawn a streaming
/// pipeline using Arc<String> content maps to avoid allocations.
///
/// The input is validated eagerly: a hunk header disagreeing with its rows
/// is corrupt input, and the pipeline refuses it with an always-firing panic
/// carrying the precise mismatch rather than rendering wrong line numbers.
/// That refusal fires in every build (it is an API-misuse guard, not a
/// debug-only DbC check). Callers holding untrusted input must parse
/// fallibly first — with [`crate::parse::parse_diff`] or
/// [`stream_diff_reader`] — and handle [`crate::parse::HunkCountMismatch`]
/// themselves.
#[tracing::instrument(level = "trace", skip(diff, new_content, old_content, opts), fields(diff_bytes = diff.len(), visual_context = opts.visual_context, expand_lines = opts.expand_lines))]
pub fn stream_diff_pipeline_arc(
    diff: Arc<String>,
    mut new_content: Option<HashMap<PathBuf, Arc<String>>>,
    mut old_content: Option<HashMap<PathBuf, Arc<String>>>,
    opts: PipelineOptions,
    worker_count: Option<usize>,
) -> StreamingConsumer {
    let (producer, consumer) = spawn_streaming_pipeline(worker_count, opts);

    let files = crate::parse::parse_diff(&diff)
        .unwrap_or_else(|e| panic!("diffuse: refusing corrupt diff input: {e}"));

    for (idx, f) in files.into_iter().enumerate() {
        let new_c = new_content.as_mut().and_then(|nc| nc.remove(&f.path));
        let old_lookup = f.old_path.as_deref().unwrap_or(&f.path);
        let old_c = old_content
            .as_mut()
            .and_then(|oc| oc.remove(old_lookup).or_else(|| oc.remove(&f.path)));
        producer.push(FileJob {
            idx,
            file: f,
            new_content: new_c,
            old_content: old_c,
            diff_fallback: Some(Arc::clone(&diff)),
        });
    }
    producer.finish();

    consumer
}

/// Convenience helper to parse a diff and immediately spawn a streaming
/// pipeline.
pub fn stream_diff_pipeline(
    diff: impl Into<String>,
    new_content: Option<HashMap<PathBuf, String>>,
    old_content: Option<HashMap<PathBuf, String>>,
    opts: PipelineOptions,
    worker_count: Option<usize>,
) -> StreamingConsumer {
    let diff_arc: Arc<String> = Arc::new(diff.into());
    let new_arc = new_content.map(|m| m.into_iter().map(|(k, v)| (k, Arc::new(v))).collect());
    let old_arc = old_content.map(|m| m.into_iter().map(|(k, v)| (k, Arc::new(v))).collect());
    stream_diff_pipeline_arc(diff_arc, new_arc, old_arc, opts, worker_count)
}

/// Spawns a streaming pipeline reading raw unified diff lines directly from an
/// `io::BufRead` (such as `stdin` or a file stream).
///
/// A background reader thread parses files progressively as lines arrive and
/// pushes each `FileJob` directly to the priority worker queue.
///
/// The returned error port carries the terminal parse outcome: when a hunk
/// header disagrees with its rows the reader stops pushing, closes the
/// pipeline (files parsed before the corrupt hunk still render), and reports
/// Outcome reported once a diff stream (`PatchFile` or `DiffStream`) finishes
/// parsing.
#[derive(Debug)]
pub struct StreamParseOutcome {
    /// Whether unified-diff hunk headers matched the body line counts.
    pub parse_result: Result<(), HunkCountMismatch>,
    /// Positive pathspecs supplied by the caller that matched zero files in
    /// the diff stream (in input order). Exclusions never appear here.
    pub unmatched_pathspecs: Vec<OsString>,
}

/// Extract `(old_path, new_path)` from the header lines of a single
/// `diff --git` chunk without parsing its hunks.
fn extract_git_chunk_paths(chunk: &str) -> (Option<PathBuf>, Option<PathBuf>) {
    let mut old_path: Option<PathBuf> = None;
    let mut new_path: Option<PathBuf> = None;
    for line in chunk.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            let (a, b) = diffuse_parse::parse_diff_git_paths(rest);
            old_path = a;
            new_path = b;
        } else if let Some(rest) = line.strip_prefix("rename from ") {
            old_path = Some(diffuse_parse::unquote_git_path(rest));
        } else if let Some(rest) = line.strip_prefix("rename to ") {
            new_path = Some(diffuse_parse::unquote_git_path(rest));
        } else if line.starts_with("@@ ")
            || line.starts_with("--- ")
            || line.starts_with("+++ ")
            || line.starts_with("GIT binary patch")
            || line.starts_with("Binary files ")
        {
            break;
        }
    }
    (old_path, new_path)
}

fn record_positive_pathspec_matches(
    file_path: &Path,
    old_path: Option<&Path>,
    positive_specs: &[OsString],
    matched: &mut [bool],
) {
    for (idx, ps) in positive_specs.iter().enumerate() {
        if matched[idx] {
            continue;
        }
        if diffuse_parse::pathspec::pathspec_matches_single(file_path, ps)
            || old_path.is_some_and(|op| diffuse_parse::pathspec::pathspec_matches_single(op, ps))
        {
            matched[idx] = true;
        }
    }
}

fn diff_file_matches_pathspecs(
    file_path: &Path,
    old_path: Option<&Path>,
    paths: &[OsString],
) -> bool {
    if paths.is_empty() {
        return true;
    }
    diffuse_parse::pathspec::pathspecs_match(file_path, paths)
        || old_path.is_some_and(|op| diffuse_parse::pathspec::pathspecs_match(op, paths))
}

fn collect_unmatched_pathspecs(positive_specs: &[OsString], matched: &[bool]) -> Vec<OsString> {
    positive_specs
        .iter()
        .zip(matched.iter())
        .filter(|&(_ps, &hit)| !hit)
        .map(|(ps, &_hit)| ps.clone())
        .collect()
}

/// [`crate::parse::HunkCountMismatch`] here so the caller can surface a
/// graceful error instead of wrong line numbers. The port always yields
/// exactly one message once the input is exhausted.
pub fn stream_diff_reader<R: std::io::BufRead + Send + 'static>(
    reader: R,
    opts: PipelineOptions,
    worker_count: Option<usize>,
    old_dir: Option<PathBuf>,
    new_dir: Option<PathBuf>,
) -> (
    StreamingConsumer<OutputFile>,
    Receiver<Result<(), crate::parse::HunkCountMismatch>>,
) {
    stream_diff_reader_mapped(
        reader,
        opts,
        worker_count,
        old_dir,
        new_dir,
        |_idx, file| file,
    )
}

/// Like [`stream_diff_reader`], filtering emitted files by `paths` in a single
/// pass and returning unmatched positive pathspecs in [`StreamParseOutcome`].
pub fn stream_diff_reader_with_paths<R: std::io::BufRead + Send + 'static>(
    reader: R,
    paths: Vec<OsString>,
    opts: PipelineOptions,
    worker_count: Option<usize>,
    old_dir: Option<PathBuf>,
    new_dir: Option<PathBuf>,
) -> (StreamingConsumer<OutputFile>, Receiver<StreamParseOutcome>) {
    stream_diff_reader_mapped_with_paths(
        reader,
        paths,
        opts,
        worker_count,
        old_dir,
        new_dir,
        |_idx, file| file,
    )
}

/// Like [`stream_diff_reader`], applying `map_fn` to each `(idx, OutputFile)`
/// directly on the worker thread before in-order reassembly.
pub fn stream_diff_reader_mapped<R, T, F>(
    reader: R,
    opts: PipelineOptions,
    worker_count: Option<usize>,
    old_dir: Option<PathBuf>,
    new_dir: Option<PathBuf>,
    map_fn: F,
) -> (
    StreamingConsumer<T>,
    Receiver<Result<(), crate::parse::HunkCountMismatch>>,
)
where
    R: std::io::BufRead + Send + 'static,
    T: Send + 'static,
    F: Fn(usize, OutputFile) -> T + Send + Sync + 'static,
{
    let (consumer, outcome_rx) = stream_diff_reader_mapped_with_paths(
        reader,
        Vec::new(),
        opts,
        worker_count,
        old_dir,
        new_dir,
        map_fn,
    );
    let (err_tx, err_rx) = channel();
    std::thread::spawn(move || {
        if let Ok(outcome) = outcome_rx.recv() {
            let _ = err_tx.send(outcome.parse_result);
        }
    });
    (consumer, err_rx)
}

/// Single-pass streaming diff reader with pathspec filtering and unmatched
/// positive pathspec tracking.
pub fn stream_diff_reader_mapped_with_paths<R, T, F>(
    reader: R,
    paths: Vec<OsString>,
    opts: PipelineOptions,
    worker_count: Option<usize>,
    old_dir: Option<PathBuf>,
    new_dir: Option<PathBuf>,
    map_fn: F,
) -> (StreamingConsumer<T>, Receiver<StreamParseOutcome>)
where
    R: std::io::BufRead + Send + 'static,
    T: Send + 'static,
    F: Fn(usize, OutputFile) -> T + Send + Sync + 'static,
{
    let parse_opts = diffuse_parse::ParseDiffOptions {
        include_raw_hunks: opts.include_raw_hunks,
        include_raw_text: opts.retain_content || opts.lazy_collapsed,
    };
    let (producer, consumer) = spawn_streaming_pipeline_mapped(worker_count, opts, map_fn);
    let (outcome_tx, outcome_rx) = channel();

    std::thread::spawn(move || {
        let positive_specs: Vec<OsString> = paths
            .iter()
            .filter(|p| !diffuse_parse::pathspec::pathspec_is_exclude(p))
            .cloned()
            .collect();
        let mut matched = vec![false; positive_specs.len()];
        let mut idx = 0;
        let parse_result = diffuse_parse::parse_diff_from_reader_with_options(
            reader,
            parse_opts,
            |mut f, raw_diff| {
                if !paths.is_empty() {
                    record_positive_pathspec_matches(
                        &f.path,
                        f.old_path.as_deref(),
                        &positive_specs,
                        &mut matched,
                    );
                    if !diff_file_matches_pathspecs(&f.path, f.old_path.as_deref(), &paths) {
                        return;
                    }
                }
                let new_content = new_dir.as_ref().and_then(|dir| {
                    std::fs::read_to_string(dir.join(&f.path))
                        .ok()
                        .map(Arc::new)
                });
                let old_lookup = f.old_path.as_deref().unwrap_or(&f.path);
                let old_content = old_dir.as_ref().and_then(|dir| {
                    std::fs::read_to_string(dir.join(old_lookup))
                        .ok()
                        .map(Arc::new)
                });
                if new_content.is_none() && old_content.is_none() {
                    f.no_content = true;
                }
                let diff_fallback = if parse_opts.include_raw_text {
                    Some(Arc::new(raw_diff))
                } else {
                    None
                };
                producer.push(FileJob {
                    idx,
                    file: f,
                    new_content,
                    old_content,
                    diff_fallback,
                });
                idx += 1;
            },
        );
        producer.finish();
        let unmatched_pathspecs = collect_unmatched_pathspecs(&positive_specs, &matched);
        let _ = outcome_tx.send(StreamParseOutcome {
            parse_result,
            unmatched_pathspecs,
        });
    });

    (consumer, outcome_rx)
}

/// Batch-mode variant of [`stream_diff_reader_mapped`] for non-interactive
/// one-shot CLI pipelines (`--json`, `--jsonl`, `--color=always`, `--markdown`,
/// `--raw`).
///
/// Reads the diff stream into memory, splits multi-file `diff --git ` inputs
/// on file boundaries, parses and processes chunks in parallel using dynamic
/// largest-first (`AtomicUsize`) work pulling across Rayon workers, and
/// reassembles outputs in strict `0..N-1` order via [`Sequencer`]. Falls back
/// transparently to sequential line streaming for empty, single-file, or
/// non-git unified diffs.
pub fn stream_diff_reader_batch_mapped<R, T, F>(
    reader: R,
    opts: PipelineOptions,
    worker_count: Option<usize>,
    old_dir: Option<PathBuf>,
    new_dir: Option<PathBuf>,
    map_fn: F,
) -> (
    StreamingConsumer<T>,
    Receiver<Result<(), HunkCountMismatch>>,
)
where
    R: io::BufRead + Send + 'static,
    T: Send + 'static,
    F: Fn(usize, OutputFile) -> T + Send + Sync + 'static,
{
    let (consumer, outcome_rx) = stream_diff_reader_batch_mapped_with_paths(
        reader,
        Vec::new(),
        opts,
        worker_count,
        old_dir,
        new_dir,
        map_fn,
    );
    let (err_tx, err_rx) = channel();
    spawn(move || {
        if let Ok(outcome) = outcome_rx.recv() {
            let _ = err_tx.send(outcome.parse_result);
        }
    });
    (consumer, err_rx)
}

/// Like [`stream_diff_reader_batch_mapped`], applying single-pass `paths`
/// filtering (preserving dense `0..M-1` file indices) and reporting unmatched
/// positive pathspecs in [`StreamParseOutcome`].
pub fn stream_diff_reader_batch_mapped_with_paths<R, T, F>(
    mut reader: R,
    paths: Vec<OsString>,
    opts: PipelineOptions,
    worker_count: Option<usize>,
    old_dir: Option<PathBuf>,
    new_dir: Option<PathBuf>,
    map_fn: F,
) -> (StreamingConsumer<T>, Receiver<StreamParseOutcome>)
where
    R: io::BufRead + Send + 'static,
    T: Send + 'static,
    F: Fn(usize, OutputFile) -> T + Send + Sync + 'static,
{
    let parse_opts = ParseDiffOptions {
        include_raw_hunks: opts.include_raw_hunks,
        include_raw_text: opts.retain_content || opts.lazy_collapsed,
    };
    let num_workers = worker_count
        .map(|c| c.max(1))
        .unwrap_or_else(default_worker_count);
    let (output_tx, output_rx) = channel::<T>();
    let (outcome_tx, outcome_rx) = channel();
    let opts_arc = Arc::new(opts);
    let map_arc: FileMapFn<T> = Arc::new(map_fn);

    let handle = spawn(move || {
        let positive_specs: Vec<OsString> = paths
            .iter()
            .filter(|p| !diffuse_parse::pathspec::pathspec_is_exclude(p))
            .cloned()
            .collect();
        let mut matched = vec![false; positive_specs.len()];

        let mut bytes = Vec::new();
        if reader.read_to_end(&mut bytes).is_err() {
            let _ = outcome_tx.send(StreamParseOutcome {
                parse_result: Ok(()),
                unmatched_pathspecs: collect_unmatched_pathspecs(&positive_specs, &matched),
            });
            return;
        }
        let raw = match String::from_utf8(bytes) {
            Ok(s) => s,
            Err(err) => String::from_utf8_lossy(err.as_bytes()).into_owned(),
        };

        let Some(raw_chunks) = split_git_diff_chunks(&raw) else {
            // Empty, single-file, or non-git diff: run the exact sequential
            // line parser over the already-buffered string.
            let mut idx = 0usize;
            let parse_result =
                parse_diff_lines_with_options(raw.lines(), parse_opts, |f, raw_diff| {
                    if !paths.is_empty() {
                        record_positive_pathspec_matches(
                            &f.path,
                            f.old_path.as_deref(),
                            &positive_specs,
                            &mut matched,
                        );
                        if !diff_file_matches_pathspecs(&f.path, f.old_path.as_deref(), &paths) {
                            return;
                        }
                    }
                    let out_file = process_batch_diff_file(
                        f,
                        raw_diff,
                        parse_opts.include_raw_text,
                        old_dir.as_deref(),
                        new_dir.as_deref(),
                        &opts_arc,
                    );
                    let _ = output_tx.send(map_arc(idx, out_file));
                    idx += 1;
                });
            let _ = outcome_tx.send(StreamParseOutcome {
                parse_result,
                unmatched_pathspecs: collect_unmatched_pathspecs(&positive_specs, &matched),
            });
            return;
        };

        // Filter chunks against pathspecs up front so emitted file indices stay
        // dense `0..M-1` and excluded chunks avoid parsing/highlighting work.
        let chunks: Vec<(usize, usize)> = if paths.is_empty() {
            raw_chunks
        } else {
            raw_chunks
                .into_iter()
                .filter(|&(s, e)| {
                    let (old_p, new_p) = extract_git_chunk_paths(&raw[s..e]);
                    let primary = new_p
                        .as_deref()
                        .or(old_p.as_deref())
                        .unwrap_or_else(|| Path::new(""));
                    record_positive_pathspec_matches(
                        primary,
                        old_p.as_deref(),
                        &positive_specs,
                        &mut matched,
                    );
                    diff_file_matches_pathspecs(primary, old_p.as_deref(), &paths)
                })
                .collect()
        };

        let unmatched_pathspecs = collect_unmatched_pathspecs(&positive_specs, &matched);
        if chunks.is_empty() {
            let _ = outcome_tx.send(StreamParseOutcome {
                parse_result: Ok(()),
                unmatched_pathspecs,
            });
            return;
        }

        // Schedule chunks by descending byte length (LPT) pulled one at a time
        // via an atomic cursor so heavy tail files start immediately across
        // workers without static half-splitting imbalance.
        let mut order: Vec<(usize, usize, usize)> = chunks
            .into_iter()
            .enumerate()
            .map(|(file_idx, (s, e))| (file_idx, s, e))
            .collect();
        order.sort_unstable_by(|a, b| (b.2 - b.1).cmp(&(a.2 - a.1)).then_with(|| a.0.cmp(&b.0)));

        let (processed_tx, processed_rx) =
            channel::<ProcessedItem<Result<Option<T>, HunkCountMismatch>>>();
        let raw_arc = Arc::new(raw);
        let order_arc = Arc::new(order);
        let next_pos = Arc::new(AtomicUsize::new(0));
        let active_workers = num_workers.min(order_arc.len()).max(1);

        for _ in 0..active_workers {
            let raw_w = Arc::clone(&raw_arc);
            let order_w = Arc::clone(&order_arc);
            let next_w = Arc::clone(&next_pos);
            let opts_w = Arc::clone(&opts_arc);
            let map_w = Arc::clone(&map_arc);
            let old_d = old_dir.clone();
            let new_d = new_dir.clone();
            let tx = processed_tx.clone();

            rayon::spawn(move || {
                loop {
                    let k = next_w.fetch_add(1, Ordering::Relaxed);
                    if k >= order_w.len() {
                        break;
                    }
                    let (file_idx, s, e) = order_w[k];
                    let chunk = &raw_w[s..e];
                    let mut produced: Option<T> = None;
                    let res =
                        parse_diff_lines_with_options(chunk.lines(), parse_opts, |f, raw_diff| {
                            let out_file = process_batch_diff_file(
                                f,
                                raw_diff,
                                parse_opts.include_raw_text,
                                old_d.as_deref(),
                                new_d.as_deref(),
                                &opts_w,
                            );
                            debug_assert!(
                                produced.is_none(),
                                "each split git diff chunk must parse at most one file"
                            );
                            produced = Some(map_w(file_idx, out_file));
                        })
                        .map(|()| produced);

                    if tx
                        .send(ProcessedItem {
                            idx: file_idx,
                            item: res,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            });
        }
        drop(processed_tx);

        let mut seq = Sequencer::new();
        while let Ok(item) = processed_rx.recv() {
            for res in seq.push_item(item) {
                match res {
                    Ok(Some(out_item)) => {
                        if output_tx.send(out_item).is_err() {
                            let _ = outcome_tx.send(StreamParseOutcome {
                                parse_result: Ok(()),
                                unmatched_pathspecs,
                            });
                            return;
                        }
                    }
                    Ok(None) => {}
                    Err(e) => {
                        let _ = outcome_tx.send(StreamParseOutcome {
                            parse_result: Err(e),
                            unmatched_pathspecs,
                        });
                        return;
                    }
                }
            }
        }
        let _ = outcome_tx.send(StreamParseOutcome {
            parse_result: Ok(()),
            unmatched_pathspecs,
        });
    });

    (
        StreamingConsumer {
            rx: output_rx,
            _sequencer_handle: handle,
        },
        outcome_rx,
    )
}

fn process_batch_diff_file(
    mut file: DiffFile,
    raw_diff: String,
    include_raw_text: bool,
    old_dir: Option<&Path>,
    new_dir: Option<&Path>,
    opts: &PipelineOptions,
) -> OutputFile {
    let new_content = new_dir.and_then(|dir| fs::read_to_string(dir.join(&file.path)).ok());
    let old_lookup = file.old_path.as_deref().unwrap_or(&file.path);
    let old_content = old_dir.and_then(|dir| fs::read_to_string(dir.join(old_lookup)).ok());
    if new_content.is_none() && old_content.is_none() {
        file.no_content = true;
    }
    let diff_fallback = include_raw_text.then(|| Arc::new(raw_diff));
    process_single_diff_file(
        file,
        new_content.as_deref(),
        old_content.as_deref(),
        diff_fallback,
        opts,
    )
}

/// Splits a multi-file `diff --git ` stream into `(start, end)` byte ranges
/// corresponding 1-to-1 with valid `DiffFile` entries.
///
/// Any preamble preceding the first `diff --git ` header (such as `git show`
/// commit metadata) is ignored, matching `diffuse_parse::parse_diff_lines`.
/// Returns `None` when the input has fewer than 2 valid files so callers fall
/// back to the sequential line parser.
fn split_git_diff_chunks(raw: &str) -> Option<Vec<(usize, usize)>> {
    let first_start = if raw.starts_with("diff --git ") {
        0
    } else {
        raw.find("\ndiff --git ").map(|pos| pos + 1)?
    };
    let mut starts = vec![first_start];
    let mut pos = first_start + 11;
    while let Some(rel) = raw[pos..].find("\ndiff --git ") {
        let next_start = pos + rel + 1;
        starts.push(next_start);
        pos = next_start + 11;
    }
    if starts.len() < 2 {
        return None;
    }

    let mut valid = Vec::with_capacity(starts.len());
    for i in 0..starts.len() {
        let s = starts[i];
        let e = if i + 1 < starts.len() {
            starts[i + 1]
        } else {
            raw.len()
        };
        if is_valid_git_chunk(&raw[s..e]) {
            valid.push((s, e));
        }
    }
    (valid.len() >= 2).then_some(valid)
}

/// Mirrors `diffuse_parse`'s `DiffLineParser` + `is_valid_diff_file` over a
/// single `diff --git ` chunk's header lines so empty added/deleted chunks are
/// skipped before assigning 0-based file indices.
fn is_valid_git_chunk(chunk: &str) -> bool {
    let mut lines = chunk.lines();
    let Some(header) = lines.next() else {
        return false;
    };
    let Some(rest) = header.strip_prefix("diff --git ") else {
        return false;
    };
    let (_p_a, p_b) = parse_diff_git_paths(rest);
    let mut has_path = p_b.is_some_and(|p| !path_is_empty(&p));
    let mut status = FileStatus::Modified;
    let mut has_file_headers = false;
    let mut is_binary = false;

    for line in lines {
        if line.starts_with("@@ ") {
            if parse_hunk_header(line).is_some() {
                return has_path;
            }
        } else if line.starts_with("+++ ") {
            if let Some(p) = hunk_path("+++", line) {
                has_path = !path_is_empty(&p);
            }
            has_file_headers = true;
        } else if line.starts_with("--- ") {
            if !has_path && let Some(p) = hunk_path("---", line) {
                has_path = !path_is_empty(&p);
            }
            has_file_headers = true;
        } else if line.starts_with("old mode ")
            || line.starts_with("new mode ")
            || line.starts_with("mode change ")
        {
            if status == FileStatus::Modified {
                status = FileStatus::ModeChanged;
            }
        } else if line.starts_with("new file mode ") {
            status = FileStatus::Added;
        } else if line.starts_with("deleted file mode ") {
            status = FileStatus::Deleted;
        } else if line.starts_with("untracked file mode") {
            status = FileStatus::Untracked;
        } else if line.starts_with("unmodified file mode") || line == "unmodified file" {
            status = FileStatus::Unmodified;
        } else if let Some(to) = line.strip_prefix("rename to ") {
            has_path = !path_is_empty(&unquote_git_path(to));
            status = FileStatus::Renamed;
        } else if line.starts_with("rename from ") {
            status = FileStatus::Renamed;
        } else if line.starts_with("GIT binary patch")
            || line.starts_with("Binary files ")
            || line == "Binary files differ"
        {
            is_binary = true;
        }
    }

    has_path
        && (has_file_headers
            || is_binary
            || matches!(
                status,
                FileStatus::Renamed
                    | FileStatus::Untracked
                    | FileStatus::ModeChanged
                    | FileStatus::Unmodified
            ))
}

/// Spawns a streaming pipeline for pre-parsed `DiffFile` ASTs (e.g. from direct
/// path diffing).
pub fn stream_parsed_files(
    files: Vec<crate::parse::DiffFile>,
    new_content: Option<HashMap<PathBuf, String>>,
    old_content: Option<HashMap<PathBuf, String>>,
    opts: PipelineOptions,
    worker_count: Option<usize>,
) -> StreamingConsumer<OutputFile> {
    stream_parsed_files_mapped(
        files,
        new_content,
        old_content,
        opts,
        worker_count,
        |_idx, f| f,
    )
}

/// Like [`stream_parsed_files`], applying `map_fn` to each `(idx, OutputFile)`
/// directly on the worker thread before in-order reassembly.
pub fn stream_parsed_files_mapped<T, F>(
    files: Vec<crate::parse::DiffFile>,
    new_content: Option<HashMap<PathBuf, String>>,
    old_content: Option<HashMap<PathBuf, String>>,
    opts: PipelineOptions,
    worker_count: Option<usize>,
    map_fn: F,
) -> StreamingConsumer<T>
where
    T: Send + 'static,
    F: Fn(usize, OutputFile) -> T + Send + Sync + 'static,
{
    let (producer, consumer) = spawn_streaming_pipeline_mapped(worker_count, opts, map_fn);
    let mut new_arc: Option<HashMap<PathBuf, Arc<String>>> =
        new_content.map(|m| m.into_iter().map(|(k, v)| (k, Arc::new(v))).collect());
    let mut old_arc: Option<HashMap<PathBuf, Arc<String>>> =
        old_content.map(|m| m.into_iter().map(|(k, v)| (k, Arc::new(v))).collect());

    for (idx, f) in files.into_iter().enumerate() {
        let new_c = new_arc.as_mut().and_then(|nc| nc.remove(&f.path));
        let old_lookup = f.old_path.as_deref().unwrap_or(&f.path);
        let old_c = old_arc
            .as_mut()
            .and_then(|oc| oc.remove(old_lookup).or_else(|| oc.remove(&f.path)));
        producer.push(FileJob {
            idx,
            file: f,
            new_content: new_c,
            old_content: old_c,
            diff_fallback: None,
        });
    }
    producer.finish();

    consumer
}

/// Metadata discovered asynchronously from the git repository.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GitRepoMeta {
    pub branch: String,
    pub untracked_skipped: Vec<PathBuf>,
    pub commit_range: Option<String>,
}

/// Spawns an asynchronous git streaming pipeline:
/// 1. Immediately starts the worker pool and sequencer.
/// 2. Spawns a background thread to load the git repository diff and blob
///    contents.
/// 3. Returns a `StreamingConsumer` receiving ordered `OutputFile`s and a
///    receiver for `GitRepoMeta`.
#[tracing::instrument(level = "trace", skip(paths, opts), fields(repo_root = %repo_root.display(), base_args = ?base_args, path_count = paths.len(), staged, context, visual_context = opts.visual_context))]
pub fn spawn_git_stream_pipeline(
    repo_root: PathBuf,
    base_args: Vec<String>,
    paths: Vec<OsString>,
    staged: bool,
    context: usize,
    opts: PipelineOptions,
    worker_count: Option<usize>,
) -> (
    StreamingConsumer<OutputFile>,
    Receiver<Result<GitRepoMeta, String>>,
) {
    spawn_git_stream_pipeline_mapped(
        repo_root,
        base_args,
        paths,
        staged,
        context,
        opts,
        worker_count,
        |_idx, file| file,
    )
}

/// Like [`spawn_git_stream_pipeline`], applying `map_fn` to each
/// `(idx, OutputFile)` directly on the worker thread before in-order
/// reassembly.
#[expect(clippy::too_many_arguments)]
pub fn spawn_git_stream_pipeline_mapped<T, F>(
    repo_root: PathBuf,
    base_args: Vec<String>,
    paths: Vec<OsString>,
    staged: bool,
    context: usize,
    opts: PipelineOptions,
    worker_count: Option<usize>,
    map_fn: F,
) -> (StreamingConsumer<T>, Receiver<Result<GitRepoMeta, String>>)
where
    T: Send + 'static,
    F: Fn(usize, OutputFile) -> T + Send + Sync + 'static,
{
    let notes_db = opts.notes_db.clone();
    let target_repo_key = opts.target_repo_key.clone();
    let target_rev_key = opts.target_rev_key.clone();
    let (producer, consumer) = spawn_streaming_pipeline_mapped(worker_count, opts, map_fn);
    let (meta_tx, meta_rx) = channel::<Result<GitRepoMeta, String>>();

    spawn(move || {
        crate::git::stream_git_repo_to_producer(
            &repo_root,
            &base_args,
            &paths,
            staged,
            context,
            producer,
            &meta_tx,
            notes_db.as_ref(),
            target_repo_key.as_deref(),
            target_rev_key.as_deref(),
        );
    });

    (consumer, meta_rx)
}

/// Spawns an asynchronous git streaming pipeline for a typed
/// [`diffuse_git::GitCompare`] and pathspec slice.
pub fn spawn_git_compare_stream_pipeline(
    repo_root: PathBuf,
    compare: diffuse_git::GitCompare,
    paths: Vec<OsString>,
    context: usize,
    opts: PipelineOptions,
    worker_count: Option<usize>,
) -> (
    StreamingConsumer<OutputFile>,
    Receiver<Result<GitRepoMeta, String>>,
) {
    spawn_git_compare_stream_pipeline_mapped(
        repo_root,
        compare,
        paths,
        context,
        opts,
        worker_count,
        |_idx, file| file,
    )
}

/// Like [`spawn_git_compare_stream_pipeline`], applying `map_fn` to each
/// `(idx, OutputFile)` directly on the worker thread before in-order
/// reassembly.
pub fn spawn_git_compare_stream_pipeline_mapped<T, F>(
    repo_root: PathBuf,
    compare: diffuse_git::GitCompare,
    paths: Vec<OsString>,
    context: usize,
    opts: PipelineOptions,
    worker_count: Option<usize>,
    map_fn: F,
) -> (StreamingConsumer<T>, Receiver<Result<GitRepoMeta, String>>)
where
    T: Send + 'static,
    F: Fn(usize, OutputFile) -> T + Send + Sync + 'static,
{
    let notes_db = opts.notes_db.clone();
    let target_repo_key = opts.target_repo_key.clone();
    let target_rev_key = opts.target_rev_key.clone();
    let (producer, consumer) = spawn_streaming_pipeline_mapped(worker_count, opts, map_fn);
    let (meta_tx, meta_rx) = channel::<Result<GitRepoMeta, String>>();

    spawn(move || {
        crate::git::stream_git_compare_to_producer(
            &repo_root,
            &compare,
            &paths,
            context,
            producer,
            &meta_tx,
            notes_db.as_ref(),
            target_repo_key.as_deref(),
            target_rev_key.as_deref(),
        );
    });

    (consumer, meta_rx)
}

#[cfg(test)]
mod tests;
