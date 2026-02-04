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
// the AIDL generator doesn't create the interface with snake case
#![allow(non_snake_case)]

//! Lifecycle management
use crate::lifecycle_manager::agent::Agent;
use crate::lifecycle_manager::binder::agent_adapter::AgentAdapter;
use binder::{BinderFeatures, Interface, Result as BinderResult};
use google_sdv_identity::aidl::google::sdv::identity::ProcessIdentifier::ProcessIdentifier;
use google_sdv_identity::aidl::google::sdv::identity::ServiceFqin::ServiceFqin;
use google_sdv_lifecycle_manager::aidl::google::sdv::lifecycle::ILifecycleManager::{
    BnLifecycleManager, BpLifecycleManager, ILifecycleManager,
};
use google_sdv_service_bundles_identity::aidl::google::sdv::service_bundles::identity::IIdentityVerifier::{
    BnIdentityVerifier, BpIdentityVerifier, IIdentityVerifier,
};
use google_sdv_service_bundles_identity::aidl::google::sdv::service_bundles::identity::LocalServiceFqin::LocalServiceFqin;
use google_sdv_lifecycle_manager::aidl::google::sdv::lifecycle::IServiceBundleState::IServiceBundleState;
use log::{debug, error};
use sdv_status_rs::{SdvResult, SdvStatus, SdvStatusCode};
use std::sync::Arc;
use tracing::instrument;

use crate::lifecycle_manager::error::to_binder_error;

#[derive(Clone)]
pub struct ServiceProcess {
    agent_adapter: Arc<AgentAdapter>,
}

impl ServiceProcess {
    pub fn new(agent: Arc<Agent>) -> ServiceProcess {
        ServiceProcess { agent_adapter: Arc::new(AgentAdapter::new(agent)) }
    }

    pub fn add(lifecycle_manager_agent: Arc<Agent>) -> SdvResult<()> {
        crate::log_method_name!();
        let lifecycle_manager_descriptor =
            <BpLifecycleManager as ILifecycleManager>::get_descriptor().to_owned() + "/default";

        let lifecycle_manager_service_process = ServiceProcess::new(lifecycle_manager_agent);

        let lifecycle_manager_binder_service = BnLifecycleManager::new_binder(
            lifecycle_manager_service_process.clone(),
            BinderFeatures::default(),
        );

        debug!("Registering binder service {lifecycle_manager_descriptor}");

        binder::add_service(
            &lifecycle_manager_descriptor,
            lifecycle_manager_binder_service.as_binder(),
        )
        .expect("Failed to register lifecycle manager agent");

        let identity_verifier_descriptor =
            <BpIdentityVerifier as IIdentityVerifier>::get_descriptor().to_owned() + "/default";

        let identity_verifier_binder_service = BnIdentityVerifier::new_binder(
            lifecycle_manager_service_process,
            BinderFeatures::default(),
        );

        debug!("Registering binder service {identity_verifier_descriptor}");

        binder::add_service(
            &identity_verifier_descriptor,
            identity_verifier_binder_service.as_binder(),
        )
        .map_err(|e| {
            SdvStatus::with_cause_and_message(
                SdvStatusCode::Internal,
                e,
                "Failed to register identity verifier service",
            )
        })
    }
}

impl Interface for ServiceProcess {
    fn dump(
        &self,
        writer: &mut dyn std::io::Write,
        _args_cstr: &[&std::ffi::CStr],
    ) -> Result<(), binder::StatusCode> {
        self.agent_adapter.dump(writer).map_err(|_| binder::StatusCode::UNKNOWN_ERROR)
    }
}

impl ILifecycleManager for ServiceProcess {
    #[instrument(skip(self))]
    fn launchService(&self, fqin: &ServiceFqin) -> BinderResult<()> {
        crate::log_method_name!();
        self.agent_adapter
            .launch_service(fqin)
            .inspect_err(|e| error!("Failed to launch service bundle {fqin:?}. Error: {e}"))
            .map_err(to_binder_error)
    }

    #[instrument(skip(self))]
    fn startService(&self, fqin: &ServiceFqin) -> BinderResult<()> {
        crate::log_method_name!();
        self.agent_adapter
            .start_service(fqin)
            .inspect_err(|e| error!("Failed to start service bundle {fqin:?}. Error: {e}"))
            .map_err(to_binder_error)
    }

    #[instrument(skip(self))]
    fn shutdownService(&self, fqin: &ServiceFqin) -> BinderResult<()> {
        crate::log_method_name!();
        self.agent_adapter
            .shutdown_service(fqin)
            .inspect_err(|e| error!("Failed to shutdown service bundle {fqin:?}. Error: {e}"))
            .map_err(to_binder_error)
    }

    #[instrument(skip(self))]
    fn stopService(&self, fqin: &ServiceFqin) -> BinderResult<()> {
        crate::log_method_name!();
        self.agent_adapter
            .stop_service(fqin)
            .inspect_err(|e| error!("Failed to stop service bundle {fqin:?}. Error: {e}"))
            .map_err(to_binder_error)
    }

    #[instrument(skip(self))]
    fn killService(&self, fqin: &ServiceFqin) -> BinderResult<()> {
        crate::log_method_name!();
        self.agent_adapter
            .kill_service(fqin)
            .inspect_err(|e| error!("Failed to kill service bundle {fqin:?}. Error: {e}"))
            .map_err(to_binder_error)
    }

    #[instrument(skip(self))]
    fn isServiceRunning(&self, fqin: &ServiceFqin) -> BinderResult<bool> {
        crate::log_method_name!();
        self.agent_adapter
            .is_service_running(fqin)
            .inspect_err(|e| {
                error!("Failed to check if service bundle {fqin:?} is running. Error: {e}")
            })
            .map_err(to_binder_error)
    }

    fn getServiceBundleState(&self, fqin: &ServiceFqin) -> BinderResult<IServiceBundleState> {
        crate::log_method_name!();
        let result = self.agent_adapter.get_service_bundle_state(fqin);
        match result {
            Ok(res) => res.to_binder_result(),
            Err(err) => {
                error!("Failed to get state of the service bundle {fqin:?}. Error: {err}");
                Err(to_binder_error(err))
            }
        }
    }
}

impl IIdentityVerifier for ServiceProcess {
    fn verify(
        &self,
        process_identifier: &ProcessIdentifier,
        local_fqin: &LocalServiceFqin,
    ) -> BinderResult<()> {
        crate::log_method_name!();
        let result = self.agent_adapter.verify_fqin_for_process(process_identifier, local_fqin);
        match result {
            Ok(_) => Ok(()),
            Err(err) => {
                error!("Failed to verify process identifier {process_identifier:?} for service bundle {local_fqin:?}. Error: {err}");
                Err(to_binder_error(err))
            }
        }
    }
}
