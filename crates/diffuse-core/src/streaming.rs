//! Asynchronous streaming worker pool and in-order reassembly sequencer.
//!
//! Provides priority job dispatching across worker threads (prioritizing early
//! files on screen) and in-order sequential stream reassembly for consumer TUI
//! or line-by-line CLI pagers.

use std::{
    cmp,
    collections::{BTreeMap, BinaryHeap, HashMap},
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex,
        mpsc::{Receiver, channel},
    },
    thread::{JoinHandle, available_parallelism, spawn},
};

use crate::{
    parse::DiffFile,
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
    available_parallelism().map(|p| p.get()).unwrap_or(4).max(1)
}

/// Initializes the global rayon thread pool to `workers` threads (if not
/// already initialized).
pub fn init_thread_pool(workers: usize) {
    let _ = rayon::ThreadPoolBuilder::new()
        .num_threads(workers)
        .build_global();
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
    mut new_content: Option<HashMap<String, Arc<String>>>,
    mut old_content: Option<HashMap<String, Arc<String>>>,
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
    new_content: Option<HashMap<String, String>>,
    old_content: Option<HashMap<String, String>>,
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
    let parse_opts = diffuse_parse::ParseDiffOptions {
        include_raw_hunks: opts.include_raw_hunks,
        include_raw_text: opts.retain_content || opts.lazy_collapsed,
    };
    let (producer, consumer) = spawn_streaming_pipeline_mapped(worker_count, opts, map_fn);
    let (err_tx, err_rx) = channel();

    std::thread::spawn(move || {
        let mut idx = 0;
        let outcome = diffuse_parse::parse_diff_from_reader_with_options(
            reader,
            parse_opts,
            |mut f, raw_diff| {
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
        let _ = err_tx.send(outcome);
    });

    (consumer, err_rx)
}

/// Spawns a streaming pipeline for pre-parsed `DiffFile` ASTs (e.g. from direct
/// path diffing).
pub fn stream_parsed_files(
    files: Vec<crate::parse::DiffFile>,
    new_content: Option<HashMap<String, String>>,
    old_content: Option<HashMap<String, String>>,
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
    new_content: Option<HashMap<String, String>>,
    old_content: Option<HashMap<String, String>>,
    opts: PipelineOptions,
    worker_count: Option<usize>,
    map_fn: F,
) -> StreamingConsumer<T>
where
    T: Send + 'static,
    F: Fn(usize, OutputFile) -> T + Send + Sync + 'static,
{
    let (producer, consumer) = spawn_streaming_pipeline_mapped(worker_count, opts, map_fn);
    let mut new_arc: Option<HashMap<String, Arc<String>>> =
        new_content.map(|m| m.into_iter().map(|(k, v)| (k, Arc::new(v))).collect());
    let mut old_arc: Option<HashMap<String, Arc<String>>> =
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
    pub untracked_skipped: Vec<String>,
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
    paths: Vec<String>,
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
    paths: Vec<String>,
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

#[cfg(test)]
mod tests;
