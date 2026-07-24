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

use log::{debug, warn};
use nix::libc;
use sdv_service_bundles_scheduling_proto::sdv_service_bundles_scheduling::SchedulingPreset;

// RLIMIT_RTTIME is 15 in Linux UAPI (<asm-generic/resource.h>), but missing from Android libc crate.
const RLIMIT_RTTIME: libc::c_int = 15;

/// Applies the initial nice value (priority) to the specified process.
///
/// # Safety
/// The caller must ensure that `pid` is a valid process identifier belonging to a
/// successfully spawned child process to avoid modifying the priority of an
/// unrelated system process.
pub(crate) fn apply_process_nice_value(pid: u32, nice_value: i32, preset_name: &str) {
    debug!("Applying nice value {nice_value} (from preset {preset_name}) to process {pid}");
    // SAFETY: The caller guarantees `pid` is a valid PID belonging to the child process.
    unsafe {
        if libc::setpriority(libc::PRIO_PROCESS, pid, nice_value) != 0 {
            let e = std::io::Error::last_os_error();
            warn!("Failed to set nice value {nice_value} for process {pid}: {e}");
        }
    }
}

/// Applies the real-time priority ceiling (`RLIMIT_RTPRIO`) to the specified process.
///
/// # Safety
/// The caller must ensure that `pid` is a valid process identifier belonging to a
/// successfully spawned child process to avoid modifying the resource limits of an
/// unrelated system process.
fn apply_rlimit_rtprio(pid: u32, rlimit_rtprio: u32, preset_name: &str) {
    if rlimit_rtprio > 99 {
        warn!(
            "Preset {preset_name} sets RLIMIT_RTPRIO to {rlimit_rtprio}, which exceeds Linux real-time priority maximum (99). Effective priority ceiling will be 99."
        );
    }
    debug!("Applying RLIMIT_RTPRIO {rlimit_rtprio} (from preset {preset_name}) to process {pid}");
    let rtprio_limit = libc::rlimit {
        rlim_cur: rlimit_rtprio as libc::rlim_t,
        rlim_max: rlimit_rtprio as libc::rlim_t,
    };
    // SAFETY: The caller guarantees `pid` is a valid PID belonging to the child process.
    unsafe {
        if libc::prlimit(
            pid as libc::pid_t,
            libc::RLIMIT_RTPRIO,
            &rtprio_limit,
            std::ptr::null_mut(),
        ) != 0
        {
            let e = std::io::Error::last_os_error();
            warn!("Failed to set RLIMIT_RTPRIO {rlimit_rtprio} for process {pid}: {e}");
        }
    }
}

/// Applies the real-time execution time ceiling (`RLIMIT_RTTIME`) to the specified process.
///
/// # Safety
/// The caller must ensure that `pid` is a valid process identifier belonging to a
/// successfully spawned child process to avoid modifying the resource limits of an
/// unrelated system process.
fn apply_rlimit_rttime(pid: u32, rlimit_rttime: u64, preset_name: &str) {
    debug!("Applying RLIMIT_RTTIME {rlimit_rttime} (from preset {preset_name}) to process {pid}");
    let rttime_limit = libc::rlimit {
        rlim_cur: rlimit_rttime as libc::rlim_t,
        rlim_max: rlimit_rttime as libc::rlim_t,
    };
    // SAFETY: The caller guarantees `pid` is a valid PID belonging to the child process.
    unsafe {
        if libc::prlimit(pid as libc::pid_t, RLIMIT_RTTIME, &rttime_limit, std::ptr::null_mut())
            != 0
        {
            let e = std::io::Error::last_os_error();
            warn!("Failed to set RLIMIT_RTTIME {rlimit_rttime} for process {pid}: {e}");
        }
    }
}

