/*
 * Copyright (C) 2024 The Android Open Source Project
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

use sdv_comms_id::ServiceFqin;
use sdv_status_rs::{SdvResult, SdvStatus, SdvStatusCode};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use tracing::instrument;

use mockall::automock;

use log::{debug, warn};

use nix::libc;
use std::thread;
use std::time::Duration;

#[automock]
/// Interface that is responsible for launching service process.
pub trait ProcessLauncher: Send + Sync {
    /// Launches service process given a service bundle FQIN and returns a handle
    /// to the started process that can be used to manipulate process.
    fn spawn(
        &self,
        service_bundle_path: &str,
        fqin: &ServiceFqin,
        user_id: u32,
        log_tag: Option<String>,
        reset_on_fork: bool,
    ) -> SdvResult<Box<dyn Process>>;
}

pub struct ServiceProcessLauncher {}

impl ServiceProcessLauncher {
    pub fn new() -> ServiceProcessLauncher {
        ServiceProcessLauncher {}
    }
}

const SERVICE_BUNDLE_RUNNER_BINARY_PATH: &str = "lifecycle_service_bundle_runner";

impl ProcessLauncher for ServiceProcessLauncher {
    #[instrument(skip(self))]
    fn spawn(
        &self,
        service_bundle_path: &str,
        fqin: &ServiceFqin,
        user_id: u32,
        log_tag: Option<String>,
        reset_on_fork: bool,
    ) -> SdvResult<Box<dyn Process>> {
        let mut process = get_service_bundle_command(
            service_bundle_path,
            fqin,
            log_tag.as_deref(),
            reset_on_fork,
        );

        // Spawns service bundle runner process with a path of the service bundle library to be dynamically loaded
        process
            .uid(user_id)
            .gid(user_id)
            .spawn()
            .map(|child| Box::new(ServiceProcess::new(child)) as Box<dyn Process>)
            .map_err(|e| {
                SdvStatus::with_cause_and_message(
                    SdvStatusCode::Internal,
                    e,
                    "Failed to launch service bundle runner process for service bundle {fqin:?}",
                )
            })
    }
}

fn get_service_bundle_command(
    service_bundle_path: &str,
    fqin: &ServiceFqin,
    log_tag: Option<&str>,
    reset_on_fork: bool,
) -> Command {
    let service_bundle_process_name = get_service_bundle_process_name(fqin);

    let mut process = Command::new(SERVICE_BUNDLE_RUNNER_BINARY_PATH);
    process
        .stdin(Stdio::piped())
        .arg0(service_bundle_process_name)
        .arg(service_bundle_path)
        .arg(fqin.to_string());

    if let Some(tag) = log_tag {
        process.arg(tag);
    }

    if reset_on_fork {
        process.arg("--reset-on-fork");
    }

    process
}

fn get_service_bundle_process_name(fqin: &ServiceFqin) -> String {
    format!("{}:{}", fqin.service_name().name(), fqin.instance_name().name())
}

#[automock]
/// Interface that represents methods to be called on running service process.
pub trait Process: Send + Sync {
    /// Sends SIGTERM signal to the running process,
    /// then waits for the signal to be processed and
    /// kills the process by sending SIGKILL at the end
    fn terminate(&mut self) -> SdvResult<()>;
    /// Forces running service to exit.
    fn kill(&mut self) -> SdvResult<()>;
    /// Tries to collect exit status of the service process if it has already exited.
    fn try_wait(&mut self) -> SdvResult<Option<ExitStatus>>;
    /// Returns OS assigned process id of the service process.
    fn id(&self) -> u32;
    /// Signals the process to continue its execution.
    fn signal_continue(&mut self) -> SdvResult<()>;
}

/// Struct that represents running service process.
pub struct ServiceProcess {
    process: Child,
}

impl ServiceProcess {
    fn new(process: Child) -> ServiceProcess {
        ServiceProcess { process }
    }
}

impl Process for ServiceProcess {
    #[instrument(skip(self))]
    fn terminate(&mut self) -> SdvResult<()> {
        if let Ok(process_id) = i32::try_from(self.process.id()) {
            debug!("Sending SIGTERM signal to the service bundle process with id = {process_id}");
            // Safety: it is safe to pass non negative numeric process id value
            // we are sending SIGTERM signal to service bundle process
            // to allow it to process termination request if needed
            let kill_result = unsafe { libc::kill(process_id, libc::SIGTERM) };
            if kill_result < 0 {
                warn!(
                    "Failed to send SIGTERM to process with id = {process_id}: {}",
                    std::io::Error::last_os_error()
                );
            }

            // we have to wait to let the service bundle process to process SIGTERM signal
            thread::sleep(Duration::from_millis(100));
        }

        self.process
            .kill()
            // we wait for the process termination to prevent it becoming zombie
            .and_then(|_| self.process.wait())
            .map(|_| ())
            .map_err(|e| {
                SdvStatus::with_cause_and_message(
                    SdvStatusCode::Internal,
                    e,
                    "Failed to kill the process and wait for its termination",
                )
            })
    }

    #[instrument(skip(self))]
    fn kill(&mut self) -> SdvResult<()> {
        self.process.kill().map_err(|e| {
            SdvStatus::with_cause_and_message(
                SdvStatusCode::Internal,
                e,
                "Failed to kill the process",
            )
        })
    }

    #[instrument(skip(self))]
    fn try_wait(&mut self) -> SdvResult<Option<ExitStatus>> {
        self.process.try_wait().map_err(|e| {
            SdvStatus::with_cause_and_message(
                SdvStatusCode::Internal,
                e,
                "Failed to collect process exit status",
            )
        })
    }

    fn id(&self) -> u32 {
        self.process.id()
    }

    fn signal_continue(&mut self) -> SdvResult<()> {
        use std::io::Write;
        if let Some(mut stdin) = self.process.stdin.take() {
            debug!("Signaling child process {} to continue", self.process.id());
            stdin.write_all(&[1]).map_err(|e| {
                SdvStatus::with_cause_and_message(
                    SdvStatusCode::Internal,
                    e,
                    "Failed to write to child stdin",
                )
            })?;
            stdin.flush().map_err(|e| {
                SdvStatus::with_cause_and_message(
                    SdvStatusCode::Internal,
                    e,
                    "Failed to flush child stdin",
                )
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn test_get_service_bundle_command_includes_reset_on_fork_flag_when_true() {
        let fqin = ServiceFqin::from_str("vm:com.example.Service/instance").unwrap();
        let cmd = get_service_bundle_command("/path/to/lib.so", &fqin, Some("test_tag"), true);
        let args: Vec<&str> = cmd.get_args().map(|s| s.to_str().unwrap()).collect();
        assert!(args.contains(&"--reset-on-fork"));
    }

    #[test]
    fn test_get_service_bundle_command_omits_reset_on_fork_flag_when_false() {
        let fqin = ServiceFqin::from_str("vm:com.example.Service/instance").unwrap();
        let cmd = get_service_bundle_command("/path/to/lib.so", &fqin, Some("test_tag"), false);
        let args: Vec<&str> = cmd.get_args().map(|s| s.to_str().unwrap()).collect();
        assert!(!args.contains(&"--reset-on-fork"));
    }
}
