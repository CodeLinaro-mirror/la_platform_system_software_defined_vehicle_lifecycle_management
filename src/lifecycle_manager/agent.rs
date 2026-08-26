// Copyright (C) 2023-2025 The Android Open Source Project
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//      http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use crate::lifecycle_manager::binder::service_bundle_crash_notification_service::ServiceBundleCrashNotificationService;
use crate::lifecycle_manager::binder::service_manager_controller::ServiceManagerController;
use crate::lifecycle_manager::binder::service_process::ServiceProcess;
use crate::lifecycle_manager::lifecycle_config_reader::{
    LifecycleConfigFileParser, read_lifecycle_config_path,
};
use crate::lifecycle_manager::selinux_policy_reader::ServiceBundleSELinuxContextFileParser;
use crate::lifecycle_manager::service_bundle_crash_handler::IServiceBundleCrashHandler;
use crate::lifecycle_manager::service_bundle_state::ServiceBundleState;
use crate::lifecycle_manager::service_process::Process;
use crate::lifecycle_manager::service_process::ProcessLauncher;

use binder::{IBinder, ThreadState};
use google_sdv_identity::aidl::google::sdv::identity::LocalServiceFqin::LocalServiceFqin as LocalServiceFqinAidl;
use google_sdv_identity::aidl::google::sdv::identity::ProcessIdentifier::ProcessIdentifier;
use google_sdv_identity::aidl::google::sdv::identity::ServiceFqin::ServiceFqin as ServiceFqinAidl;
use google_sdv_lifecycle_crash_notification_aidl::aidl::google::sdv::lifecycle::internal::crash_notification::IServiceBundleCrashNotificationCallback::IServiceBundleCrashNotificationCallback;

use sdv_comms_id::ServiceFqin;

use google_sdv_lifecycle::aidl::google::sdv::lifecycle::internal::IService::IService;
use google_sdv_service_bundles_registry::aidl::google::sdv::service_bundles_registry::{
    IRegistry::{BpRegistry as BpServiceBundlesRegistry, IRegistry as IServiceBundlesRegistry},
    ServiceBundleMetadata::ServiceBundleMetadata as ServiceBundleMetadataAidl,
};

use dashmap::DashMap;
use dashmap::mapref::entry::Entry::{self, Occupied};

use binder::Strong;
use log::{debug, info, warn};
use sdv_service_bundles_scheduling::get_scheduling_configuration_from_package;
use sdv_service_bundles_scheduling_proto::sdv_service_bundles_scheduling::{
    DeadlineSchedulingConfiguration, SchedulingPreset,
};
use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tracing::{Level, instrument};

use selinux_bindgen::setexeccon;

use sdv_status_rs::{SdvResult, SdvStatus, SdvStatusCode};

use crate::lifecycle_manager::data_dir_utils::get_service_bundle_data_dir_path;

use std::fs::{create_dir_all, metadata, remove_dir_all, set_permissions};
use std::io;
use std::os::unix::fs::{PermissionsExt, chown};
use std::sync::Mutex;
use std::sync::mpsc::SyncSender;
use std::sync::mpsc::sync_channel;
use std::time::Duration;

use nix::unistd::sync;

use mockall::automock;

use crate::lifecycle_manager::user_id_generator::{ComputedUserIdGenerator, UserIdGenerator};

const SELINUX_CONTEXT_FILE_PATH: &str = "/product/etc/service_bundle_contexts";
const DATA_DIR_ROOT_PATH: &str = "/data/service_bundle_data";

const SERVICE_BUNDLE_DEFAULT_DOMAIN: &CStr = c"u:r:untrusted_service_bundle:s0";
const SERVICE_BUNDLE_SCHEDULING_ENABLED_DOMAIN: &CStr = c"u:r:priority_service_bundle:s0";

/// Timeout for a service bundle runner to register itself; set high to accommodate slower hardware (e.g., Raspberry Pi).
/// The goal of this timeout is to prevent infinite wait on `launch_receiver`, *not* to prevent slow
/// service bundles from running.
// TODO: b/418710691 - Investigate optimal values given different hardware platforms
const PROCESS_REGISTRATION_TIMEOUT: Duration = Duration::from_secs(5);

const MAX_BUNDLES_MANAGEMENT_THREADS_PROP: &str = "ro.boot.sdv.max_bundles_management_threads";
const MAX_BUNDLES_MANAGEMENT_THREADS_DEFAULT: u32 = 12;

/// Trait used internally to allow mocking the Agent for unit testing the agent_wrapper.
#[automock]
pub(crate) trait LmAgent: Send + Sync {
    fn launch_service(
        &self,
        fqin_aidl: &ServiceFqinAidl,
        process_launcher: Arc<dyn ProcessLauncher>,
    ) -> SdvResult<()>;
    fn start_service(&self, fqin: &ServiceFqinAidl) -> SdvResult<()>;
    fn stop_service(&self, fqin: &ServiceFqinAidl) -> SdvResult<()>;
    fn shutdown_service(&self, fqin: &ServiceFqinAidl) -> SdvResult<()>;
    fn kill_service(&self, fqin: &ServiceFqinAidl) -> SdvResult<()>;
    fn get_service_bundle_state(&self, fqin: &ServiceFqinAidl) -> SdvResult<ServiceBundleState>;
    fn is_service_running(&self, fqin: &ServiceFqinAidl) -> SdvResult<bool>;
    fn dump(&self, writer: &mut dyn std::io::Write) -> Result<(), SdvStatus>;
    fn verify_fqin_for_process(
        &self,
        process_identifier: &ProcessIdentifier,
        local_fqin: &LocalServiceFqinAidl,
    ) -> SdvResult<()>;
}

pub struct Agent {
    // Metadata of all available service bundles in the VM.
    available_service_bundles_metadata: HashMap<ServiceBundleId, ServiceBundleMetadata>,
    // DashMap stores each bundle in `shards`, with RwLock per shard.
    // It allows to concurrently read one shard of bundles and modify another shard of bundles.
    service_bundles: DashMap<ServiceFqinAidl, ServiceBundle>,
    // A DashMap maintained for the purpose of implementing `verify_fqin_for_process()`. Contains
    // the same keys `service_bundles` with the same lifetime. The reason for not merging the
    // values stored in `service_bundle_process_identifiers` into `service_bundles` is that the
    // `shards` in `service_bundles` are kept locked for extensive periods while making certain
    // binder calls that would block `verify_fqin_for_process()`. In contrast, the `shards` in
    // `service_bundle_process_identifiers` are only locked briefly while inserting/removing an
    // element.
    service_bundle_process_identifiers: DashMap<LocalServiceFqinAidl, ProcessIdentifier>,
    // Maps a service bundle process to its qualified instance name.
    // O(1) reverse lookup map for the IIdentityRegistry. Kept in sync with
    // service_bundle_process_identifiers.
    process_to_qin_map: DashMap<ProcessIdentifier, LocalServiceFqinAidl>,
    // Mapping between service bundle and SELinux domain
    selinux_context_map: HashMap<String, CString>,
    // Scheduling presets mapping
    scheduling_presets: HashMap<String, SchedulingPreset>,
    user_id_generator: Box<dyn UserIdGenerator>,
    // Root path to the service bundle data directories.
    data_dir_root_path: PathBuf,
    // Mutex to prevent concurrent access to service bundle data directory creation logic
    data_dir_mutex: Mutex<()>,
    // Binder callbacks to be invoked when service bundle crash is detected
    crash_callbacks: Arc<Mutex<HashMap<u32, Strong<dyn IServiceBundleCrashNotificationCallback>>>>,
    selinux: Box<dyn Selinux>,
    // Field that allows timeout injection for test purposes.
    #[cfg(test)]
    test_service_registration_delay: Duration,
}

/// Trait to allow mocking SELinux operations.
#[automock]
pub trait Selinux: Send + Sync {
    /// Sets the SELinux security context for the next 'exec' call.
    fn setexeccon(&self, context: &CStr) -> i32;
}

pub struct AndroidSelinux;

impl Selinux for AndroidSelinux {
    fn setexeccon(&self, context: &CStr) -> i32 {
        // SAFETY: The 'context' CStr is guaranteed to be valid for the duration of the
        // 'setexeccon' call.
        unsafe { setexeccon(context.as_ptr()) }
    }
}

// Qualified Service Bundle name (package name + service bundle name),
// used as an id of Service Bundle (shared by all its instances)
#[derive(Eq, Hash, PartialEq, Debug)]
struct ServiceBundleId {
    package_name: String,
    service_bundle_name: String,
}

#[derive(Debug)]
struct ServiceBundleMetadata {
    native_library_path: String,
    scheduling_config: Option<DeadlineSchedulingConfiguration>,
    log_tag: Option<String>,
}

struct ServiceBundleBinder {
    binder: Strong<dyn IService>,
    // crash handler that stores the callback to be invoked
    // when service bundle crashes, we have to keep handler
    // alive as long as we want to receive crash notifications
    crash_handler: Box<dyn IServiceBundleCrashHandler>,
}

struct ServiceBundle {
    process: Box<dyn Process>,
    binder: Option<ServiceBundleBinder>,
    state: Option<ServiceBundleState>,
    launch_sender: SyncSender<()>,
}

fn to_local(fqin: &ServiceFqinAidl) -> LocalServiceFqinAidl {
    LocalServiceFqinAidl {
        sdvPackageName: fqin.sdvPackageName.clone(),
        serviceBundleName: fqin.serviceBundleName.clone(),
        serviceInstanceName: fqin.serviceInstanceName.clone(),
    }
}

impl ServiceBundle {
    fn new(process: Box<dyn Process>, launch_sender: SyncSender<()>) -> Self {
        Self { process, binder: None, state: None, launch_sender }
    }
}

impl LmAgent for Agent {
    #[instrument(skip(self, process_launcher))]
    fn launch_service(
        &self,
        fqin_aidl: &ServiceFqinAidl,
        process_launcher: Arc<dyn ProcessLauncher>,
    ) -> SdvResult<()> {
        crate::log_method_name!();

        let service_fqbn = ServiceBundleId {
            package_name: fqin_aidl.sdvPackageName.clone(),
            service_bundle_name: fqin_aidl.serviceBundleName.clone(),
        };

        info!("Starting service bundle with fqin: {fqin_aidl:?}");

        let Some(ServiceBundleMetadata { native_library_path, scheduling_config, log_tag }) =
            self.available_service_bundles_metadata.get(&service_fqbn)
        else {
            warn!("service bundle {fqin_aidl:?} is not available in the system");
            debug!(
                "The list of available service bundles is:\n{:#?}",
                &self.available_service_bundles_metadata
            );
            return SdvStatus::with_message(
                    SdvStatusCode::NotFound,
                    format!("Failed to launch service bundle {fqin_aidl:?}. Service bundle is not found in the service bundles registry")
                ).into();
        };

        debug!(
            "service bundle {} has path = {} from apex {}",
            service_fqbn.service_bundle_name, native_library_path, service_fqbn.package_name
        );

        let service_bundle_entry = self.service_bundles.entry(fqin_aidl.clone());
        if let Occupied(_) = service_bundle_entry {
            warn!(
                "Service bundle {} process is already launched.",
                service_fqbn.service_bundle_name
            );
            return SdvStatus::with_message(
                SdvStatusCode::AlreadyExists,
                format!("Failed to launch service bundle {fqin_aidl:?}. Service bundle was already launched.")
            ).into();
        };

        let fqin = ServiceFqin::try_from(fqin_aidl.clone()).map_err(|e| {
            SdvStatus::with_cause_and_message(
                SdvStatusCode::InvalidArgument,
                e,
                "Failed to convert FQIN from AIDL to internal representation",
            )
        })?;

        // we obtain the lock to prevent concurrent access to data dir creation
        let data_dir_lock = self.data_dir_mutex.lock().unwrap();
        let user_id = self.user_id_generator.get_or_generate_user_id_for_fqin(&fqin)?;

        debug!("Generated user id {user_id} for service bundle {fqin:?}");

        let service_bundle_data_dir_path_buf =
            get_service_bundle_data_dir_path(&self.data_dir_root_path, &fqin);
        if let Err(e) =
            Self::create_data_dir_if_not_exists(service_bundle_data_dir_path_buf.as_path(), user_id)
        {
            // we remove the created dir if setting owner failed
            // result is ignored in case directory wasn't created in the first place
            let result = remove_dir_all(service_bundle_data_dir_path_buf);
            warn!("Cleaning up data directory after failed creation, result: {result:?}");
            return SdvStatus::with_cause_and_message(
                SdvStatusCode::Internal,
                e,
                format!("Failed to launch service bundle {fqin_aidl:?}. Creation of the service bundle data directory failed.")
            ).into();
        };

        drop(data_dir_lock);
        self.set_selinux_domain(&fqin, scheduling_config.as_ref())?;

        // TODO: b/441000692 - there's a race condition for service discovery querying data from
        //       service_bundle_process_identifiers for the service bundle process being spawned
        //       here before that data is inserted in finish_launch_service(), immediately after
        //       spawning the new process succeeded. In theory, with a low probability, during the
        //       the brief interval while service_bundle_process_identifiers is not updated, the
        //       service bundle could make a register identity call to service discovery which, in
        //       turn, would call the lifecycle manager and trigger verify_fqin_for_process() which
        //       uses service_bundle_process_identifiers.
        let is_elevated = self.is_scheduling_config_elevated(scheduling_config.as_ref());

        match process_launcher.spawn(
            native_library_path,
            &fqin,
            user_id,
            log_tag.clone(),
            is_elevated,
        ) {
            Ok(child) => {
                debug!(
                    "Executing '{}' [with {fqin:?}] as library from {native_library_path}",
                    service_fqbn.service_bundle_name,
                );

                self.finish_launch_service(
                    &fqin,
                    fqin_aidl,
                    child,
                    user_id,
                    service_bundle_entry,
                    scheduling_config.as_ref(),
                )?
            }
            Err(e) => {
                return SdvStatus::with_cause_and_message(
                    SdvStatusCode::Internal,
                    e,
                    format!("Failed to launch service bundle {fqin_aidl:?}. Service bundle runner process couldn't be started")
                ).into();
            }
        }

        Ok(())
    }