/// Applies the nice priority ceiling (`RLIMIT_NICE`) to the specified process.
///
/// # Safety
/// The caller must ensure that `pid` is a valid process identifier belonging to a
/// successfully spawned child process to avoid modifying the resource limits of an
/// unrelated system process.
fn apply_rlimit_nice(pid: u32, rlimit_nice: u32, preset_name: &str) {
    if !(1..=40).contains(&rlimit_nice) {
        warn!(
            "Preset {preset_name} sets RLIMIT_NICE to {rlimit_nice}, which is outside standard range 1..=40. Effective nice ceiling will be -20 (equivalent to rlimit_nice 40)."
        );
    }
    debug!("Applying RLIMIT_NICE {rlimit_nice} (from preset {preset_name}) to process {pid}");
    let nice_limit = libc::rlimit {
        rlim_cur: rlimit_nice as libc::rlim_t,
        rlim_max: rlimit_nice as libc::rlim_t,
    };
    // SAFETY: The caller guarantees `pid` is a valid PID belonging to the child process.
    unsafe {
        if libc::prlimit(pid as libc::pid_t, libc::RLIMIT_NICE, &nice_limit, std::ptr::null_mut())
            != 0
        {
            let e = std::io::Error::last_os_error();
            warn!("Failed to set RLIMIT_NICE {rlimit_nice} for process {pid}: {e}");
        }
    }
}

/// Applies the maximum process/thread count ceiling (`RLIMIT_NPROC`) to the specified process.
///
/// # Safety
/// The caller must ensure that `pid` is a valid process identifier belonging to a
/// successfully spawned child process to avoid modifying the resource limits of an
/// unrelated system process.
fn apply_rlimit_nproc(pid: u32, rlimit_nproc: u32, preset_name: &str) {
    debug!("Applying RLIMIT_NPROC {rlimit_nproc} (from preset {preset_name}) to process {pid}");
    let nproc_limit = libc::rlimit {
        rlim_cur: rlimit_nproc as libc::rlim_t,
        rlim_max: rlimit_nproc as libc::rlim_t,
    };
    // SAFETY: The caller guarantees `pid` is a valid PID belonging to the child process.
    unsafe {
        if libc::prlimit(pid as libc::pid_t, libc::RLIMIT_NPROC, &nproc_limit, std::ptr::null_mut())
            != 0
        {
            let e = std::io::Error::last_os_error();
            warn!("Failed to set RLIMIT_NPROC {rlimit_nproc} for process {pid}: {e}");
        }
    }
}

