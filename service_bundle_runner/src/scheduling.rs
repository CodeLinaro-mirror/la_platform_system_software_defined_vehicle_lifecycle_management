/*
 * Copyright (C) 2026 The Android Open Source Project
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 *     http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */

//! Scheduling helpers for the service bundle runner.

use log::{debug, warn};
use nix::libc;

/// Defined in Linux UAPI <linux/sched/types.h>.
/// Flag indicating that scheduling attributes (policy, nice, rt-prio) must be reset to defaults
/// (SCHED_OTHER, nice 0) upon fork/clone.
const SCHED_FLAG_RESET_ON_FORK: u64 = 0x01;

#[repr(C)]
#[derive(Debug, Default)]
struct SchedAttr {
    size: u32,
    sched_policy: u32,
    sched_flags: u64,
    sched_nice: i32,
    sched_priority: u32,
    sched_runtime: u64,
    sched_deadline: u64,
    sched_period: u64,
}

/// Applies `SCHED_FLAG_RESET_ON_FORK` to the calling process/thread.
///
/// This is called immediately prior to invoking the OEM codebase in `LifecycleExecutor` so that
/// internal framework initialization threads (dynamic linking, comms stack, Binder thread pool)
/// retain the configured nice value during startup, while any threads or subprocesses spawned
/// by the OEM codebase will be reset to default scheduling attributes (SCHED_OTHER, nice 0).
pub fn apply_reset_on_fork() {
    debug!("Applying SCHED_FLAG_RESET_ON_FORK to runner process.");

    let mut attr =
        SchedAttr { size: std::mem::size_of::<SchedAttr>() as u32, ..Default::default() };

    // Query existing attributes to preserve scheduler policy and nice value in main thread.
    // SAFETY: Calling SYS_sched_getattr with pid 0 (calling thread) and a valid struct buffer.
    let ret_get = unsafe {
        libc::syscall(
            libc::SYS_sched_getattr,
            0,
            &raw mut attr,
            std::mem::size_of::<SchedAttr>() as u32,
            0,
        )
    };

    if ret_get != 0 {
        let err = std::io::Error::last_os_error();
        warn!("Failed to query scheduler attributes via SYS_sched_getattr: {err}");
        return;
    }

    attr.size = std::mem::size_of::<SchedAttr>() as u32;
    attr.sched_flags |= SCHED_FLAG_RESET_ON_FORK;

    // SAFETY: Calling SYS_sched_setattr with pid 0 (calling thread) and a valid struct buffer.
    let ret = unsafe { libc::syscall(libc::SYS_sched_setattr, 0, &raw const attr, 0) };

    if ret != 0 {
        let err = std::io::Error::last_os_error();
        warn!("Failed to apply SCHED_FLAG_RESET_ON_FORK via SYS_sched_setattr: {err}");
    } else {
        debug!("Successfully applied SCHED_FLAG_RESET_ON_FORK to runner process.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nix::sys::wait::{WaitStatus, waitpid};
    use nix::unistd::{ForkResult, fork};

    // SCHED_OTHER is the default policy
    const DEFAULT_POLICY: i32 = 0;
    const DEFAULT_NICE: i32 = 0;

    #[test]
    fn test_apply_reset_on_fork_sets_flag_and_preserves_nice() {
        let persisted_nice: i32 = 5;

        // SAFETY: Forking an isolated child process to test SYS_sched_setattr and
        // SYS_sched_getattr.
        match unsafe { fork() } {
            Ok(ForkResult::Child) => {
                // SAFETY: Child process is isolated and safe to query/modify scheduling attributes.
                unsafe {
                    // Set a non-zero nice value first
                    let ret_nice = libc::setpriority(libc::PRIO_PROCESS, 0, persisted_nice);
                    if ret_nice != 0 {
                        libc::_exit(1);
                    }

                    apply_reset_on_fork();

                    let mut attr = SchedAttr {
                        size: std::mem::size_of::<SchedAttr>() as u32,
                        ..Default::default()
                    };

                    let ret_get = libc::syscall(
                        libc::SYS_sched_getattr,
                        0,
                        &mut attr as *mut SchedAttr,
                        std::mem::size_of::<SchedAttr>() as u32,
                        0,
                    );

                    if ret_get == 0
                        && (attr.sched_flags & SCHED_FLAG_RESET_ON_FORK) != 0
                        && attr.sched_nice == persisted_nice
                    {
                        libc::_exit(0);
                    } else {
                        libc::_exit(2);
                    }
                }
            }
            Ok(ForkResult::Parent { child }) => match waitpid(child, None) {
                Ok(WaitStatus::Exited(_, code)) => {
                    assert_eq!(code, 0, "apply_reset_on_fork failed to set flag or preserve nice");
                }
                Ok(status) => panic!("Child exited abnormally: {status:?}"),
                Err(e) => panic!("waitpid failed: {e}"),
            },
            Err(e) => panic!("fork failed: {e}"),
        }
    }

    #[test]
    fn test_reset_on_fork_resets_forked_child_to_default() {
        let elevated_nice: i32 = -5;

        // SAFETY: Forking an isolated child process to verify that children forked after
        // apply_reset_on_fork have elevated scheduling attributes (e.g. negative nice)
        // reset to SCHED_OTHER and nice 0.
        match unsafe { fork() } {
            Ok(ForkResult::Child) => {
                // SAFETY: Child process is isolated.
                unsafe {
                    // Set RLIMIT_NICE to allow setting negative nice value (-5)
                    let rlim = libc::rlimit {
                        rlim_cur: 30, // Allows nice down to 20 - 30 = -10
                        rlim_max: 30,
                    };
                    let ret_rlim = libc::setrlimit(libc::RLIMIT_NICE, &rlim);
                    if ret_rlim != 0 {
                        libc::_exit(10);
                    }

                    // Set elevated nice value
                    let ret_prio = libc::setpriority(libc::PRIO_PROCESS, 0, elevated_nice);
                    if ret_prio != 0 {
                        libc::_exit(11);
                    }

                    apply_reset_on_fork();

                    match fork() {
                        Ok(ForkResult::Child) => {
                            let child_nice = libc::getpriority(libc::PRIO_PROCESS, 0);
                            let child_policy = libc::sched_getscheduler(0);
                            if child_policy == DEFAULT_POLICY && child_nice == DEFAULT_NICE {
                                libc::_exit(0);
                            } else {
                                libc::_exit(1);
                            }
                        }
                        Ok(ForkResult::Parent { child: grandchild }) => {
                            match waitpid(grandchild, None) {
                                Ok(WaitStatus::Exited(_, code)) => libc::_exit(code),
                                _ => libc::_exit(2),
                            }
                        }
                        Err(_) => libc::_exit(3),
                    }
                }
            }
            Ok(ForkResult::Parent { child }) => match waitpid(child, None) {
                Ok(WaitStatus::Exited(_, code)) => {
                    assert_eq!(code, 0, "Forked child was not reset to SCHED_OTHER / nice 0");
                }
                Ok(status) => panic!("Child exited abnormally: {status:?}"),
                Err(e) => panic!("waitpid failed: {e}"),
            },
            Err(e) => panic!("fork failed: {e}"),
        }
    }
}