    #[instrument(skip(self))]
    fn shutdown_service(&self, fqin: &ServiceFqinAidl) -> SdvResult<()> {
        crate::log_method_name!();

        let Occupied(mut service_bundle_entry) = self.service_bundles.entry(fqin.clone()) else {
            return SdvStatus::with_message(
                SdvStatusCode::NotFound,
                format!("Failed to shutdown service bundle {fqin:?}. Service bundle is not found. Probably, it wasn't launched.")
            ).into();
        };

        // Remove the service bundle binder as we are shutting down
        let Some(mut service) = service_bundle_entry.get_mut().binder.take() else {
            return SdvStatus::with_message(
                SdvStatusCode::NotFound,
                format!("Failed to shutdown service bundle {fqin:?}. Service bundle didn't register to get lifecycle notifications. Probably, it crashed after launching.")
            ).into();
        };

        if let Err(e) = service.binder.onDestroy() {
            // todo: should we destroy here?
            // todo: should we put the binder reference back into the map?
            return SdvStatus::with_cause_and_message(
                SdvStatusCode::Internal,
                e,
                format!("Failed to shutdown service bundle {fqin:?}. Service bundle on_destroy method failed.")
            ).into();
        }

        debug!("Service bundle {fqin:?} is destroyed");

        self.unregister_process_id(&to_local(fqin));
        // removing the crash callback here to prevent it from being called
        // when we terminate the process
        let _ = service.crash_handler.unregister_crash_callback();
        service_bundle_entry.remove().process.terminate()
    }

    #[instrument(skip(self))]
    fn start_service(&self, fqin: &ServiceFqinAidl) -> SdvResult<()> {
        crate::log_method_name!();

        let Some(service_bundle) = self.service_bundles.get(fqin) else {
            return SdvStatus::with_message(
                SdvStatusCode::NotFound,
                format!("Failed to start service bundle {fqin:?}. Service bundle is not found. Probably, it wasn't launched.")
            ).into();
        };

        let Some(ref service) = service_bundle.binder else {
            return SdvStatus::with_message(
                SdvStatusCode::NotFound,
                format!("Failed to start service bundle {fqin:?}. Service bundle didn't register to get lifecycle notifications. Probably, it crashed after launching.")
            ).into();
        };

        if service_bundle.state.is_none() {
            return SdvStatus::with_message(
                SdvStatusCode::NotFound,
                format!(
                    "Failed to start service bundle {fqin:?}. Service bundle doesn't have state."
                ),
            )
            .into();
        };

        let sb_clone = service.binder.clone();
        drop(service_bundle);

        if let Err(e) = sb_clone.onStart() {
            self.alter_service_bundle_state(fqin, ServiceBundleState::Created);
            return SdvStatus::with_cause_and_message(
                SdvStatusCode::Internal,
                e,
                format!("Failed to start service bundle {fqin:?}. Service bundle on_start method failed.")
            ).into();
        } else {
            self.alter_service_bundle_state(fqin, ServiceBundleState::Started);
        }

        debug!("Service bundle {fqin:?} is started");
        Ok(())
    }

    #[instrument(skip(self))]
    fn stop_service(&self, fqin: &ServiceFqinAidl) -> SdvResult<()> {
        crate::log_method_name!();

        let Some(service_bundle) = self.service_bundles.get(fqin) else {
            return SdvStatus::with_message(
                SdvStatusCode::NotFound,
                format!("Failed to stop service bundle {fqin:?}. Service bundle is not found. Probably, it wasn't launched.")
            ).into();
        };

        let Some(ref service) = service_bundle.binder else {
            return SdvStatus::with_message(
                SdvStatusCode::NotFound,
                format!("Failed to stop service bundle {fqin:?}. Service bundle didn't register to get lifecycle notifications. Probably, it crashed after launching.")
            ).into();
        };

        if service_bundle.state.is_none() {
            return SdvStatus::with_message(
                SdvStatusCode::NotFound,
                format!(
                    "Failed to stop service bundle {fqin:?}. Service bundle doesn't have state."
                ),
            )
            .into();
        };

        let sb_clone = service.binder.clone();
        drop(service_bundle);

        if let Err(e) = sb_clone.onStop() {
            self.alter_service_bundle_state(fqin, ServiceBundleState::Started);
            return SdvStatus::with_cause_and_message(
                SdvStatusCode::Internal,
                e,
                format!(
                    "Failed to stop service bundle {fqin:?}. Service bundle on_stop method failed."
                ),
            )
            .into();
        } else {
            self.alter_service_bundle_state(fqin, ServiceBundleState::Created);
        }

        debug!("Service bundle {fqin:?} is stopped");
        Ok(())
    }

    #[instrument(skip(self))]
    fn kill_service(&self, fqin: &ServiceFqinAidl) -> SdvResult<()> {
        crate::log_method_name!();

        let service_bundle_name = &fqin.serviceBundleName;

        let Occupied(mut service_bundle_entry) = self.service_bundles.entry(fqin.clone()) else {
            return SdvStatus::with_message(
                SdvStatusCode::NotFound,
                format!("Failed to kill service bundle {fqin:?}. Service bundle is not found. Probably, it wasn't launched.")
            ).into();
        };

        info!("killing {service_bundle_name}");
        if let Err(e) = service_bundle_entry.get_mut().process.kill() {
            warn!("could not kill service{service_bundle_name}: {e}");
        } else {
            // Service bundle process was killed so we remove it from the list
            self.unregister_process_id(&to_local(fqin));
            service_bundle_entry.remove();
        }

        Ok(())
    }

    #[instrument(skip(self))]
    fn get_service_bundle_state(&self, fqin: &ServiceFqinAidl) -> SdvResult<ServiceBundleState> {
        crate::log_method_name!();

        let service_bundle_name = &fqin.serviceBundleName;

        debug!("Getting service bundle state for {service_bundle_name}");

        let service_running = self.is_service_running(fqin);

        let Occupied(service_bundle_entry) = self.service_bundles.entry(fqin.clone()) else {
            debug!("Service bundle {service_bundle_name} doesn't exist in the service bundle map");
            return Err(SdvStatus::with_message(
                SdvStatusCode::NotFound,
                format!(
                    "Failed to get entry for the service bundle {fqin:?}. Service bundle didn't register to get lifecycle notifications. Probably, it wasn't launched."
                ),
            ));
        };

        let Some(bundle_state) = service_bundle_entry.get().state else {
            debug!("Service bundle {service_bundle_name} state doesn't exist");
            return Err(SdvStatus::with_message(
                SdvStatusCode::NotFound,
                format!(
                    "Failed to get state for the service bundle {fqin:?}. Service bundle didn't register to get lifecycle notifications. Probably, it crashed after launching."
                ),
            ));
        };

        debug!("Service bundle {service_bundle_name} state is {bundle_state}");

        if service_running.unwrap_or(false) {
            Ok(bundle_state)
        } else {
            warn!(
                "Service bundle {service_bundle_name} should be running. but it's not. Removing it from all internal structures."
            );
            self.unregister_process_id(&to_local(fqin));
            service_bundle_entry.remove();
            Err(SdvStatus::with_message(
                SdvStatusCode::NotFound,
                format!(
                    "Failed to get state for the service bundle {fqin:?}. Service bundle is not found. Probably, it wasn't launched."
                ),
            ))
        }
    }

    #[instrument(skip(self))]
    fn is_service_running(&self, fqin: &ServiceFqinAidl) -> SdvResult<bool> {
        crate::log_method_name!();

        let service_bundle_name = &fqin.serviceBundleName;

        debug!("Getting service bundle metadata for {service_bundle_name} from bundle state map");
        let Some(mut service_bundle) = self.service_bundles.get_mut(fqin) else {
            warn!("can't find the service {service_bundle_name}");
            return Ok(false);
        };

        debug!(
            "Found service bundle metadata for {service_bundle_name}. Checking if process is running"
        );
        match service_bundle.process.try_wait() {
            Ok(Some(_status)) => {
                debug!("Service bundle {service_bundle_name} process exited");
                Ok(false)
            }
            Ok(_) => {
                if service_bundle
                    .binder
                    .as_ref()
                    .is_some_and(|binder| binder.binder.as_binder().ping_binder().is_ok())
                {
                    debug!(
                        "Service bundle {service_bundle_name} process is running and binder is alive"
                    );
                    return Ok(true);
                }
                warn!("Process for {service_bundle_name} is running, but binder is not alive.");
                if let Err(e) = service_bundle.process.kill() {
                    warn!("Could not kill service{service_bundle_name}: {e}");
                }
                Ok(false)
            }
            Err(e) => {
                warn!("can't try_wait child: {e}");
                Ok(false)
            }
        }
    }

    /// Outputs debugging information about the service bundles in a table format.
    /// This is a debugging interface which is also used as part of standard Android
    /// bug reports.
    ///
    /// For manual usage:
    /// dumpsys google.sdv.lifecycle.ILifecycleManager/default
    ///
    /// Requires root for execution.
    ///
    /// For each running service bundle shows the following information:
    /// - UID (user id) of the running service bundle process
    /// - State of the service bundle
    /// - FQIN of the service bundle
    ///
    /// Warning: never started and destroyed service bundles are not shown in the output.
    fn dump(&self, writer: &mut dyn std::io::Write) -> Result<(), SdvStatus> {
        let _ = writeln!(writer, "{:<12}{:<12}FQIN", "UID", "State");

        for entry in self.service_bundles.iter() {
            let state_str = entry
                .value()
                .state
                .map_or_else(|| "None".to_string(), |state_val| state_val.to_string());
            let fqin = ServiceFqin::try_from(entry.key().clone()).map_err(|e| {
                SdvStatus::with_cause_and_message(
                    SdvStatusCode::InvalidArgument,
                    e,
                    "Failed to convert FQIN from AIDL to internal representation",
                )
            })?;

            let user_id = self.user_id_generator.get_or_generate_user_id_for_fqin(&fqin)?;
            let _ = writeln!(writer, "{user_id:<12}{state_str:<12}{fqin}");
        }
        Ok(())
    }

    #[instrument(skip(self))]
    fn verify_fqin_for_process(
        &self,
        expected_process_identifier: &ProcessIdentifier,
        local_fqin: &LocalServiceFqinAidl,
    ) -> SdvResult<()> {
        crate::log_method_name!();

        let Some(actual_process_identifier) =
            self.service_bundle_process_identifiers.get(local_fqin)
        else {
            return Err(SdvStatus::with_message(
                SdvStatusCode::NotFound,
                format!("Failed to get entry for the service bundle {local_fqin:?}."),
            ));
        };

        if *expected_process_identifier == *actual_process_identifier {
            Ok(())
        } else {
            Err(SdvStatus::with_message(
                SdvStatusCode::Unknown,
                format!(
                    "ProcessIdentifier mismatch. Expected: {expected_process_identifier:?}, Actual: {actual_process_identifier:?}"
                ),
            ))
        }
    }
}

impl Agent {
    pub fn new(
        available_service_bundles_metadata: Vec<ServiceBundleMetadataAidl>,
        selinux_context_map: HashMap<String, CString>,
        scheduling_presets: HashMap<String, SchedulingPreset>,
        user_id_generator: Box<dyn UserIdGenerator + Send + Sync>,
        data_dir_root_path: PathBuf,
        selinux: Box<dyn Selinux>,
        #[cfg(test)] test_service_registration_delay: Duration,
    ) -> Agent {
        let available_service_bundles_metadata = available_service_bundles_metadata
            .into_iter()
            .map(|metadata| {
                let scheduling_config = Self::parse_scheduling_config(&metadata);
                (
                    ServiceBundleId {
                        package_name: metadata.packageName,
                        service_bundle_name: metadata.name,
                    },
                    ServiceBundleMetadata {
                        native_library_path: metadata.nativeLibraryPath,
                        scheduling_config,
                        log_tag: metadata.logTag,
                    },
                )
            })
            .collect();

        Agent {
            available_service_bundles_metadata,
            service_bundles: DashMap::new(),
            service_bundle_process_identifiers: DashMap::new(),
            process_to_qin_map: DashMap::new(),
            selinux_context_map,
            scheduling_presets,
            user_id_generator,
            data_dir_root_path,
            data_dir_mutex: Mutex::new(()),
            crash_callbacks: Arc::new(Mutex::new(HashMap::new())),
            selinux,
            #[cfg(test)]
            test_service_registration_delay,
        }
    }