/// Applies all configured resource limits from the scheduling preset to the specified process.
///
/// # Safety
/// The caller must ensure that `pid` is a valid process identifier belonging to a
/// successfully spawned child process to avoid modifying the resource limits of an
/// unrelated system process.
pub(crate) fn apply_preset_rlimits(pid: u32, preset: &SchedulingPreset, preset_name: &str) {
    if let Some(rlimit_rtprio) = preset.rlimit_rtprio {
        apply_rlimit_rtprio(pid, rlimit_rtprio, preset_name);
    }
    if let Some(rlimit_rttime) = preset.rlimit_rttime {
        apply_rlimit_rttime(pid, rlimit_rttime, preset_name);
    }
    if let Some(rlimit_nice) = preset.rlimit_nice {
        apply_rlimit_nice(pid, rlimit_nice, preset_name);
    }
    if let Some(rlimit_nproc) = preset.rlimit_nproc {
        apply_rlimit_nproc(pid, rlimit_nproc, preset_name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nix::sys::wait::{WaitStatus, waitpid};
    use nix::unistd::{ForkResult, fork};
    use std::collections::HashMap;

    #[test]
    fn test_apply_preset_rlimits_sets_all_configured_limits() {
        let preset = SchedulingPreset {
            name: "CUSTOM".to_string(),
            is_privileged: Some(true),
            rlimit_rtprio: Some(10),
            rlimit_rttime: Some(50000),
            rlimit_nice: Some(40),
            rlimit_nproc: Some(500),
            ..Default::default()
        };

        // SAFETY: Forking an isolated child process using nix::unistd::fork wrapper to test rlimits.
        match unsafe { fork() } {
            Ok(ForkResult::Child) => {
                // SAFETY: Child process is isolated and executing rlimit verification.
                unsafe {
                    let pid = std::process::id();
                    apply_preset_rlimits(pid, &preset, "CUSTOM");

                    let mut rtprio_limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
                    if libc::getrlimit(libc::RLIMIT_RTPRIO, &mut rtprio_limit) != 0
                        || rtprio_limit.rlim_cur != 10
                        || rtprio_limit.rlim_max != 10
                    {
                        libc::_exit(1);
                    }

                    let mut nice_limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
                    if libc::getrlimit(libc::RLIMIT_NICE, &mut nice_limit) != 0
                        || nice_limit.rlim_cur != 40
                        || nice_limit.rlim_max != 40
                    {
                        libc::_exit(2);
                    }

                    let mut rttime_limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
                    if libc::getrlimit(RLIMIT_RTTIME, &mut rttime_limit) != 0
                        || rttime_limit.rlim_cur != 50000
                        || rttime_limit.rlim_max != 50000
                    {
                        libc::_exit(3);
                    }

                    let mut nproc_limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
                    if libc::getrlimit(libc::RLIMIT_NPROC, &mut nproc_limit) != 0
                        || nproc_limit.rlim_cur != 500
                        || nproc_limit.rlim_max != 500
                    {
                        libc::_exit(4);
                    }

                    libc::_exit(0);
                }
            }
            Ok(ForkResult::Parent { child }) => match waitpid(child, None) {
                Ok(WaitStatus::Exited(_, code)) => {
                    assert_eq!(code, 0, "Child failed to verify rlimit application");
                }
                Ok(status) => panic!("Child process did not exit normally: {status:?}"),
                Err(e) => panic!("waitpid failed for child: {e}"),
            },
            Err(e) => {
                panic!("fork failed in test_apply_preset_rlimits_sets_all_configured_limits: {e}")
            }
        }
    }

    #[test]
    fn test_apply_process_nice_value_succeeds() {
        // SAFETY: Forking an isolated child process using nix::unistd::fork wrapper to verify setpriority.
        match unsafe { fork() } {
            Ok(ForkResult::Child) => {
                // SAFETY: Child process is isolated and executing priority verification.
                unsafe {
                    let pid = std::process::id();
                    apply_process_nice_value(pid, 5, "TEST_NICE");
                    if libc::getpriority(libc::PRIO_PROCESS, 0) != 5 {
                        libc::_exit(1);
                    }
                    libc::_exit(0);
                }
            }
            Ok(ForkResult::Parent { child }) => match waitpid(child, None) {
                Ok(WaitStatus::Exited(_, code)) => {
                    assert_eq!(code, 0, "Child failed to verify nice value application");
                }
                Ok(status) => panic!("Child process did not exit normally: {status:?}"),
                Err(e) => panic!("waitpid failed for child: {e}"),
            },
            Err(e) => panic!("fork failed in test_apply_process_nice_value_succeeds: {e}"),
        }
    }

    #[test]
    fn test_apply_scheduling_with_out_of_range_rlimits_succeeds() {
        const TEST_OUT_OF_RANGE_NICE_CEILING: u32 = 100; // > 40 standard Linux nice ceiling
        const TEST_OUT_OF_RANGE_RTPRIO_CEILING: u32 = 500; // > 99 standard Linux RT priority ceiling

        let preset = SchedulingPreset {
            name: "OUT_OF_RANGE_PRESET".to_string(),
            rlimit_nice: Some(TEST_OUT_OF_RANGE_NICE_CEILING),
            rlimit_rtprio: Some(TEST_OUT_OF_RANGE_RTPRIO_CEILING),
            ..Default::default()
        };

        const ERR_GETRLIMIT_NICE: (i32, &str) = (2, "getrlimit(RLIMIT_NICE) system call failed");
        const ERR_NICE_MISMATCH: (i32, &str) =
            (3, "RLIMIT_NICE was not set to expected out-of-range ceiling");
        const ERR_GETRLIMIT_RTPRIO: (i32, &str) =
            (4, "getrlimit(RLIMIT_RTPRIO) system call failed");
        const ERR_RTPRIO_MISMATCH: (i32, &str) =
            (5, "RLIMIT_RTPRIO was not set to expected out-of-range ceiling");

        let failure_reasons: HashMap<i32, &str> =
            [ERR_GETRLIMIT_NICE, ERR_NICE_MISMATCH, ERR_GETRLIMIT_RTPRIO, ERR_RTPRIO_MISMATCH]
                .into_iter()
                .collect();

        // SAFETY: We fork an isolated child process using nix::unistd::fork wrapper to run prlimit().
        match unsafe { fork() } {
            Ok(ForkResult::Child) => {
                // SAFETY: Child process is isolated and executing out-of-range rlimit verification.
                unsafe {
                    let pid = std::process::id();
                    apply_preset_rlimits(pid, &preset, "OUT_OF_RANGE_PRESET");

                    let mut nice_limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
                    if libc::getrlimit(libc::RLIMIT_NICE, &mut nice_limit) != 0 {
                        libc::_exit(ERR_GETRLIMIT_NICE.0);
                    }
                    if nice_limit.rlim_cur != TEST_OUT_OF_RANGE_NICE_CEILING as libc::rlim_t
                        || nice_limit.rlim_max != TEST_OUT_OF_RANGE_NICE_CEILING as libc::rlim_t
                    {
                        libc::_exit(ERR_NICE_MISMATCH.0);
                    }

                    let mut rtprio_limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
                    if libc::getrlimit(libc::RLIMIT_RTPRIO, &mut rtprio_limit) != 0 {
                        libc::_exit(ERR_GETRLIMIT_RTPRIO.0);
                    }
                    if rtprio_limit.rlim_cur != TEST_OUT_OF_RANGE_RTPRIO_CEILING as libc::rlim_t
                        || rtprio_limit.rlim_max != TEST_OUT_OF_RANGE_RTPRIO_CEILING as libc::rlim_t
                    {
                        libc::_exit(ERR_RTPRIO_MISMATCH.0);
                    }

                    libc::_exit(0);
                }
            }
            Ok(ForkResult::Parent { child }) => match waitpid(child, None) {
                Ok(WaitStatus::Exited(_, exit_code)) => {
                    let failure_reason = failure_reasons
                        .get(&exit_code)
                        .copied()
                        .unwrap_or("Unknown child failure code");
                    assert_eq!(
                        exit_code, 0,
                        "Child test process failed out-of-range rlimit verification: {failure_reason}"
                    );
                }
                Ok(status) => panic!("Child process did not exit normally: {status:?}"),
                Err(e) => panic!("waitpid failed for child: {e}"),
            },
            Err(e) => panic!(
                "fork failed in test_apply_scheduling_with_out_of_range_rlimits_succeeds: {e}"
            ),
        }
    }

    #[test]
    fn test_apply_rlimit_rtprio_directly() {
        // SAFETY: Forking an isolated child process using nix::unistd::fork wrapper to verify apply_rlimit_rtprio.
        match unsafe { fork() } {
            Ok(ForkResult::Child) => {
                // SAFETY: Child process is isolated and executing rlimit verification.
                unsafe {
                    let pid = std::process::id();
                    apply_rlimit_rtprio(pid, 15, "TEST_RTPRIO");
                    let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
                    if libc::getrlimit(libc::RLIMIT_RTPRIO, &mut limit) != 0
                        || limit.rlim_cur != 15
                        || limit.rlim_max != 15
                    {
                        libc::_exit(1);
                    }
                    libc::_exit(0);
                }
            }
            Ok(ForkResult::Parent { child }) => match waitpid(child, None) {
                Ok(WaitStatus::Exited(_, code)) => {
                    assert_eq!(code, 0, "Child failed to verify RLIMIT_RTPRIO");
                }
                Ok(status) => panic!("Child process did not exit normally: {status:?}"),
                Err(e) => panic!("waitpid failed for child: {e}"),
            },
            Err(e) => panic!("fork failed in test_apply_rlimit_rtprio_directly: {e}"),
        }
    }

    #[test]
    fn test_apply_rlimit_rttime_directly() {
        // SAFETY: Forking an isolated child process using nix::unistd::fork wrapper to verify apply_rlimit_rttime.
        match unsafe { fork() } {
            Ok(ForkResult::Child) => {
                // SAFETY: Child process is isolated and executing rlimit verification.
                unsafe {
                    let pid = std::process::id();
                    apply_rlimit_rttime(pid, 100_000, "TEST_RTTIME");
                    let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
                    if libc::getrlimit(RLIMIT_RTTIME, &mut limit) != 0
                        || limit.rlim_cur != 100_000
                        || limit.rlim_max != 100_000
                    {
                        libc::_exit(1);
                    }
                    libc::_exit(0);
                }
            }
            Ok(ForkResult::Parent { child }) => match waitpid(child, None) {
                Ok(WaitStatus::Exited(_, code)) => {
                    assert_eq!(code, 0, "Child failed to verify RLIMIT_RTTIME");
                }
                Ok(status) => panic!("Child process did not exit normally: {status:?}"),
                Err(e) => panic!("waitpid failed for child: {e}"),
            },
            Err(e) => panic!("fork failed in test_apply_rlimit_rttime_directly: {e}"),
        }
    }

    #[test]
    fn test_apply_rlimit_nice_directly() {
        // SAFETY: Forking an isolated child process using nix::unistd::fork wrapper to verify apply_rlimit_nice.
        match unsafe { fork() } {
            Ok(ForkResult::Child) => {
                // SAFETY: Child process is isolated and executing rlimit verification.
                unsafe {
                    let pid = std::process::id();
                    apply_rlimit_nice(pid, 30, "TEST_NICE_LIMIT");
                    let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
                    if libc::getrlimit(libc::RLIMIT_NICE, &mut limit) != 0
                        || limit.rlim_cur != 30
                        || limit.rlim_max != 30
                    {
                        libc::_exit(1);
                    }
                    libc::_exit(0);
                }
            }
            Ok(ForkResult::Parent { child }) => match waitpid(child, None) {
                Ok(WaitStatus::Exited(_, code)) => {
                    assert_eq!(code, 0, "Child failed to verify RLIMIT_NICE");
                }
                Ok(status) => panic!("Child process did not exit normally: {status:?}"),
                Err(e) => panic!("waitpid failed for child: {e}"),
            },
            Err(e) => panic!("fork failed in test_apply_rlimit_nice_directly: {e}"),
        }
    }

    #[test]
    fn test_apply_rlimit_nproc_directly() {
        // SAFETY: Forking an isolated child process using nix::unistd::fork wrapper to verify apply_rlimit_nproc.
        match unsafe { fork() } {
            Ok(ForkResult::Child) => {
                // SAFETY: Child process is isolated and executing rlimit verification.
                unsafe {
                    let pid = std::process::id();
                    apply_rlimit_nproc(pid, 250, "TEST_NPROC");
                    let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
                    if libc::getrlimit(libc::RLIMIT_NPROC, &mut limit) != 0
                        || limit.rlim_cur != 250
                        || limit.rlim_max != 250
                    {
                        libc::_exit(1);
                    }
                    libc::_exit(0);
                }
            }
            Ok(ForkResult::Parent { child }) => match waitpid(child, None) {
                Ok(WaitStatus::Exited(_, code)) => {
                    assert_eq!(code, 0, "Child failed to verify RLIMIT_NPROC");
                }
                Ok(status) => panic!("Child process did not exit normally: {status:?}"),
                Err(e) => panic!("waitpid failed for child: {e}"),
            },
            Err(e) => panic!("fork failed in test_apply_rlimit_nproc_directly: {e}"),
        }
    }
}
