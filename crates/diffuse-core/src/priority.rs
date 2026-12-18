//! Platform thread priority helpers for the worker pools.
//!
//! The interactive UI runs on its own threads while backend streaming workers
//! use the global Rayon pool. These helpers give the UI threads priority over
//! backend workers when the CPU is busy. All calls are best effort: failures
//! are ignored.

/// Lowers the CPU scheduling priority of the calling thread.
///
/// Backend worker threads call this when they start.
pub fn lower_current_thread_priority() {
    #[cfg(target_os = "macos")]
    unsafe {
        // Darwin process nice values cover every thread in the process. Use
        // the per-thread background state instead so UI threads keep normal
        // priority.
        libc::setpriority(libc::PRIO_DARWIN_THREAD, 0, libc::PRIO_DARWIN_BG);
    }
    #[cfg(target_os = "linux")]
    lower_linux_thread();
    #[cfg(all(unix, not(any(target_os = "macos", target_os = "linux"))))]
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, 0, 10);
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadInformation, SetThreadPriority,
            THREAD_POWER_THROTTLING_CURRENT_VERSION, THREAD_POWER_THROTTLING_EXECUTION_SPEED,
            THREAD_POWER_THROTTLING_STATE, THREAD_PRIORITY_BELOW_NORMAL, ThreadPowerThrottling,
        };
        unsafe {
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
            // EcoQoS: prefer efficiency cores and lower clocks on Windows 11.
            let state = THREAD_POWER_THROTTLING_STATE {
                Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
                ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
                StateMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
            };
            SetThreadInformation(
                GetCurrentThread(),
                ThreadPowerThrottling,
                (&raw const state).cast(),
                size_of::<THREAD_POWER_THROTTLING_STATE>() as u32,
            );
        }
    }
}

/// Lowers a backend worker thread on Linux and leaves one CPU free for the UI.
///
/// The thread moves to the `SCHED_BATCH` scheduling class with a low nice
/// weight, so it does not preempt interactive threads. It is also pinned to
/// every allowed CPU except the highest-numbered one, so one CPU never runs
/// backend worker threads.
#[cfg(target_os = "linux")]
fn lower_linux_thread() {
    unsafe {
        let param: libc::sched_param = std::mem::zeroed();
        libc::sched_setscheduler(0, libc::SCHED_BATCH, &param);
        libc::setpriority(libc::PRIO_PROCESS, 0, 10);
    }
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        if libc::sched_getaffinity(0, size_of::<libc::cpu_set_t>(), &mut set) == 0
            && libc::CPU_COUNT(&set) > 1
        {
            for cpu in (0..libc::CPU_SETSIZE as usize).rev() {
                if libc::CPU_ISSET(cpu, &set) {
                    libc::CPU_CLR(cpu, &mut set);
                    break;
                }
            }
            libc::sched_setaffinity(0, size_of::<libc::cpu_set_t>(), &set);
        }
    }
}

/// Raises the CPU scheduling priority of the calling thread.
///
/// UI pool threads call this when they start. On Unix, raising the priority
/// above normal needs root or `CAP_SYS_NICE`, so the request can be denied.
pub fn raise_current_thread_priority() {
    #[cfg(target_os = "macos")]
    unsafe {
        pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0);
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, 0, -10);
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
        };
        unsafe {
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
        }
    }
}

#[cfg(target_os = "macos")]
const QOS_CLASS_USER_INTERACTIVE: u32 = 0x21;

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn pthread_set_qos_class_self_np(qos_class: u32, relative_priority: i32) -> i32;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Value returned by `getpriority(PRIO_DARWIN_THREAD, 0)` when the thread
    /// is in background state: 0 means not background, 1 means background.
    ///
    /// `PRIO_DARWIN_BG` is the setter value for `setpriority`, not the getter
    /// result.
    #[cfg(target_os = "macos")]
    const PRIO_DARWIN_BG_STATE: libc::c_int = 1;

    #[cfg(unix)]
    #[test]
    fn lower_current_thread_priority_lowers_worker_thread() {
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        let original_cpus: Vec<usize> = {
            let mut set: libc::cpu_set_t = unsafe { std::mem::zeroed() };
            assert_eq!(
                unsafe { libc::sched_getaffinity(0, size_of::<libc::cpu_set_t>(), &mut set) },
                0
            );
            (0..libc::CPU_SETSIZE as usize)
                .filter(|&cpu| unsafe { libc::CPU_ISSET(cpu, &set) })
                .collect()
        };
        std::thread::spawn(move || {
            lower_current_thread_priority();
            #[cfg(target_os = "macos")]
            {
                let current = unsafe { libc::getpriority(libc::PRIO_DARWIN_THREAD, 0) };
                assert_eq!(current, PRIO_DARWIN_BG_STATE);
            }
            #[cfg(target_os = "linux")]
            {
                let current = unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) };
                assert_eq!(current, 10);
                // The scheduler-policy and affinity changes performed by
                // `lower_linux_thread` are best-effort: some libc/kernel
                // combinations (notably musl) do not expose the required
                // scheduling syscalls, so only assert them where they are
                // guaranteed to be available.
                #[cfg(target_env = "gnu")]
                {
                    assert_eq!(unsafe { libc::sched_getscheduler(0) }, libc::SCHED_BATCH);
                    let mut set: libc::cpu_set_t = unsafe { std::mem::zeroed() };
                    assert_eq!(
                        unsafe {
                            libc::sched_getaffinity(0, size_of::<libc::cpu_set_t>(), &mut set)
                        },
                        0
                    );
                    let cpus: Vec<usize> = (0..libc::CPU_SETSIZE as usize)
                        .filter(|&cpu| unsafe { libc::CPU_ISSET(cpu, &set) })
                        .collect();
                    let mut expected = original_cpus.clone();
                    if expected.len() > 1 {
                        expected.pop();
                    }
                    assert_eq!(cpus, expected);
                }
            }
            #[cfg(all(unix, not(any(target_os = "macos", target_os = "linux"))))]
            {
                let current = unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) };
                assert_eq!(current, 10);
            }
        })
        .join()
        .expect("worker thread must not panic");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn raise_current_thread_priority_sets_ui_qos_class() {
        unsafe extern "C" {
            fn qos_class_self() -> u32;
        }
        std::thread::spawn(|| {
            raise_current_thread_priority();
            let qos_class = unsafe { qos_class_self() };
            assert_eq!(qos_class, QOS_CLASS_USER_INTERACTIVE);
        })
        .join()
        .expect("UI worker thread must not panic");
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn raise_current_thread_priority_is_best_effort() {
        // Use a short-lived thread so a successful raise cannot change the
        // priority of the test harness thread.
        std::thread::spawn(raise_current_thread_priority)
            .join()
            .expect("UI worker thread must not panic");
    }

    #[cfg(windows)]
    #[test]
    fn lower_current_thread_priority_lowers_worker_thread() {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, GetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        std::thread::spawn(|| {
            lower_current_thread_priority();
            let priority = unsafe { GetThreadPriority(GetCurrentThread()) };
            assert_eq!(priority, THREAD_PRIORITY_BELOW_NORMAL);
        })
        .join()
        .expect("worker thread must not panic");
    }

    #[cfg(windows)]
    #[test]
    fn raise_current_thread_priority_raises_ui_thread() {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, GetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
        };
        std::thread::spawn(|| {
            raise_current_thread_priority();
            let priority = unsafe { GetThreadPriority(GetCurrentThread()) };
            assert_eq!(priority, THREAD_PRIORITY_ABOVE_NORMAL);
        })
        .join()
        .expect("UI worker thread must not panic");
    }
}