    fn parse_scheduling_config(
        metadata: &ServiceBundleMetadataAidl,
    ) -> Option<DeadlineSchedulingConfiguration> {
        let relative_path = metadata.schedulingConfigPath.as_ref()?;
        get_scheduling_configuration_from_package(&metadata.packageName, relative_path)
            .map_err(|e| warn!("Failed to get scheduling config for {}: {e}", metadata.name))
            .ok()
    }

    fn finish_launch_service(
        &self,
        fqin: &ServiceFqin,
        fqin_aidl: &ServiceFqinAidl,
        mut process: Box<dyn Process>,
        user_id: u32,
        service_bundle_entry: Entry<ServiceFqinAidl, ServiceBundle>,
        scheduling_config: Option<&DeadlineSchedulingConfiguration>,
    ) -> SdvResult<()> {
        let (launch_sender, launch_receiver) = sync_channel(0);
        let pid = process.id();
        let uid = user_id.try_into().map_err(|e| {
            SdvStatus::with_cause_and_message(
                SdvStatusCode::Internal,
                e,
                "UID value out of range: {user_id}",
            )
        })?;

        if let Some(config) = scheduling_config {
            if let Err(e) = self.apply_scheduling(config, pid) {
                warn!("Failed to apply scheduling for process {pid}: {e}");
            }
        }

        if let Err(e) = process.signal_continue() {
            warn!("Failed to signal process {pid} to continue: {e}");
        }

        let process_identifier = ProcessIdentifier { pid: pid as i64, uid };
        service_bundle_entry.insert(ServiceBundle::new(process, launch_sender));

        self.register_process_id(to_local(fqin_aidl), process_identifier);

        // Waiting for service bundle runner process to register itself (see `register_service`).
        let launch_signal = launch_receiver.recv_timeout(PROCESS_REGISTRATION_TIMEOUT);
        // Regardless of whether we received signal within expected timeout or not,
        // we don't expect any more signals at this point.
        drop(launch_receiver);

        if let Err(e) = launch_signal {
            self.unregister_process_id(&to_local(fqin_aidl));
            if let Some((_, mut sb)) = self.service_bundles.remove(fqin_aidl) {
                let _ = sb.process.terminate();
            };
            return SdvStatus::with_cause_and_message(
                SdvStatusCode::Internal,
                e,
                format!(
                    "Failed to launch service bundle {fqin_aidl:?}. Service bundle runner \
                    didn't register"
                ),
            )
            .into();
        }

        debug!("Received signal from Service bundle {fqin:?} registration");

        let service_bundle_entry = self.service_bundles.entry(fqin_aidl.clone());
        let Occupied(mut service_bundle) = service_bundle_entry else {
            return SdvStatus::with_message(
                SdvStatusCode::NotFound,
                format!(
                    "Failed to create service bundle {fqin:?}. Service bundle is not found when \
                    resuming launch."
                ),
            )
            .into();
        };

        let Some(ref service) = service_bundle.get_mut().binder else {
            return SdvStatus::with_message(
                SdvStatusCode::NotFound,
                format!(
                    "Failed to create service bundle {fqin:?}. Service bundle didn't register \
                    to get lifecycle notifications. Probably, it crashed after launching."
                ),
            )
            .into();
        };

        if let Err(why) = service.binder.onCreate() {
            // If onCreate fails, the service bundle is considered to not exist.
            // We remove it from the map.
            service_bundle.remove();
            return SdvStatus::with_cause_and_message(
                SdvStatusCode::Internal,
                why,
                format!(
                    "Failed to register service bundle {fqin:?}. Service bundle 'on_create' \
                    method failed."
                ),
            )
            .into();
        } else {
            service_bundle.get_mut().state.replace(ServiceBundleState::Created);
        }

        debug!("Service bundle {fqin:?} is created");
        Ok(())
    }

    fn calculate_selinux_domain(
        &self,
        fqin: &ServiceFqin,
        scheduling_config: Option<&DeadlineSchedulingConfiguration>,
    ) -> &CStr {
        let service_bundle_package_name = fqin.package_name().name();
        let service_bundle_name = fqin.service_name().name();
        let service_bundle_package_and_name =
            format!("{service_bundle_package_name}.{service_bundle_name}");

        let default_domain = SERVICE_BUNDLE_DEFAULT_DOMAIN;
        let priority_domain = SERVICE_BUNDLE_SCHEDULING_ENABLED_DOMAIN;

        // The domain is selected based on the following precedence:
        // 1. Explicit override from the SELinux context map (if present).
        // 2. Privileged domain if scheduling configuration justifies it.
        // 3. Default untrusted domain.
        if let Some(domain) = self.selinux_context_map.get(&service_bundle_package_and_name) {
            domain
        } else {
            let is_privileged = if let Some(config) = scheduling_config {
                if let Some(preset_name) = &config.scheduling_preset_name {
                    // If a preset is used, the domain is privileged ONLY if the preset
                    // explicitly allows it via the 'is_privileged' flag.
                    self.scheduling_presets
                        .get(preset_name)
                        .and_then(|preset| preset.is_privileged)
                        .unwrap_or(false)
                } else {
                    // If no preset is used, but there are specific thread configurations,
                    // we grant the priority domain to allow the service to adjust its threads.
                    !config.thread_scheduling_configuration.is_empty()
                }
            } else {
                false
            };

            if is_privileged { priority_domain } else { default_domain }
        }
    }

    fn set_selinux_domain(
        &self,
        fqin: &ServiceFqin,
        scheduling_config: Option<&DeadlineSchedulingConfiguration>,
    ) -> SdvResult<()> {
        let selinux_domain = self.calculate_selinux_domain(fqin, scheduling_config);

        debug!("Setting SELinux policy [{selinux_domain:?}] for the service bundle runner.");

        let result = self.selinux.setexeccon(selinux_domain);
        if result != 0 {
            return SdvStatus::with_message(
                SdvStatusCode::Internal,
                format!(
                    "Failed to set desired SELinux policy for the service bundle runner. \
                    Error code: {}. Errno: {}",
                    result,
                    std::io::Error::last_os_error()
                ),
            )
            .into();
        }

        debug!("SELinux policy for the service bundle runner was successfully set.");

        Ok(())
    }

    fn create_data_dir_if_not_exists(
        service_bundle_data_dir_path: &Path,
        owner_user_id: u32,
    ) -> io::Result<()> {
        if !service_bundle_data_dir_path.exists() {
            debug!(
                "Service bundle data directory {} doesn't exist. Creating...",
                service_bundle_data_dir_path.display()
            );

            create_dir_all(service_bundle_data_dir_path)?;

            chown(service_bundle_data_dir_path, Some(owner_user_id), None)?;

            let service_bundle_data_dir_parent =
                service_bundle_data_dir_path.parent().ok_or_else(|| {
                    io::Error::other(format!(
                        "Failed to get service bundle data dir {} parent folder",
                        service_bundle_data_dir_path.display()
                    ))
                })?;

            let mut permissions = service_bundle_data_dir_parent.metadata()?.permissions();

            // Adding execute permissions for everyone for the parent directory. Execute permission
            // allows accessing the directory content (but not listing it). To be able to use its
            // data directory, the service bundle needs execute permissions on all parent
            // directories of the service bundle data directory. Executable flag for
            // the service bundle root data directory is already set by init, so we only
            // need to set it for the service bundle data directory itself.
            permissions.set_mode(0o771);
            set_permissions(service_bundle_data_dir_parent, permissions)?;
            // Syncing to disk to avoid the loss of the created service bundle data dir if power is off.
            sync();
        } else {
            let is_dir = metadata(service_bundle_data_dir_path)?.is_dir();
            if !is_dir {
                return Err(io::Error::other(format!(
                    "Service bundle data dir path {} appears to be a file, should be dir",
                    service_bundle_data_dir_path.display()
                )));
            }
        }

        Ok(())
    }

    fn alter_service_bundle_state(&self, fqin: &ServiceFqinAidl, state: ServiceBundleState) {
        self.service_bundles.alter(fqin, |_, mut service_bundle| {
            service_bundle.state.replace(state);
            service_bundle
        });
    }

    fn resolve_scheduling_preset(&self, preset_name: &str) -> Option<i32> {
        self.scheduling_presets
            .get(preset_name)
            .and_then(|preset| preset.thread_scheduling_configuration.as_ref())
            .and_then(|thread_config| thread_config.nice_value)
    }

    pub(crate) fn is_scheduling_config_elevated(
        &self,
        scheduling_config: Option<&DeadlineSchedulingConfiguration>,
    ) -> bool {
        scheduling_config
            .and_then(|config| config.scheduling_preset_name.as_ref())
            .and_then(|preset_name| {
                self.scheduling_presets.get(preset_name).map(|preset| {
                    let resolved_nice = self.resolve_scheduling_preset(preset_name);
                    super::scheduling::is_scheduling_preset_elevated(preset, resolved_nice)
                })
            })
            .unwrap_or(false)
    }

    fn apply_scheduling(
        &self,
        config: &DeadlineSchedulingConfiguration,
        pid: u32,
    ) -> SdvResult<()> {
        if let Some(preset_name) = config.scheduling_preset_name.as_ref() {
            if let Some(preset) = self.scheduling_presets.get(preset_name) {
                if let Some(nice_value) = self.resolve_scheduling_preset(preset_name) {
                    super::scheduling::apply_process_nice_value(pid, nice_value, preset_name);
                }
                super::scheduling::apply_preset_rlimits(pid, preset, preset_name);
            } else {
                warn!("Unknown scheduling preset: {preset_name}");
            }
        }

        Ok(())
    }

    pub fn get_pid(&self) -> SdvResult<i64> {
        crate::log_method_name!();
        Ok(std::process::id().into())
    }

    #[instrument(skip(self, service, service_bundle_crash_handler))]
    pub fn register_service(
        &self,
        fqin: &ServiceFqinAidl,
        service: Strong<dyn IService>,
        mut service_bundle_crash_handler: Box<dyn IServiceBundleCrashHandler>,
    ) -> SdvResult<()> {
        crate::log_method_name!();

        let service_bundle_name = &fqin.serviceBundleName;

        let Occupied(mut service_bundle) = self.service_bundles.entry(fqin.clone()) else {
            return SdvStatus::with_message(
                SdvStatusCode::NotFound,
                format!("Failed to register service bundle {fqin:?}. Service bundle is not found. Probably, it wasn't launched.")
            ).into();
        };

        // checking that the callers was created as a child of `agent`
        // the conversion to i64 is as result of a type mismatch between
        // `child.id()` and `ThreadState::get_calling_pid()`
        // seems PID is defined in one as u32 and as i32 in the other
        let child_id: i64 = service_bundle.get().process.id().into();
        let calling_pid: i64 = ThreadState::get_calling_pid().into();
        if child_id != calling_pid {
            warn!(
                "Didn't register {service_bundle_name} - (ThreadState::get_calling_pid() \
                == {calling_pid}), was expecting {child_id}"
            );
        };

        let fqin_clone = fqin.clone();
        let crash_callbacks = self.crash_callbacks.clone();
        let callback = move || {
            debug!("Oops, {fqin_clone:?} process has crashed. Notifying all crash subscribers.");

            let crash_callbacks = crash_callbacks.lock().unwrap();

            for (caller_uid, callback) in &*crash_callbacks {
                if let Err(e) = callback.onServiceBundleCrash(&fqin_clone) {
                    debug!(
                        "Failed to invoke the crash callback for the client with UID {caller_uid}. Error: {e}"
                    );
                }
            }
        };

        service_bundle_crash_handler.register_crash_callback(Box::new(callback))?;

        let sb_binder = ServiceBundleBinder {
            binder: service.clone(),
            crash_handler: service_bundle_crash_handler,
        };
        let _ = service_bundle.get_mut().binder.insert(sb_binder);

        #[cfg(test)]
        std::thread::sleep(self.test_service_registration_delay);

        debug!("Service bundle {fqin:?} is created, notifying pending launch_service");
        if let Err(why) = service_bundle.get().launch_sender.send(()) {
            return SdvStatus::with_cause_and_message(
                SdvStatusCode::Internal,
                why,
                format!("Failed to register service bundle {fqin:?}. Notifying pending 'launch_service' has failed.")
            ).into();
        };

        Ok(())
    }

    #[instrument(skip(self))]
    pub fn unregister_service(&self, fqin: &ServiceFqinAidl) -> SdvResult<()> {
        crate::log_method_name!();

        let service_bundle_name = &fqin.serviceBundleName;

        let Some(mut service_bundle) = self.service_bundles.get_mut(fqin) else {
            warn!("Service bundle not found for {service_bundle_name}");
            return Ok(());
        };

        if service_bundle.binder.take().is_none() {
            warn!("Service controller not found to remove for {service_bundle_name}");
        }
        if service_bundle.state.take().is_none() {
            warn!("Service bundle state not found to remove for {service_bundle_name}");
        }

        Ok(())
    }

