//! Dedicated Rayon thread pool shared by interactive UI and rendering paths.

use std::sync::OnceLock;

/// Dedicated Rayon pool for interactive UI and rendering work. Backend
/// streaming and reload workers use the global Rayon pool, so UI and pager
/// rendering run on their own threads and never wait behind backend jobs.
pub fn ui_pool() -> &'static rayon::ThreadPool {
    static POOL: OnceLock<rayon::ThreadPool> = OnceLock::new();
    POOL.get_or_init(|| {
        // UI threads get raised priority where allowed (Windows and macOS;
        // on Linux that needs root) and use at most half the cores, capped,
        // so the main loop and backend still have CPU time.
        let threads = std::thread::available_parallelism()
            .map(|p| p.get().div_ceil(2).clamp(1, 4))
            .unwrap_or(2);
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|i| format!("diffuse-ui-{i}"))
            .start_handler(|_| diffuse_core::priority::raise_current_thread_priority())
            .build()
            .expect("build interactive UI thread pool")
    })
}