    pub fn subscribe_to_crash_notification(
        &self,
        caller_uid: u32,
        notification_callback: Strong<dyn IServiceBundleCrashNotificationCallback>,
    ) -> SdvResult<()> {
        let mut crash_callbacks = self.crash_callbacks.lock().unwrap();

        let previous_callback = crash_callbacks.insert(caller_uid, notification_callback);
        if previous_callback.is_some() {
            warn!("Overwriting previously stored callback for the caller with UID {caller_uid}");
        }

        Ok(())
    }

    pub fn unsubscribe_to_crash_notification(&self, caller_uid: u32) -> SdvResult<()> {
        let mut crash_callbacks = self.crash_callbacks.lock().unwrap();

        let crash_callback = crash_callbacks.remove(&caller_uid);
        if crash_callback.is_none() {
            warn!(
                "Attempt to unsubscribe the caller with UID {caller_uid} from crash notifications but caller didn't subscribe before"
            );
        }

        Ok(())
    }

    #[instrument]
    pub fn start_agent() -> SdvResult<()> {
        crate::log_method_name!();
        let descriptor = <BpServiceBundlesRegistry as IServiceBundlesRegistry>::get_descriptor()
            .to_owned()
            + "/default";
        let service_bundles_registry = binder::wait_for_interface::<dyn IServiceBundlesRegistry>(
            &descriptor,
        )
        .map_err(|e| {
            SdvStatus::with_cause_and_message(
                SdvStatusCode::Internal,
                e,
                "Failed to obtain service bundles registry interface",
            )
        })?;

        let available_service_bundles_metadata =
            service_bundles_registry.getAvailableServiceBundlesMetadata().map_err(|e| {
                SdvStatus::with_cause_and_message(
                    SdvStatusCode::Internal,
                    e,
                    "Failed to obtain metadata from service bundles registry",
                )
            })?;

        let parser =
            ServiceBundleSELinuxContextFileParser::new(PathBuf::from(SELINUX_CONTEXT_FILE_PATH));
        let selinux_context_map = parser.parse().map_err(|e| {
            SdvStatus::with_cause_and_message(
                SdvStatusCode::Internal,
                e,
                "Failed to parse service bundle selinux context file",
            )
        })?;

        let config_path = read_lifecycle_config_path()?;
        let lifecycle_config_parser = LifecycleConfigFileParser::new(config_path);
        let lifecycle_config = lifecycle_config_parser.parse()?;

        let data_dir_root_path = PathBuf::from(DATA_DIR_ROOT_PATH);
        let user_id_generator = ComputedUserIdGenerator::new(&data_dir_root_path).map_err(|e| {
            SdvStatus::with_cause_and_message(
                SdvStatusCode::Internal,
                e,
                "Failed to initialize user id generator",
            )
        })?;

        // Start the Lifecycle Manager service
        let agent = Arc::new(Agent::new(
            available_service_bundles_metadata,
            selinux_context_map,
            lifecycle_config.scheduling_presets,
            Box::new(user_id_generator),
            data_dir_root_path,
            Box::new(AndroidSelinux),
            #[cfg(test)]
            Duration::ZERO,
        ));

        ServiceProcess::add(Arc::clone(&agent))?;

        ServiceManagerController::add(Arc::clone(&agent))?;

        if sdv_middleware_flags::spiffe() {
            crate::lifecycle_manager::binder::identity_registry::IdentityRegistryService::add(
                Arc::clone(&agent),
            )?;
        }

        ServiceBundleCrashNotificationService::register_as_binder_service(Arc::clone(&agent))?;

        log::debug!("sdv_lifecycle_agent has started successfully");
        if let Err(e) =
            rustutils::android::system_properties::write("ro.sdv.lc.state.ready", "true")
        {
            log::error!("Couldn't write property 'ro.sdv.lc.state.ready': {e}");
        }
        tracing::event!(Level::DEBUG, "sdv_lifecycle_agent has started successfully");

        debug!("Starting and Joining thread pool");
        binder::ProcessState::set_thread_pool_max_thread_count(get_max_thread_pool_size(
            AndroidPropertyReader {},
        ));
        binder::ProcessState::start_thread_pool();
        binder::ProcessState::join_thread_pool();
        Ok(())
    }

    pub fn get_identity_of_process(
        &self,
        process_identifier: &ProcessIdentifier,
    ) -> SdvResult<LocalServiceFqinAidl> {
        crate::log_method_name!();
        self.process_to_qin_map.get(process_identifier).as_deref().cloned().ok_or_else(|| {
            let error_message = format!("No identity found for process: {process_identifier:?}");
            SdvStatus::with_message(SdvStatusCode::InvalidArgument, error_message)
        })
    }

    fn register_process_id(&self, local_fqin: LocalServiceFqinAidl, process_id: ProcessIdentifier) {
        if sdv_middleware_flags::spiffe() {
            self.process_to_qin_map.insert(process_id.clone(), local_fqin.clone());
        }
        self.service_bundle_process_identifiers.insert(local_fqin, process_id);
    }

    fn unregister_process_id(&self, local_fqin: &LocalServiceFqinAidl) {
        if let Some((_, process_id)) = self.service_bundle_process_identifiers.remove(local_fqin) {
            if sdv_middleware_flags::spiffe() {
                self.process_to_qin_map.remove(&process_id);
            }
        }
    }
}

#[automock]
pub trait SystemPropertyReader {
    fn read(&self, name: &str) -> anyhow::Result<Option<String>>;
}

pub struct AndroidPropertyReader;

impl SystemPropertyReader for AndroidPropertyReader {
    fn read(&self, name: &str) -> anyhow::Result<Option<String>> {
        Ok(rustutils::android::system_properties::read(name)?)
    }
}

fn get_max_thread_pool_size(property_reader: impl SystemPropertyReader) -> u32 {
    // TODO(b/426515948): Consider limiting max / min property value.
    let max_bundles_management_threads =
        match property_reader.read(MAX_BUNDLES_MANAGEMENT_THREADS_PROP) {
            Ok(Some(prop_str)) => prop_str.parse::<u32>().unwrap_or_else(|_| {
                warn!(
                    "Could not parse service bundles parallelism property \
                    {MAX_BUNDLES_MANAGEMENT_THREADS_PROP}, check sys config. \
                    Using the default binder call threads: \
                    {MAX_BUNDLES_MANAGEMENT_THREADS_DEFAULT}"
                );
                MAX_BUNDLES_MANAGEMENT_THREADS_DEFAULT
            }),
            _ => {
                warn!(
                    "Could not read service bundles parallelism property \
                {MAX_BUNDLES_MANAGEMENT_THREADS_PROP}, check sys config. \
                Using the default binder call threads: {MAX_BUNDLES_MANAGEMENT_THREADS_DEFAULT}"
                );
                MAX_BUNDLES_MANAGEMENT_THREADS_DEFAULT
            }
        };

    // We need at least two Binder pool threads per service bundle management API call.
    // "+8" is a constant to keep the status quo:
    // 12 Orchestration threads correspond to max 32 LifecycleManager thread pool size.
    max_bundles_management_threads * 2 + 8
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lifecycle_manager::service_process::{MockProcess, MockProcessLauncher};
    use google_sdv_lifecycle::aidl::google::sdv::lifecycle::internal::IService::{
        BnService, MockIService,
    };
    use sdv_service_bundles_scheduling_proto::sdv_service_bundles_scheduling::{
        SchedulingPreset, ThreadSchedulingConfiguration,
    };

    use google_sdv_lifecycle_crash_notification_aidl::aidl::google::sdv::lifecycle::internal::crash_notification::IServiceBundleCrashNotificationCallback::{BnServiceBundleCrashNotificationCallback, MockIServiceBundleCrashNotificationCallback};

    use anyhow::anyhow;
    use binder::BinderFeatures;
    use google_sdv_service_bundles_registry::aidl::google::sdv::service_bundles_registry::ServiceBundleMetadata::ServiceBundleMetadata;
    use super::ServiceBundleMetadata as AgentBundleMetadata;

    use crate::lifecycle_manager::service_bundle_crash_handler::MockIServiceBundleCrashHandler;

    use crate::lifecycle_manager::user_id_generator::MockUserIdGenerator;

    use std::fs;
    use std::os::android::fs::MetadataExt;
    use std::sync::mpsc::sync_channel;
    use std::thread;
    use tempfile::TempDir;

    fn create_test_fqin(service_bundle_name: &str) -> ServiceFqinAidl {
        ServiceFqinAidl {
            sdvVmName: "local".to_owned(),
            sdvPackageName: "com.google.test".to_owned(),
            serviceBundleName: service_bundle_name.to_owned(),
            serviceInstanceName: "instance".to_owned(),
        }
    }

    fn create_test_local_fqin(service_bundle_name: &str) -> LocalServiceFqinAidl {
        to_local(&create_test_fqin(service_bundle_name))
    }

    fn create_test_service_bundle_metadata(fqin: &ServiceFqinAidl) -> ServiceBundleMetadata {
        ServiceBundleMetadata {
            name: fqin.serviceBundleName.clone(),
            versionNumber: 1,
            versionName: "1".to_string(),
            packageName: fqin.sdvPackageName.clone(),
            ..Default::default()
        }
    }

    /// Creates an Agent that uses a random temporary folder as a data directory.
    /// Returns an instance of the Agent and a scoped TempDir.
    fn create_test_agent_with_temp_datadir(
        metadata: Vec<ServiceBundleMetadataAidl>,
        user_id_generator: Box<dyn UserIdGenerator + Send + Sync>,
    ) -> (Arc<Agent>, TempDir) {
        create_test_agent_with_temp_datadir_and_registration_delay(
            metadata,
            user_id_generator,
            Duration::ZERO,
        )
    }

    fn create_test_agent_with_temp_datadir_and_registration_delay(
        metadata: Vec<ServiceBundleMetadataAidl>,
        user_id_generator: Box<dyn UserIdGenerator + Send + Sync>,
        test_service_registration_delay: Duration,
    ) -> (Arc<Agent>, TempDir) {
        let temp_dir = tempfile::tempdir().unwrap();
        let mut mock_selinux = MockSelinux::new();
        // By default, allow setexeccon to be called and return success (0).
        mock_selinux.expect_setexeccon().returning(|_| 0);

        let agent = Arc::new(Agent::new(
            metadata,
            HashMap::new(),
            HashMap::new(),
            user_id_generator,
            temp_dir.path().to_path_buf(),
            Box::new(mock_selinux),
            test_service_registration_delay,
        ));
        (agent, temp_dir)
    }

    fn create_test_agent_with_custom_bundles_and_presets(
        bundles_metadata: HashMap<ServiceBundleId, AgentBundleMetadata>,
        presets: HashMap<String, SchedulingPreset>,
        user_id_generator: Box<dyn UserIdGenerator + Send + Sync>,
    ) -> (Arc<Agent>, TempDir) {
        let temp_dir = tempfile::tempdir().unwrap();
        let mut mock_selinux = MockSelinux::new();
        mock_selinux.expect_setexeccon().returning(|_| 0);

        let agent = Arc::new(Agent {
            available_service_bundles_metadata: bundles_metadata,
            service_bundles: DashMap::new(),
            service_bundle_process_identifiers: DashMap::new(),
            process_to_qin_map: DashMap::new(),
            selinux_context_map: HashMap::new(),
            scheduling_presets: presets,
            user_id_generator,
            data_dir_root_path: temp_dir.path().to_path_buf(),
            data_dir_mutex: Mutex::new(()),
            crash_callbacks: Arc::new(Mutex::new(HashMap::new())),
            selinux: Box::new(mock_selinux),
            #[cfg(test)]
            test_service_registration_delay: Duration::ZERO,
        });
        (agent, temp_dir)
    }

    #[test]
    fn set_selinux_domain_calls_setexeccon_with_correct_domain() {
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let aidl_fqin = create_test_fqin("TestBundle");
        let fqin = ServiceFqin::try_from(aidl_fqin).unwrap();

        let mut mock_selinux = MockSelinux::new();
        // VERIFY: The mock MUST be called with the priority domain when config is privileged.
        mock_selinux
            .expect_setexeccon()
            .with(mockall::predicate::eq(SERVICE_BUNDLE_SCHEDULING_ENABLED_DOMAIN))
            .times(1)
            .returning(|_| 0);

        let mut presets = HashMap::new();
        presets.insert(
            "PRIVILEGED".to_string(),
            SchedulingPreset {
                name: "PRIVILEGED".to_string(),
                is_privileged: Some(true),
                ..Default::default()
            },
        );

        let agent = Agent::new(
            vec![],
            HashMap::new(),
            presets,
            mock_user_id_generator,
            PathBuf::from("/tmp"),
            Box::new(mock_selinux),
            Duration::ZERO,
        );

        let config = DeadlineSchedulingConfiguration {
            scheduling_preset_name: Some("PRIVILEGED".to_string()),
            ..Default::default()
        };

        // This call should trigger the mock expectation.
        let result = agent.set_selinux_domain(&fqin, Some(&config));
        assert!(result.is_ok());
    }

    #[test]
    fn calculate_selinux_domain_returns_default_domain_when_no_config_is_provided() {
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let aidl_fqin = create_test_fqin("TestBundle");
        let fqin = ServiceFqin::try_from(aidl_fqin).unwrap();

        let agent = Agent::new(
            vec![],
            HashMap::new(),
            HashMap::new(),
            mock_user_id_generator,
            PathBuf::from("/tmp"),
            Box::new(MockSelinux::new()),
            Duration::ZERO,
        );

        assert_eq!(agent.calculate_selinux_domain(&fqin, None), SERVICE_BUNDLE_DEFAULT_DOMAIN);
    }

    #[test]
    fn calculate_selinux_domain_returns_priority_domain_for_privileged_preset() {
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let aidl_fqin = create_test_fqin("TestBundle");
        let fqin = ServiceFqin::try_from(aidl_fqin).unwrap();

        let mut presets = HashMap::new();
        presets.insert(
            "PRIVILEGED".to_string(),
            SchedulingPreset {
                name: "PRIVILEGED".to_string(),
                is_privileged: Some(true),
                ..Default::default()
            },
        );

        let agent = Agent::new(
            vec![],
            HashMap::new(),
            presets,
            mock_user_id_generator,
            PathBuf::from("/tmp"),
            Box::new(MockSelinux::new()),
            Duration::ZERO,
        );

        let config = DeadlineSchedulingConfiguration {
            scheduling_preset_name: Some("PRIVILEGED".to_string()),
            ..Default::default()
        };
        assert_eq!(
            agent.calculate_selinux_domain(&fqin, Some(&config)),
            SERVICE_BUNDLE_SCHEDULING_ENABLED_DOMAIN
        );
    }

    #[test]
    fn calculate_selinux_domain_returns_default_domain_for_non_privileged_preset() {
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let aidl_fqin = create_test_fqin("TestBundle");
        let fqin = ServiceFqin::try_from(aidl_fqin).unwrap();

        let mut presets = HashMap::new();
        presets.insert(
            "NOT_PRIVILEGED".to_string(),
            SchedulingPreset {
                name: "NOT_PRIVILEGED".to_string(),
                is_privileged: Some(false),
                ..Default::default()
            },
        );

        let agent = Agent::new(
            vec![],
            HashMap::new(),
            presets,
            mock_user_id_generator,
            PathBuf::from("/tmp"),
            Box::new(MockSelinux::new()),
            Duration::ZERO,
        );

        let config = DeadlineSchedulingConfiguration {
            scheduling_preset_name: Some("NOT_PRIVILEGED".to_string()),
            ..Default::default()
        };
        assert_eq!(
            agent.calculate_selinux_domain(&fqin, Some(&config)),
            SERVICE_BUNDLE_DEFAULT_DOMAIN
        );
    }

    #[test]
    fn calculate_selinux_domain_returns_default_domain_for_unknown_preset() {
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let aidl_fqin = create_test_fqin("TestBundle");
        let fqin = ServiceFqin::try_from(aidl_fqin).unwrap();

        let agent = Agent::new(
            vec![],
            HashMap::new(),
            HashMap::new(),
            mock_user_id_generator,
            PathBuf::from("/tmp"),
            Box::new(MockSelinux::new()),
            Duration::ZERO,
        );

        let config = DeadlineSchedulingConfiguration {
            scheduling_preset_name: Some("UNKNOWN".to_string()),
            ..Default::default()
        };
        assert_eq!(
            agent.calculate_selinux_domain(&fqin, Some(&config)),
            SERVICE_BUNDLE_DEFAULT_DOMAIN
        );
    }

    #[test]
    fn calculate_selinux_domain_returns_priority_domain_for_direct_thread_configs_without_preset() {
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let aidl_fqin = create_test_fqin("TestBundle");
        let fqin = ServiceFqin::try_from(aidl_fqin).unwrap();

        let agent = Agent::new(
            vec![],
            HashMap::new(),
            HashMap::new(),
            mock_user_id_generator,
            PathBuf::from("/tmp"),
            Box::new(MockSelinux::new()),
            Duration::ZERO,
        );

        let mut thread_configs = HashMap::new();
        thread_configs.insert("main".to_string(), Default::default());
        let config = DeadlineSchedulingConfiguration {
            thread_scheduling_configuration: thread_configs,
            ..Default::default()
        };
        assert_eq!(
            agent.calculate_selinux_domain(&fqin, Some(&config)),
            SERVICE_BUNDLE_SCHEDULING_ENABLED_DOMAIN
        );
    }

    #[test]
    fn calculate_selinux_domain_returns_override_domain_when_present_in_selinux_context_map() {
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let aidl_fqin = create_test_fqin("TestBundle");
        let fqin = ServiceFqin::try_from(aidl_fqin).unwrap();
        let fqbn = format!("{}.{}", fqin.package_name().name(), fqin.service_name().name());

        let mut overrides = HashMap::new();
        let custom_domain = CString::new("u:r:custom_domain:s0").unwrap();
        overrides.insert(fqbn, custom_domain.clone());

        let agent = Agent::new(
            vec![],
            overrides,
            HashMap::new(),
            mock_user_id_generator,
            PathBuf::from("/tmp"),
            Box::new(MockSelinux::new()),
            Duration::ZERO,
        );

        // Even with a privileged config, override should take precedence
        let mut thread_configs = HashMap::new();
        thread_configs.insert("main".to_string(), Default::default());
        let config = DeadlineSchedulingConfiguration {
            thread_scheduling_configuration: thread_configs,
            ..Default::default()
        };

        assert_eq!(agent.calculate_selinux_domain(&fqin, Some(&config)), custom_domain.as_ref());
    }

    #[test]
    fn test_dump_returns_correct_service_bundle_state() {
        // GIVEN
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));
        let fqin = create_test_fqin("Test");
        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);

        let mut mock_process = MockProcess::new();
        mock_process.expect_id().return_const(10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        mock_process.expect_try_wait().returning(|| Ok(None));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });
        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        mocked_service.expect_onStart().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        // WHEN
        child_launch_receiver.recv().unwrap();
        let result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        let _ = launch_join_handle.join().unwrap();

        assert!(result.is_ok());
        // THEN
        let state = agent.get_service_bundle_state(&fqin);
        assert!(state.is_ok());
        assert_eq!(state.unwrap(), ServiceBundleState::Created);
        let mut buffer = Vec::new();
        assert!(agent.dump(&mut buffer).is_ok());
        let result_string = String::from_utf8(buffer).unwrap();
        assert!(result_string.contains("CREATED"));

        // WHEN
        let result = agent.start_service(&fqin);
        assert!(result.is_ok());

        // THEN
        let state = agent.get_service_bundle_state(&fqin);
        assert!(state.is_ok());
        assert_eq!(state.unwrap(), ServiceBundleState::Started);
        let mut buffer = Vec::new();
        assert!(agent.dump(&mut buffer).is_ok());
        let result_string = String::from_utf8(buffer).unwrap();
        assert!(result_string.contains("STARTED"));
    }

    #[test]
    fn test_launch_service_returns_error_when_sbr_doesnt_return_bundle_metadata() {
        let fqin = create_test_fqin("Test");

        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(555));
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![], mock_user_id_generator);

        let mut mock_process = MockProcess::new();
        mock_process.expect_id().return_const(10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        let mut mock_process_launcher = MockProcessLauncher::new();
        mock_process_launcher
            .expect_spawn()
            .return_once(move |_, _, _, _, _| Ok(Box::new(mock_process)));
        let result = agent.launch_service(&fqin, Arc::new(mock_process_launcher));
        assert!(result.is_err());
        assert_eq!(result.unwrap_err().status_code(), SdvStatusCode::NotFound);
    }

    #[test]
    fn test_new_agent_created_with_empty_fields() {
        let mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![], mock_user_id_generator);
        assert!(agent.service_bundles.is_empty());
    }

    #[test]
    fn test_get_pid() {
        let mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![], mock_user_id_generator);
        let process_id = std::process::id();
        let result = agent.get_pid();
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), process_id.into());
    }

    #[test]
    fn test_register_service_fails_if_called_before_service_launched() {
        let mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![], mock_user_id_generator);
        let fqin = ServiceFqinAidl { serviceBundleName: "test".to_owned(), ..Default::default() };

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        mocked_service.expect_onStart().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        let result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));

        assert!(result.is_err());
    }

    // Equivalent of 'test_register_service_succeeds_if_called_after_service_launched', but using Agent
    // with injected registration delay to verify that the deadlock fix is working
    #[test]
    fn test_register_service_deadlock_scenario_b477798129() {
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let fqin = create_test_fqin("Test");
        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) = create_test_agent_with_temp_datadir_and_registration_delay(
            vec![sb_metadata.clone()],
            mock_user_id_generator,
            PROCESS_REGISTRATION_TIMEOUT.saturating_add(Duration::from_secs(1)),
        );

        let mut mock_process = MockProcess::new();
        mock_process.expect_id().return_const(10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        mock_process.expect_terminate().returning(|| Ok(()));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });

        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        mocked_service.expect_onStart().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        child_launch_receiver.recv().unwrap();
        let _ = agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        let _ = launch_join_handle.join().unwrap();
    }

    #[test]
    fn test_bundle_state_not_found_if_called_before_service_launched() {
        // GIVEN
        let mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![], mock_user_id_generator);
        let fqin = ServiceFqinAidl { serviceBundleName: "test".to_owned(), ..Default::default() };
        // WHEN
        let state = agent.get_service_bundle_state(&fqin);
        // THEN
        assert!(state.is_err());
        assert_eq!(state.unwrap_err().status_code(), SdvStatusCode::NotFound);
    }

    #[test]
    fn test_bundle_state_not_found_if_launch_service_fails() {
        // GIVEN
        let mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        let fqin = ServiceFqinAidl { serviceBundleName: "test".to_owned(), ..Default::default() };

        let (agent, _temp_dir) = create_test_agent_with_temp_datadir(
            vec![create_test_service_bundle_metadata(&fqin)],
            mock_user_id_generator,
        );

        let mut mock_process_launcher = MockProcessLauncher::new();
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            Err(SdvStatus::with_message(SdvStatusCode::Internal, "Failed"))
        });
        // WHEN
        let result = agent.launch_service(&fqin, Arc::new(mock_process_launcher));
        assert!(result.is_err());

        // THEN
        let state = agent.get_service_bundle_state(&fqin);
        assert!(state.is_err());
        assert_eq!(state.unwrap_err().status_code(), SdvStatusCode::NotFound);
    }

    #[test]
    fn test_register_service_succeeds_if_called_after_service_launched() {
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let fqin = create_test_fqin("Test");
        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);

        let mut mock_process = MockProcess::new();
        mock_process.expect_id().return_const(10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });
        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        mocked_service.expect_onStart().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        child_launch_receiver.recv().unwrap();
        let result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        let _ = launch_join_handle.join().unwrap();

        assert!(result.is_ok());
    }

    #[test]
    fn test_register_service_fails_if_crash_callback_registration_failed() {
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let fqin = create_test_fqin("Test");
        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);

        let mut mock_process = MockProcess::new();
        mock_process.expect_id().return_const(10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });
        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler
            .expect_register_crash_callback()
            .returning(|_| Err(SdvStatus::with_message(SdvStatusCode::Internal, "Failed")));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        mocked_service.expect_onStart().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        child_launch_receiver.recv().unwrap();
        let result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        assert!(result.is_err());
    }

    #[test]
    fn test_launch_service_can_be_called_twice_if_reached_timeout_on_first_run() {
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let fqin = create_test_fqin("Test");
        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);

        let mut mock_process = MockProcess::new();
        mock_process.expect_terminate().returning(|| Ok(()));
        mock_process.expect_id().returning(|| 123);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        let mut mock_process_launcher = MockProcessLauncher::new();
        mock_process_launcher
            .expect_spawn()
            .return_once(move |_, _, _, _, _| Ok(Box::new(mock_process)));
        let result = agent.launch_service(&fqin, Arc::new(mock_process_launcher));
        assert!(result.is_err());

        let error = result.unwrap_err();
        assert_eq!(error.status_code(), SdvStatusCode::Internal);
        assert!(error.to_string().contains("Service bundle runner didn't register"));

        // start service bundle again to check that it doesn't fail with AlreadyExists error

        let mut mock_process = MockProcess::new();
        mock_process.expect_terminate().returning(|| Ok(()));
        mock_process.expect_id().returning(|| 123);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        let mut mock_process_launcher = MockProcessLauncher::new();
        mock_process_launcher
            .expect_spawn()
            .return_once(move |_, _, _, _, _| Ok(Box::new(mock_process)));

        let result = agent.launch_service(&fqin, Arc::new(mock_process_launcher));
        assert!(result.is_err());

        let error = result.unwrap_err();
        assert_eq!(error.status_code(), SdvStatusCode::Internal);
        assert!(error.to_string().contains("Service bundle runner didn't register"));
    }

    #[test]
    fn test_bundle_state_started_if_register_service_succeeds() {
        // GIVEN
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let fqin = create_test_fqin("Test");
        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);

        let mut mock_process = MockProcess::new();
        mock_process.expect_id().return_const(10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        mock_process.expect_try_wait().returning(|| Ok(None));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });
        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        // WHEN
        child_launch_receiver.recv().unwrap();
        let result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        let _ = launch_join_handle.join().unwrap();

        assert!(result.is_ok());
        // THEN
        let state = agent.get_service_bundle_state(&fqin);
        assert!(state.is_ok());
        assert_eq!(state.unwrap(), ServiceBundleState::Created);
    }

    #[test]
    fn test_launch_service_creates_data_directory_when_no_data_dir_exists() {
        // GIVEN
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(555));

        let aidl_fqin = create_test_fqin("ServiceBundleDataDirTest");
        let sb_metadata = create_test_service_bundle_metadata(&aidl_fqin);
        let (agent, temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);

        let mut mock_process = MockProcess::new();
        mock_process.expect_id().return_const(10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });

        let fqin_clone = aidl_fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        child_launch_receiver.recv().unwrap();
        let _ =
            agent.register_service(&aidl_fqin, mocked_service_ref, Box::new(mocked_crash_handler));

        assert!(launch_join_handle.join().unwrap().is_ok());

        let fqin_internal = ServiceFqin::try_from(aidl_fqin.clone()).unwrap();
        let sb_data_dir_path = get_service_bundle_data_dir_path(temp_dir.path(), &fqin_internal);
        assert!(sb_data_dir_path.exists());

        let owner_user_id = fs::metadata(sb_data_dir_path).map(|d| d.st_uid()).unwrap();
        assert_eq!(owner_user_id, 555);
    }

    #[test]
    fn test_register_service_fails_if_service_on_create_fails() {
        let fqin = ServiceFqinAidl { serviceBundleName: "test".to_owned(), ..Default::default() };
        let mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        let mut mock_process_launcher = MockProcessLauncher::new();
        mock_process_launcher.expect_spawn().returning(|_, _, _, _, _| {
            let mut mock_process = MockProcess::new();
            mock_process.expect_id().returning(|| 10u32);
            mock_process.expect_signal_continue().returning(|| Ok(()));
            Ok(Box::new(mock_process))
        });

        let (agent, _temp_dir) = create_test_agent_with_temp_datadir(
            vec![create_test_service_bundle_metadata(&fqin)],
            mock_user_id_generator,
        );
        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service
            .expect_onCreate()
            .returning(|| Err(binder::Status::new_service_specific_error(0, None)));
        mocked_service.expect_onStart().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        let result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        let _ = launch_join_handle.join().unwrap();

        assert!(result.is_err());
    }

    #[test]
    fn test_bundle_state_not_found_if_on_create_fails_on_register_service() {
        // GIVEN
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));
        let fqin = create_test_fqin("Test");

        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);

        let mut mock_process = MockProcess::new();
        mock_process.expect_id().return_const(10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        mock_process.expect_try_wait().returning(|| Ok(None));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });
        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service
            .expect_onCreate()
            .returning(|| Err(binder::Status::new_service_specific_error(0, None)));
        mocked_service.expect_onStart().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());

        // WHEN
        child_launch_receiver.recv().unwrap();
        let _ = agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        let result = launch_join_handle.join().unwrap();

        assert!(result.is_err());

        // THEN
        let state = agent.get_service_bundle_state(&fqin);
        assert!(state.is_err());
        assert_eq!(state.unwrap_err().status_code(), SdvStatusCode::NotFound);
    }

    #[test]
    fn test_unregister_service_succeeds_when_service_not_registered() {
        let mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        let fqin = ServiceFqinAidl { serviceBundleName: "test".to_owned(), ..Default::default() };
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![], mock_user_id_generator);
        let result = agent.unregister_service(&fqin);

        assert!(result.is_ok());
    }

    #[test]
    fn test_stop_service_fails_if_service_was_not_started_before() {
        let mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        let fqin = create_test_fqin("Test");
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![], mock_user_id_generator);
        let result = agent.stop_service(&fqin);

        assert!(result.is_err());
    }

    #[test]
    fn test_stop_service_succeeds_if_called_after_service_started() {
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let fqin = create_test_fqin("Test");
        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);
        let mut mock_process = MockProcess::new();
        mock_process.expect_id().return_const(10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });
        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        mocked_service.expect_onStart().returning(|| Ok(()));
        mocked_service.expect_onStop().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        child_launch_receiver.recv().unwrap();
        let _result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        let _ = launch_join_handle.join().unwrap();
        let result = agent.stop_service(&fqin);

        assert!(result.is_ok());
    }

    #[test]
    fn test_bundle_state_created_if_on_stop_succeeded() {
        // GIVEN
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let fqin = create_test_fqin("Test");
        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);
        let mut mock_process = MockProcess::new();
        mock_process.expect_id().return_const(10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        mock_process.expect_try_wait().returning(|| Ok(None));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });
        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        mocked_service.expect_onStart().returning(|| Ok(()));
        mocked_service.expect_onStop().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        child_launch_receiver.recv().unwrap();
        let _result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        let _ = launch_join_handle.join().unwrap();
        // WHEN
        let result = agent.stop_service(&fqin);
        assert!(result.is_ok());
        // THEN
        let state = agent.get_service_bundle_state(&fqin);
        assert!(state.is_ok());
        assert_eq!(state.unwrap(), ServiceBundleState::Created);
    }

    #[test]
    fn test_shutdown_service_succeeds_if_called_after_service_started() {
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let fqin = create_test_fqin("Test");
        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);

        let mut mock_process = MockProcess::new();
        mock_process.expect_id().return_const(10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        mock_process.expect_terminate().returning(|| Ok(()));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });
        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        mocked_crash_handler.expect_unregister_crash_callback().returning(|| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        mocked_service.expect_onStart().returning(|| Ok(()));
        mocked_service.expect_onStop().returning(|| Ok(()));
        mocked_service.expect_onDestroy().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        child_launch_receiver.recv().unwrap();
        let _result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        let _ = launch_join_handle.join().unwrap();
        let result = agent.shutdown_service(&fqin);

        assert!(result.is_ok());
    }

    #[test]
    fn test_bundle_state_not_found_if_shutdown_succeeded() {
        // GIVEN
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let fqin = create_test_fqin("Test");
        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);

        let mut mock_process = MockProcess::new();
        mock_process.expect_id().return_const(10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        mock_process.expect_terminate().returning(|| Ok(()));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });
        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        mocked_crash_handler.expect_unregister_crash_callback().returning(|| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        mocked_service.expect_onStart().returning(|| Ok(()));
        mocked_service.expect_onStop().returning(|| Ok(()));
        mocked_service.expect_onDestroy().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        child_launch_receiver.recv().unwrap();
        let _result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        let _ = launch_join_handle.join().unwrap();
        // WHEN
        let result = agent.shutdown_service(&fqin);
        assert!(result.is_ok());
        // THEN
        let state = agent.get_service_bundle_state(&fqin);
        assert!(state.is_err());
        assert_eq!(state.unwrap_err().status_code(), SdvStatusCode::NotFound);
    }

    #[test]
    fn test_start_service_fails_if_on_start_fails() {
        let fqin = create_test_fqin("Test");
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);

        let mut mock_process = MockProcess::new();
        mock_process.expect_id().return_const(10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);

        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });
        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        mocked_service
            .expect_onStart()
            .returning(|| Err(binder::Status::new_service_specific_error(0, None)));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        child_launch_receiver.recv().unwrap();
        let _result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        let _ = launch_join_handle.join().unwrap();

        let result = agent.start_service(&fqin);

        assert!(result.is_err());
    }

    #[test]
    fn test_bundle_state_started_if_on_start_succeeds() {
        // GIVEN
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let fqin = create_test_fqin("Test");
        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);

        let mut mock_process = MockProcess::new();
        mock_process.expect_id().return_const(10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        mock_process.expect_try_wait().returning(|| Ok(None));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });
        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        mocked_service.expect_onStart().returning(|| Ok(()));
        mocked_service.expect_onStop().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        child_launch_receiver.recv().unwrap();
        let _result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        let _ = launch_join_handle.join().unwrap();

        let _result = agent.stop_service(&fqin);
        // WHEN
        let result = agent.start_service(&fqin);
        assert!(result.is_ok());
        // THEN
        let state = agent.get_service_bundle_state(&fqin);
        assert!(state.is_ok());
        assert_eq!(state.unwrap(), ServiceBundleState::Started);
    }

    #[test]
    fn test_bundle_state_created_if_on_start_fails() {
        // GIVEN
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let fqin = create_test_fqin("Test");
        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);

        let mut mock_process = MockProcess::new();
        mock_process.expect_id().return_const(10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        mock_process.expect_try_wait().returning(|| Ok(None));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });
        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        mocked_service
            .expect_onStart()
            .returning(|| Err(binder::Status::new_service_specific_error(0, None)));
        mocked_service.expect_onStop().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        child_launch_receiver.recv().unwrap();
        let _result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        let _ = launch_join_handle.join().unwrap();

        // WHEN
        let result = agent.start_service(&fqin);
        assert!(result.is_err());
        // THEN
        let state = agent.get_service_bundle_state(&fqin);
        assert!(state.is_ok());
        assert_eq!(state.unwrap(), ServiceBundleState::Created);
    }

    #[test]
    fn test_start_service_fails_if_service_was_not_launched_before() {
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let fqin = create_test_fqin("Test");
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![], mock_user_id_generator);
        let result = agent.start_service(&fqin);

        assert!(result.is_err());
    }

    #[test]
    fn test_stop_service_fails_if_on_stop_fails() {
        let fqin = create_test_fqin("Test");
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);

        let mut mock_process = MockProcess::new();
        mock_process.expect_id().return_const(10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        mock_process.expect_try_wait().returning(|| Ok(None));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });
        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        mocked_service.expect_onStart().returning(|| Ok(()));
        mocked_service
            .expect_onStop()
            .returning(|| Err(binder::Status::new_service_specific_error(0, None)));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        child_launch_receiver.recv().unwrap();
        let _result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        let _ = launch_join_handle.join().unwrap();

        let result = agent.stop_service(&fqin);

        assert!(result.is_err());
    }

    #[test]
    fn test_bundle_state_started_if_on_stop_fails() {
        // GIVEN
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let fqin = create_test_fqin("Test");
        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);

        let mut mock_process = MockProcess::new();
        mock_process.expect_id().return_const(10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        mock_process.expect_try_wait().returning(|| Ok(None));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });
        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        mocked_service.expect_onStart().returning(|| Ok(()));
        mocked_service
            .expect_onStop()
            .returning(|| Err(binder::Status::new_service_specific_error(0, None)));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        child_launch_receiver.recv().unwrap();
        let _result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        let _ = launch_join_handle.join().unwrap();
        // WHEN
        let result = agent.stop_service(&fqin);
        assert!(result.is_err());
        // THEN
        let state = agent.get_service_bundle_state(&fqin);
        assert!(state.is_ok());
        assert_eq!(state.unwrap(), ServiceBundleState::Started);
    }

    #[test]
    fn test_shutdown_service_fails_if_on_destroy_fails() {
        let fqin = create_test_fqin("Test");
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);

        let mut mock_process = MockProcess::new();
        mock_process.expect_id().return_const(10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        mock_process.expect_terminate().returning(|| Ok(()));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });
        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        mocked_service.expect_onStart().returning(|| Ok(()));
        mocked_service
            .expect_onDestroy()
            .returning(|| Err(binder::Status::new_service_specific_error(0, None)));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        child_launch_receiver.recv().unwrap();
        let _result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        let _ = launch_join_handle.join().unwrap();
        let result = agent.shutdown_service(&fqin);

        assert!(result.is_err());
    }

    #[test]
    fn test_shutdown_service_fails_if_process_kill_fails() {
        let fqin = create_test_fqin("Test");
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);

        let mut mock_process = MockProcess::new();
        mock_process.expect_id().return_const(10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        mock_process
            .expect_terminate()
            .returning(|| Err(SdvStatus::with_message(SdvStatusCode::Internal, "Failed")));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });
        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        mocked_crash_handler.expect_unregister_crash_callback().returning(|| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        mocked_service.expect_onStart().returning(|| Ok(()));
        mocked_service.expect_onStop().returning(|| Ok(()));
        mocked_service.expect_onDestroy().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        child_launch_receiver.recv().unwrap();
        let _result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        let _ = launch_join_handle.join().unwrap();
        let result = agent.shutdown_service(&fqin);

        assert!(result.is_err());
    }

    #[test]
    fn test_bundle_state_created_if_on_destroy_fails_on_stop_succeeds_on_shutdown() {
        // GIVEN
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let fqin = create_test_fqin("Test");
        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);

        let mut mock_process = MockProcess::new();
        mock_process.expect_id().return_const(10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        mock_process.expect_terminate().returning(|| Ok(()));
        mock_process.expect_try_wait().returning(|| Ok(None));
        mock_process.expect_kill().times(1).returning(|| Ok(()));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });
        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        mocked_service.expect_onStart().returning(|| Ok(()));
        mocked_service.expect_onStop().returning(|| Ok(()));
        mocked_service
            .expect_onDestroy()
            .returning(|| Err(binder::Status::new_service_specific_error(0, None)));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        child_launch_receiver.recv().unwrap();
        let _result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        let _ = launch_join_handle.join().unwrap();
        // WHEN
        // Shutdown will remove the binder from the service_bundle, so next we call
        // is_service_running the binder check will fail.
        let result = agent.shutdown_service(&fqin);
        assert!(result.is_err());
        // THEN
        // A failed onDestroy leaves the agent in an inconsistent state.
        // get_service_bundle_state detects this, cleans up, and returns a NotFound error.
        let state = agent.get_service_bundle_state(&fqin);
        assert!(state.is_err());
        assert_eq!(state.unwrap_err().status_code(), SdvStatusCode::NotFound);
        assert!(!agent.service_bundles.contains_key(&fqin));
        assert!(!agent.service_bundle_process_identifiers.contains_key(&to_local(&fqin)));
    }

    #[test]
    fn test_kill_service_fails_if_service_was_not_started_before() {
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let fqin = create_test_fqin("Test");
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![], mock_user_id_generator);
        let result = agent.kill_service(&fqin);

        assert!(result.is_err());
    }

    #[test]
    fn test_bundle_state_started_if_process_kill_fails_after_start() {
        // GIVEN
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let fqin = create_test_fqin("Test");
        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);

        let mut mock_process = MockProcess::new();
        mock_process.expect_id().return_const(10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        mock_process
            .expect_kill()
            .returning(|| Err(SdvStatus::with_message(SdvStatusCode::Internal, "Failed")));
        mock_process.expect_try_wait().returning(|| Ok(None));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });
        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        child_launch_receiver.recv().unwrap();
        let _result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        let _ = launch_join_handle.join().unwrap();
        // WHEN
        // Returns true always, even when it fails.
        let _result = agent.kill_service(&fqin);
        // THEN
        let state = agent.get_service_bundle_state(&fqin);
        assert!(state.is_ok());
        assert_eq!(state.unwrap(), ServiceBundleState::Created);
    }

    #[test]
    fn test_bundle_state_started_if_process_kill_fails_after_created() {
        // GIVEN
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let fqin = create_test_fqin("Test");
        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);
        let mut mock_process = MockProcess::new();
        mock_process.expect_id().return_const(10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        mock_process
            .expect_kill()
            .returning(|| Err(SdvStatus::with_message(SdvStatusCode::Internal, "Failed")));
        mock_process.expect_try_wait().returning(|| Ok(None));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });
        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        mocked_service.expect_onStart().returning(|| Ok(()));
        mocked_service.expect_onStop().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        child_launch_receiver.recv().unwrap();
        let result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        assert!(result.is_ok());
        let _ = launch_join_handle.join().unwrap();

        let state = agent.get_service_bundle_state(&fqin);
        assert!(state.is_ok());
        assert_eq!(state.unwrap(), ServiceBundleState::Created);

        let _result = agent.stop_service(&fqin);

        let state = agent.get_service_bundle_state(&fqin);
        assert!(state.is_ok());
        assert_eq!(state.unwrap(), ServiceBundleState::Created);
        // WHEN
        // Returns true always, even when it fails.
        let _result = agent.kill_service(&fqin);
        // THEN
        let state = agent.get_service_bundle_state(&fqin);
        assert!(state.is_ok());
        assert_eq!(state.unwrap(), ServiceBundleState::Created);
    }

    #[test]
    fn test_kill_service_succeeds_when_service_launched() {
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let fqin = create_test_fqin("Test");
        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);
        let mut mock_process = MockProcess::new();
        mock_process.expect_kill().returning(|| Ok(()));
        mock_process.expect_id().returning(|| 10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });
        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        child_launch_receiver.recv().unwrap();
        let _result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        let _ = launch_join_handle.join().unwrap();

        let result = agent.kill_service(&fqin);
        assert!(result.is_ok());
    }

    #[test]
    fn test_subscribe_to_crash_notification_succeeds_when_called_twice_for_the_same_client_uid() {
        let mock_user_id_generator = Box::new(MockUserIdGenerator::new());

        let (agent, _) = create_test_agent_with_temp_datadir(Vec::new(), mock_user_id_generator);
        let mocked_crash_handler_callback = MockIServiceBundleCrashNotificationCallback::new();
        let mocked_crash_handler_callback_ref: Strong<dyn IServiceBundleCrashNotificationCallback> =
            BnServiceBundleCrashNotificationCallback::new_binder(
                mocked_crash_handler_callback,
                BinderFeatures::default(),
            );
        let caller_uid = 100;
        let result = agent
            .subscribe_to_crash_notification(caller_uid, mocked_crash_handler_callback_ref.clone());
        assert!(result.is_ok());

        let result =
            agent.subscribe_to_crash_notification(caller_uid, mocked_crash_handler_callback_ref);
        assert!(result.is_ok());
    }

    #[test]
    fn test_unsubscribe_to_crash_notification_succeeds_when_called_without_prior_subscription() {
        let mock_user_id_generator = Box::new(MockUserIdGenerator::new());

        let (agent, _) = create_test_agent_with_temp_datadir(Vec::new(), mock_user_id_generator);

        let caller_uid = 100;
        let result = agent.unsubscribe_to_crash_notification(caller_uid);
        assert!(result.is_ok());
    }

    #[test]
    fn test_crash_notification_is_sent_when_subscribed_to_receive_them() {
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let fqin = create_test_fqin("Test");
        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);
        let mut mock_process = MockProcess::new();
        mock_process.expect_kill().returning(|| Ok(()));
        mock_process.expect_id().returning(|| 10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });
        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler_callback = MockIServiceBundleCrashNotificationCallback::new();
        mocked_crash_handler_callback.expect_onServiceBundleCrash().times(1).returning(|_| Ok(()));
        let mocked_crash_handler_callback_ref: Strong<dyn IServiceBundleCrashNotificationCallback> =
            BnServiceBundleCrashNotificationCallback::new_binder(
                mocked_crash_handler_callback,
                BinderFeatures::default(),
            );
        let caller_uid = 100;
        let result =
            agent.subscribe_to_crash_notification(caller_uid, mocked_crash_handler_callback_ref);
        assert!(result.is_ok());

        let mut mock_crash_handler = MockIServiceBundleCrashHandler::new();
        mock_crash_handler.expect_register_crash_callback().returning(|c| {
            // we simulate calling a register crash callback here
            // as if it was called by binder on the crash of service bundle
            c();
            Ok(())
        });
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        child_launch_receiver.recv().unwrap();
        let _result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mock_crash_handler));
        let _ = launch_join_handle.join().unwrap();
    }

    #[test]
    fn test_crash_notification_is_not_sent_when_subscribed_and_unsubscribed_to_receive_them() {
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let fqin = create_test_fqin("Test");
        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);
        let mut mock_process = MockProcess::new();
        mock_process.expect_kill().returning(|| Ok(()));
        mock_process.expect_id().returning(|| 10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });
        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler_callback = MockIServiceBundleCrashNotificationCallback::new();
        mocked_crash_handler_callback.expect_onServiceBundleCrash().never().returning(|_| Ok(()));
        let mocked_crash_handler_callback_ref: Strong<dyn IServiceBundleCrashNotificationCallback> =
            BnServiceBundleCrashNotificationCallback::new_binder(
                mocked_crash_handler_callback,
                BinderFeatures::default(),
            );

        let caller_uid = 100;
        let result = agent
            .subscribe_to_crash_notification(caller_uid, mocked_crash_handler_callback_ref.clone());
        assert!(result.is_ok());

        let result = agent.unsubscribe_to_crash_notification(caller_uid);
        assert!(result.is_ok());

        let mut mock_crash_handler = MockIServiceBundleCrashHandler::new();
        mock_crash_handler.expect_register_crash_callback().returning(|c| {
            // we simulate calling a register crash callback here
            // as if it was called by binder on the crash of service bundle
            c();
            Ok(())
        });
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        child_launch_receiver.recv().unwrap();
        let _result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mock_crash_handler));
        let _ = launch_join_handle.join().unwrap();
    }

    #[test]
    fn test_verify_fqin_for_process_succeeds() -> anyhow::Result<()> {
        // GIVEN
        let mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![], mock_user_id_generator);
        let local_fqin = create_test_local_fqin("Test");
        let process_identifier = ProcessIdentifier { pid: 123, uid: 456 };
        agent
            .service_bundle_process_identifiers
            .insert(local_fqin.clone(), process_identifier.clone());

        // THEN
        agent.verify_fqin_for_process(&process_identifier, &local_fqin)?;

        Ok(())
    }

    #[test]
    fn test_verify_fqin_for_process_fails_on_pid_mismatch() {
        // GIVEN
        let mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![], mock_user_id_generator);
        let local_fqin = create_test_local_fqin("Test");
        let stored_process_identifier = ProcessIdentifier { pid: 123, uid: 456 };
        let expected_process_identifier = ProcessIdentifier { pid: 789, uid: 456 };
        agent
            .service_bundle_process_identifiers
            .insert(local_fqin.clone(), stored_process_identifier);

        // WHEN
        let result = agent.verify_fqin_for_process(&expected_process_identifier, &local_fqin);

        // THEN
        assert!(result.is_err());
        let error = result.unwrap_err();
        assert_eq!(error.status_code(), SdvStatusCode::Unknown);
        assert!(error.to_string().contains("ProcessIdentifier mismatch"));
    }

    #[test]
    fn test_verify_fqin_for_process_fails_on_uid_mismatch() {
        // GIVEN
        let mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![], mock_user_id_generator);
        let local_fqin = create_test_local_fqin("Test");
        let stored_process_identifier = ProcessIdentifier { pid: 123, uid: 456 };
        let expected_process_identifier = ProcessIdentifier { pid: 123, uid: 789 };
        agent
            .service_bundle_process_identifiers
            .insert(local_fqin.clone(), stored_process_identifier);

        // WHEN
        let result = agent.verify_fqin_for_process(&expected_process_identifier, &local_fqin);

        // THEN
        assert!(result.is_err());
        let error = result.unwrap_err();
        assert_eq!(error.status_code(), SdvStatusCode::Unknown);
        assert!(error.to_string().contains("ProcessIdentifier mismatch"));
    }

    #[test]
    fn test_verify_fqin_for_process_fails_when_fqin_not_found() {
        // GIVEN
        let mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![], mock_user_id_generator);
        let local_fqin = create_test_local_fqin("Test");
        let process_identifier = ProcessIdentifier { pid: 123, uid: 456 };

        // WHEN
        let result = agent.verify_fqin_for_process(&process_identifier, &local_fqin);

        // THEN
        assert!(result.is_err());
        let error = result.unwrap_err();
        assert_eq!(error.status_code(), SdvStatusCode::NotFound);
    }

    #[test]
    fn test_verify_fqin_succeeds_after_bundle_launched() -> anyhow::Result<()> {
        let uid = 123;
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator
            .expect_get_or_generate_user_id_for_fqin()
            .returning(move |_| Ok(uid));

        let fqin = create_test_fqin("Test");
        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);
        let mut mock_process = MockProcess::new();
        mock_process.expect_try_wait().returning(|| Ok(None));
        let pid: u32 = 456;
        mock_process.expect_id().returning(move || pid);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });
        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        child_launch_receiver.recv().unwrap();
        let _result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        let _ = launch_join_handle.join().unwrap();

        let process_identifier = ProcessIdentifier { pid: pid.into(), uid: uid.into() };
        agent.verify_fqin_for_process(&process_identifier, &to_local(&fqin))?;

        Ok(())
    }

    #[test]
    fn test_bundle_state_not_found_when_kill_succeeded() {
        // GIVEN
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let fqin = create_test_fqin("Test");
        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);
        let mut mock_process = MockProcess::new();
        mock_process.expect_kill().returning(|| Ok(()));
        mock_process.expect_try_wait().returning(|| Ok(None));
        mock_process.expect_id().returning(|| 10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });
        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        child_launch_receiver.recv().unwrap();
        let _result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        let _ = launch_join_handle.join().unwrap();

        // WHEN
        let result = agent.kill_service(&fqin);
        assert!(result.is_ok());
        // THEN
        let state = agent.get_service_bundle_state(&fqin);
        assert!(state.is_err());
        assert_eq!(state.unwrap_err().status_code(), SdvStatusCode::NotFound);
    }

    #[test]
    fn test_bundle_state_not_found_if_bundle_not_found() {
        // GIVEN
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        // WHEN
        let fqin = create_test_fqin("Test");
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![], mock_user_id_generator);
        // THEN
        let result = agent.get_service_bundle_state(&fqin);
        assert!(result.is_err());
    }

    #[test]
    fn test_bundle_state_not_found_if_bundle_in_inconsistent_state() {
        // GIVEN
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        // WHEN
        let fqin = create_test_fqin("Test");
        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);

        let mut mock_process = MockProcess::new();
        mock_process.expect_id().returning(|| 10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        mock_process
            .expect_try_wait()
            .returning(|| Err(SdvStatus::with_message(SdvStatusCode::Internal, "Failed")));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });
        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        child_launch_receiver.recv().unwrap();
        let _result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        let _ = launch_join_handle.join().unwrap();

        // THEN
        let state = agent.get_service_bundle_state(&fqin);
        assert!(state.is_err());
        assert_eq!(state.unwrap_err().status_code(), SdvStatusCode::NotFound);
    }

    #[test]
    fn test_is_service_running_returns_false_when_service_not_started_before() {
        let mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        let fqin = ServiceFqinAidl { serviceBundleName: "test".to_owned(), ..Default::default() };
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![], mock_user_id_generator);
        let result = agent.is_service_running(&fqin);

        assert!(result.is_ok());
        assert!(!result.unwrap())
    }

    #[test]
    fn test_is_service_running_returns_false_when_error_occured_during_checking() {
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let fqin = create_test_fqin("Test");
        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);
        let mut mock_process = MockProcess::new();
        mock_process.expect_id().returning(|| 10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        mock_process
            .expect_try_wait()
            .returning(|| Err(SdvStatus::with_message(SdvStatusCode::Internal, "Failed")));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });
        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        child_launch_receiver.recv().unwrap();
        let _result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        let _ = launch_join_handle.join().unwrap();

        let result = agent.is_service_running(&fqin);
        assert!(result.is_ok());
        assert!(!result.unwrap())
    }

    #[test]
    fn test_is_service_running_returns_true_when_service_is_running() {
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));

        let fqin = create_test_fqin("Test");
        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);
        let mut mock_process = MockProcess::new();
        mock_process.expect_try_wait().returning(|| Ok(None));
        mock_process.expect_id().returning(|| 10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<()>(0);
        mock_process_launcher.expect_spawn().return_once(move |_, _, _, _, _| {
            child_launch_sender.send(()).unwrap();
            Ok(Box::new(mock_process))
        });
        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());
        child_launch_receiver.recv().unwrap();
        let _result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        let _ = launch_join_handle.join().unwrap();

        let result = agent.is_service_running(&fqin);
        assert!(result.is_ok());
        assert!(result.unwrap())
    }

    #[test]
    fn test_lm_thread_pool_size_from_real_property_returns_expected_value() {
        const EXPECTED_VALUE: u32 = 32;
        assert!(get_max_thread_pool_size(AndroidPropertyReader) == EXPECTED_VALUE);
    }

    #[test]
    fn test_lm_thread_pool_size() {
        let mut mock_property_reader = MockSystemPropertyReader::new();
        mock_property_reader.expect_read().returning(|_| Ok(Some("30".to_owned())));

        assert!(get_max_thread_pool_size(mock_property_reader) == 2 * 30 + 8);
    }

    #[test]
    fn test_lm_thread_pool_size_when_property_is_none() {
        let mut mock_property_reader = MockSystemPropertyReader::new();
        mock_property_reader.expect_read().returning(|_| Ok(None));

        assert!(get_max_thread_pool_size(mock_property_reader) == 32);
    }

    #[test]
    fn test_lm_thread_pool_size_when_property_can_not_be_read() {
        let mut mock_property_reader = MockSystemPropertyReader::new();
        mock_property_reader.expect_read().returning(|_| Err(anyhow!("Can't read property")));

        assert!(get_max_thread_pool_size(mock_property_reader) == 32);
    }

    #[test]
    fn test_lm_thread_pool_size_when_property_malformed() {
        let mut mock_property_reader = MockSystemPropertyReader::new();
        mock_property_reader.expect_read().returning(|_| Ok(Some("not a u32 value".to_owned())));

        assert!(get_max_thread_pool_size(mock_property_reader) == 32);
    }

    #[test]
    fn test_resolve_scheduling_preset() {
        let mut presets = HashMap::new();
        presets.insert(
            "TEST_PRESET".to_string(),
            SchedulingPreset {
                name: "TEST_PRESET".to_string(),
                thread_scheduling_configuration: protobuf::MessageField::some(
                    ThreadSchedulingConfiguration { nice_value: Some(-5), ..Default::default() },
                ),
                ..Default::default()
            },
        );

        let agent = Agent {
            available_service_bundles_metadata: HashMap::new(),
            service_bundles: DashMap::new(),
            service_bundle_process_identifiers: DashMap::new(),
            process_to_qin_map: DashMap::new(),
            selinux_context_map: HashMap::new(),
            scheduling_presets: presets,
            user_id_generator: Box::new(MockUserIdGenerator::new()),
            data_dir_root_path: PathBuf::from("/tmp"),
            data_dir_mutex: Mutex::new(()),
            crash_callbacks: Arc::new(Mutex::new(HashMap::new())),
            selinux: Box::new(MockSelinux::new()),
            #[cfg(test)]
            test_service_registration_delay: Duration::ZERO,
        };

        assert_eq!(agent.resolve_scheduling_preset("TEST_PRESET"), Some(-5));
        assert_eq!(agent.resolve_scheduling_preset("UNKNOWN"), None);
    }

    #[test]
    fn test_get_identity_of_process_returns_err_when_unregistered() {
        sdv_middleware_flags::set_spiffe(true);

        let mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![], mock_user_id_generator);

        let process_id = ProcessIdentifier { pid: 123, uid: 456 };

        let result = agent.get_identity_of_process(&process_id);
        assert!(result.is_err());
    }

    #[test]
    fn test_get_identity_of_process_returns_qin_when_registered() {
        sdv_middleware_flags::set_spiffe(true);

        let mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![], mock_user_id_generator);

        let local_fqin = create_test_local_fqin("some_bundle");
        let process_id = ProcessIdentifier { pid: 123, uid: 456 };

        agent.register_process_id(local_fqin.clone(), process_id.clone());

        let result = agent.get_identity_of_process(&process_id);
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), local_fqin.clone());

        agent.unregister_process_id(&local_fqin);
        let result_after = agent.get_identity_of_process(&process_id);
        assert!(result_after.is_err());
    }

    #[test]
    fn test_launch_service_passes_reset_on_fork_false_when_bundle_has_no_preset() {
        // GIVEN: A service bundle without scheduling configuration.
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));
        let fqin = create_test_fqin("Test");
        let sb_metadata = create_test_service_bundle_metadata(&fqin);
        let (agent, _temp_dir) =
            create_test_agent_with_temp_datadir(vec![sb_metadata.clone()], mock_user_id_generator);

        let mut mock_process = MockProcess::new();
        mock_process.expect_id().return_const(10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        mock_process.expect_try_wait().returning(|| Ok(None));

        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<bool>(0);
        mock_process_launcher.expect_spawn().return_once(
            move |_path, _fqin, _uid, _log_tag, reset_on_fork| {
                child_launch_sender.send(reset_on_fork).unwrap();
                Ok(Box::new(mock_process))
            },
        );

        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        mocked_service.expect_onStart().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());

        // WHEN
        let passed_reset_on_fork = child_launch_receiver.recv().unwrap();
        let result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        let launch_result = launch_join_handle.join().unwrap();

        // THEN
        assert!(!passed_reset_on_fork, "Expected reset_on_fork to be false when no preset is set");
        assert!(result.is_ok());
        assert!(launch_result.is_ok());
    }

    #[test]
    fn test_launch_service_passes_reset_on_fork_false_for_non_elevated_preset() {
        // GIVEN: A service bundle configured with a non-elevated (normal) preset.
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));
        let fqin = create_test_fqin("TestNormal");

        let mut presets = HashMap::new();
        presets.insert(
            "NORMAL".to_string(),
            SchedulingPreset {
                name: "NORMAL".to_string(),
                thread_scheduling_configuration: protobuf::MessageField::some(
                    ThreadSchedulingConfiguration { nice_value: Some(0), ..Default::default() },
                ),
                rlimit_nice: Some(20),
                is_privileged: Some(false),
                ..Default::default()
            },
        );

        let mut bundles_metadata = HashMap::new();
        bundles_metadata.insert(
            ServiceBundleId {
                package_name: fqin.sdvPackageName.clone(),
                service_bundle_name: fqin.serviceBundleName.clone(),
            },
            AgentBundleMetadata {
                native_library_path: "/system/lib64/libtest.so".to_string(),
                scheduling_config: Some(DeadlineSchedulingConfiguration {
                    scheduling_preset_name: Some("NORMAL".to_string()),
                    ..Default::default()
                }),
                log_tag: None,
            },
        );

        let (agent, _temp_dir) = create_test_agent_with_custom_bundles_and_presets(
            bundles_metadata,
            presets,
            mock_user_id_generator,
        );

        let mut mock_process = MockProcess::new();
        mock_process.expect_id().return_const(10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        mock_process.expect_try_wait().returning(|| Ok(None));

        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<bool>(0);
        mock_process_launcher.expect_spawn().return_once(
            move |_path, _fqin, _uid, _log_tag, reset_on_fork| {
                child_launch_sender.send(reset_on_fork).unwrap();
                Ok(Box::new(mock_process))
            },
        );

        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        mocked_service.expect_onStart().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());

        // WHEN
        let passed_reset_on_fork = child_launch_receiver.recv().unwrap();
        let result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        let launch_result = launch_join_handle.join().unwrap();

        // THEN
        assert!(
            !passed_reset_on_fork,
            "Expected reset_on_fork to be false for non-elevated preset"
        );
        assert!(result.is_ok());
        assert!(launch_result.is_ok());
    }

    #[test]
    fn test_launch_service_passes_reset_on_fork_true_for_elevated_preset() {
        // GIVEN: An elevated service bundle configured in memory with an elevated preset.
        let mut mock_user_id_generator = Box::new(MockUserIdGenerator::new());
        mock_user_id_generator.expect_get_or_generate_user_id_for_fqin().returning(|_| Ok(0));
        let fqin = create_test_fqin("TestElevated");

        let mut presets = HashMap::new();
        presets.insert(
            "ELEVATED".to_string(),
            SchedulingPreset {
                name: "ELEVATED".to_string(),
                thread_scheduling_configuration: protobuf::MessageField::some(
                    ThreadSchedulingConfiguration { nice_value: Some(-10), ..Default::default() },
                ),
                rlimit_nice: Some(30),
                ..Default::default()
            },
        );

        let mut bundles_metadata = HashMap::new();
        bundles_metadata.insert(
            ServiceBundleId {
                package_name: fqin.sdvPackageName.clone(),
                service_bundle_name: fqin.serviceBundleName.clone(),
            },
            AgentBundleMetadata {
                native_library_path: "/system/lib64/libtest.so".to_string(),
                scheduling_config: Some(DeadlineSchedulingConfiguration {
                    scheduling_preset_name: Some("ELEVATED".to_string()),
                    ..Default::default()
                }),
                log_tag: None,
            },
        );

        let (agent, _temp_dir) = create_test_agent_with_custom_bundles_and_presets(
            bundles_metadata,
            presets,
            mock_user_id_generator,
        );

        let mut mock_process = MockProcess::new();
        mock_process.expect_id().return_const(10u32);
        mock_process.expect_signal_continue().returning(|| Ok(()));
        mock_process.expect_try_wait().returning(|| Ok(None));

        let mut mock_process_launcher = MockProcessLauncher::new();
        let (child_launch_sender, child_launch_receiver) = sync_channel::<bool>(0);
        mock_process_launcher.expect_spawn().return_once(
            move |_path, _fqin, _uid, _log_tag, reset_on_fork| {
                child_launch_sender.send(reset_on_fork).unwrap();
                Ok(Box::new(mock_process))
            },
        );

        let fqin_clone = fqin.clone();
        let agent_clone = agent.clone();
        let launch_join_handle = thread::spawn(move || {
            agent_clone.launch_service(&fqin_clone, Arc::new(mock_process_launcher))
        });

        let mut mocked_crash_handler = MockIServiceBundleCrashHandler::new();
        mocked_crash_handler.expect_register_crash_callback().returning(|_| Ok(()));
        let mut mocked_service = MockIService::new();
        mocked_service.expect_onCreate().returning(|| Ok(()));
        mocked_service.expect_onStart().returning(|| Ok(()));
        let mocked_service_ref: Strong<dyn IService> =
            BnService::new_binder(mocked_service, BinderFeatures::default());

        // WHEN: The process is spawned by launch_service and registration completes.
        let passed_reset_on_fork = child_launch_receiver.recv().unwrap();
        let result =
            agent.register_service(&fqin, mocked_service_ref, Box::new(mocked_crash_handler));
        let launch_result = launch_join_handle.join().unwrap();

        // THEN: Assert that reset_on_fork was true for this elevated bundle.
        assert!(passed_reset_on_fork, "Expected reset_on_fork to be true for elevated preset");
        assert!(result.is_ok());
        assert!(launch_result.is_ok());
    }
}
