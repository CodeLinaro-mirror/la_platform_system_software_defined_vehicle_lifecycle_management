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
//! Wrapper between the LM agent and the binder ILifecycleManager service process that performs transitions of service bundles.
//! Knows which calls to make to the LM agent to transition a bundle to a given state based on its current one.
//! The wrapper allows to maintain in the LM agent the logic to transition the bundles.

use crate::lifecycle_manager::service_bundle_state::ServiceBundleState;
use crate::lifecycle_manager::service_process::ServiceProcessLauncher;
use crate::lifecycle_manager::{agent::LmAgent, service_process::ProcessLauncher};
use google_sdv_identity::aidl::google::sdv::identity::ProcessIdentifier::ProcessIdentifier;
use google_sdv_identity::aidl::google::sdv::identity::ServiceFqin::ServiceFqin as ServiceFqinAidl;
use google_sdv_service_bundles_identity::aidl::google::sdv::service_bundles::identity::LocalServiceFqin::LocalServiceFqin as LocalServiceFqinAidl;
use log::{debug, warn};
use sdv_status_rs::{SdvResult, SdvStatus, SdvStatusCode};
use std::sync::Arc;
use tracing::instrument;

pub(crate) struct AgentAdapter {
    agent: Arc<dyn LmAgent>,
    process_launcher: Arc<dyn ProcessLauncher>,
}

impl AgentAdapter {
    pub fn new(agent: Arc<dyn LmAgent>) -> Self {
        Self { agent, process_launcher: Arc::new(ServiceProcessLauncher::new()) }
    }

    /// Transitions the service bundle with given FQIN to a CREATED state
    pub fn launch_service(&self, fqin: &ServiceFqinAidl) -> SdvResult<()> {
        self.transition_to_created_state(fqin)
    }

    /// Transitions the service bundle with given FQIN to a STARTED state
    pub fn start_service(&self, fqin: &ServiceFqinAidl) -> SdvResult<()> {
        self.transition_to_started_state(fqin)
    }

    /// Transitions the service bundle with given FQIN to a DESTROYED state
    pub fn shutdown_service(&self, fqin: &ServiceFqinAidl) -> SdvResult<()> {
        self.transition_to_destroyed_state(fqin)
    }

    /// Transitions the service bundle with given FQIN to a CREATED state
    pub fn stop_service(&self, fqin: &ServiceFqinAidl) -> SdvResult<()> {
        self.transition_to_created_state(fqin)
    }

    /// Redirects the kill_service call to the LM Agent
    pub fn kill_service(&self, fqin: &ServiceFqinAidl) -> SdvResult<()> {
        self.agent.kill_service(fqin)
    }

    /// Redirects the is_service_running call to the LM Agent
    pub fn is_service_running(&self, fqin: &ServiceFqinAidl) -> SdvResult<bool> {
        self.agent.is_service_running(fqin)
    }

    /// Redirects the get_service_bundle_state call to the LM Agent
    pub fn get_service_bundle_state(
        &self,
        fqin: &ServiceFqinAidl,
    ) -> SdvResult<ServiceBundleState> {
        self.agent.get_service_bundle_state(fqin)
    }

    /// Redirects the dump call to the LM Agent
    pub fn dump(&self, writer: &mut dyn std::io::Write) -> Result<(), SdvStatus> {
        self.agent.dump(writer)
    }

    /// Redirects the get_service_bundle_process_identifier call to the LM Agent
    pub fn verify_fqin_for_process(
        &self,
        process_identifier: &ProcessIdentifier,
        local_fqin: &LocalServiceFqinAidl,
    ) -> SdvResult<()> {
        self.agent.verify_fqin_for_process(process_identifier, local_fqin)
    }

    /// Transitions the service bundle to a CREATED state taking into account the current state of the bundle.
    #[instrument(skip(self), err)]
    fn transition_to_created_state(&self, fqin: &ServiceFqinAidl) -> SdvResult<()> {
        debug!("Transitioning service bundle {fqin:?} to created state");
        let bundle_state = self.agent.get_service_bundle_state(fqin);
        if let Ok(state) = bundle_state {
            match state {
                ServiceBundleState::Created => {
                    debug!("Service bundle '{fqin:?}' is already created (stopped).");
                    return Ok(());
                }
                ServiceBundleState::Started => {
                    debug!("Service bundle '{fqin:?}' is started, requesting stop.");
                    return self.agent.stop_service(fqin);
                }
            }
        } else {
            debug!("Service bundle '{fqin:?}' is not running, requesting launch.");
            return self.agent.launch_service(fqin, self.process_launcher.clone());
        }
        let error_message =
            format!("Failed to transition service bundle '{fqin:?}' to created state.");
        warn!("{error_message}");
        SdvStatus::with_message(SdvStatusCode::Internal, error_message).into()
    }

    /// Transitions the service bundle to a STARTED state taking  the current state of the bundle.
    #[instrument(skip(self), err)]
    fn transition_to_started_state(&self, fqin: &ServiceFqinAidl) -> SdvResult<()> {
        debug!("Transitioning service bundle {fqin:?} to started state");
        let bundle_state = self.agent.get_service_bundle_state(fqin);
        if let Ok(state) = bundle_state {
            match state {
                ServiceBundleState::Started => {
                    debug!("Service bundle '{fqin:?}' is already started.");
                    return Ok(());
                }
                ServiceBundleState::Created => {
                    debug!("Service bundle '{fqin:?}' created (stopped), requesting start.");
                    return self.agent.start_service(fqin);
                }
            }
        } else {
            debug!("Bundle state for service bundle '{fqin:?}' was not found, launching it.");
            self.agent.launch_service(fqin, self.process_launcher.clone())?;
            debug!("Requesting start of service bundle '{fqin:?}'.");
            return self.agent.start_service(fqin);
        }
        let error_message =
            format!("Failed to transition service bundle '{fqin:?}' to started state.");
        warn!("{error_message}");
        SdvStatus::with_message(SdvStatusCode::Internal, error_message).into()
    }

    /// Transitions the service bundle to a DESTROYED state taking into account the current state of the bundle.
    #[instrument(skip(self), err)]
    fn transition_to_destroyed_state(&self, fqin: &ServiceFqinAidl) -> SdvResult<()> {
        debug!("Transitioning service bundle {fqin:?} to destroyed state");
        let bundle_state = self.agent.get_service_bundle_state(fqin);
        if let Ok(state) = bundle_state {
            match state {
                ServiceBundleState::Created => {
                    debug!("Service bundle '{fqin:?}' is created (stopped), requesting shutdown.");
                    return self.agent.shutdown_service(fqin);
                }
                ServiceBundleState::Started => {
                    debug!("Service bundle '{fqin:?}' is started, requesting stop.");
                    self.agent.stop_service(fqin)?;
                    debug!("Requesting shutdown of service bundle '{fqin:?}'.");
                    return self.agent.shutdown_service(fqin);
                }
            }
        } else {
            debug!("Service bundle '{fqin:?}' is not running, nothing to do.");
            return Ok(());
        }
        let error_message =
            format!("Failed to transition service bundle '{fqin:?}' to destroyed state.");
        warn!("{error_message}");
        SdvStatus::with_message(SdvStatusCode::Internal, error_message).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lifecycle_manager::agent::MockLmAgent;

    fn create_test_fqin() -> ServiceFqinAidl {
        ServiceFqinAidl {
            sdvVmName: "local".to_owned(),
            sdvPackageName: "com.google.test".to_owned(),
            serviceBundleName: "TestBundle".to_owned(),
            serviceInstanceName: "instance".to_owned(),
        }
    }

    // List of calls that are used to transition a service bundle from one state to another.
    #[derive(PartialEq)]
    enum AgentCall {
        Launch,
        Start,
        Stop,
        Shutdown,
    }

    // Assert that only calls from expected_calls are executed, and no other calls.
    // By default, the calls from agent will return an Ok SdvResult unless it's specified in the error_for_calls
    // that a certain call needs to return an error. In this case, we will return a generic Unknown error.
    fn assert_lm_calls(
        agent: &mut MockLmAgent,
        fqin: ServiceFqinAidl,
        expected_calls: Vec<AgentCall>,
        error_for_calls: Vec<AgentCall>,
    ) {
        for call in [AgentCall::Launch, AgentCall::Start, AgentCall::Stop, AgentCall::Shutdown] {
            if expected_calls.contains(&call) {
                let fqin_clone = fqin.clone();
                let return_error = error_for_calls.contains(&call);
                match call {
                    AgentCall::Launch => {
                        agent
                            .expect_launch_service()
                            .once()
                            .withf(move |call_fqin, _| fqin_clone == *call_fqin)
                            .returning(move |_, _| {
                                if return_error {
                                    Err(SdvStatus::new(SdvStatusCode::Unknown))
                                } else {
                                    Ok(())
                                }
                            });
                    }
                    AgentCall::Start => {
                        agent
                            .expect_start_service()
                            .once()
                            .withf(move |call_fqin| fqin_clone == *call_fqin)
                            .returning(move |_| {
                                if return_error {
                                    Err(SdvStatus::new(SdvStatusCode::Unknown))
                                } else {
                                    Ok(())
                                }
                            });
                    }
                    AgentCall::Stop => {
                        agent
                            .expect_stop_service()
                            .once()
                            .withf(move |call_fqin| fqin_clone == *call_fqin)
                            .returning(move |_| {
                                if return_error {
                                    Err(SdvStatus::new(SdvStatusCode::Unknown))
                                } else {
                                    Ok(())
                                }
                            });
                    }
                    AgentCall::Shutdown => {
                        agent
                            .expect_shutdown_service()
                            .once()
                            .withf(move |call_fqin| fqin_clone == *call_fqin)
                            .returning(move |_| {
                                if return_error {
                                    Err(SdvStatus::new(SdvStatusCode::Unknown))
                                } else {
                                    Ok(())
                                }
                            });
                    }
                };
            } else {
                match call {
                    AgentCall::Launch => {
                        agent.expect_launch_service().never();
                    }
                    AgentCall::Start => {
                        agent.expect_start_service().never();
                    }
                    AgentCall::Stop => {
                        agent.expect_stop_service().never();
                    }
                    AgentCall::Shutdown => {
                        agent.expect_shutdown_service().never();
                    }
                };
            }
        }
    }

    fn assert_transition_from_destroyed(
        agent: &mut MockLmAgent,
        fqin: ServiceFqinAidl,
        expected_calls: Vec<AgentCall>,
        error_for_calls: Vec<AgentCall>,
    ) {
        let fqin_clone = fqin.clone();
        // Bundle state Not Found means that the service is not running
        agent
            .expect_get_service_bundle_state()
            .withf(move |call_fqin| fqin_clone == *call_fqin)
            .returning(|_| Err(SdvStatus::new(SdvStatusCode::NotFound)));
        // THEN
        assert_lm_calls(agent, fqin.clone(), expected_calls, error_for_calls);
    }

    fn assert_transition_from_state(
        agent: &mut MockLmAgent,
        fqin: ServiceFqinAidl,
        initial_state: ServiceBundleState,
        expected_calls: Vec<AgentCall>,
        error_for_calls: Vec<AgentCall>,
    ) {
        let fqin_clone = fqin.clone();
        agent
            .expect_get_service_bundle_state()
            .withf(move |call_fqin| fqin_clone == *call_fqin)
            .returning(move |_| Ok(initial_state));
        // THEN
        assert_lm_calls(agent, fqin.clone(), expected_calls, error_for_calls);
    }

    #[test]
    fn test_transition_destroyed_to_created() {
        // GIVEN
        let mut agent = MockLmAgent::default();
        let fqin = create_test_fqin();
        // THEN
        assert_transition_from_destroyed(&mut agent, fqin.clone(), vec![AgentCall::Launch], vec![]);
        // WHEN
        let wrapper = AgentAdapter::new(Arc::new(agent));
        let res = wrapper.launch_service(&fqin);
        assert!(res.is_ok());
    }

    #[test]
    fn test_transition_destroyed_to_started() {
        // GIVEN
        let mut agent = MockLmAgent::default();
        let fqin = create_test_fqin();
        // THEN
        assert_transition_from_destroyed(
            &mut agent,
            fqin.clone(),
            vec![AgentCall::Launch, AgentCall::Start],
            vec![],
        );
        // WHEN
        let wrapper = AgentAdapter::new(Arc::new(agent));
        let res = wrapper.start_service(&fqin);
        assert!(res.is_ok());
    }

    #[test]
    fn test_transition_destroyed_to_destroyed() {
        // GIVEN
        let mut agent = MockLmAgent::default();
        let fqin = create_test_fqin();
        // THEN
        assert_transition_from_destroyed(&mut agent, fqin.clone(), vec![], vec![]);
        // WHEN
        let wrapper = AgentAdapter::new(Arc::new(agent));
        let res = wrapper.shutdown_service(&fqin);
        assert!(res.is_ok());
    }

    #[test]
    fn test_transition_created_to_created() {
        // GIVEN
        let mut agent = MockLmAgent::default();
        let fqin = create_test_fqin();
        // THEN
        assert_transition_from_state(
            &mut agent,
            fqin.clone(),
            ServiceBundleState::Created,
            vec![],
            vec![],
        );
        // WHEN
        let wrapper = AgentAdapter::new(Arc::new(agent));
        let res = wrapper.stop_service(&fqin);
        assert!(res.is_ok());
    }

    #[test]
    fn test_transition_created_to_started() {
        // GIVEN
        let mut agent = MockLmAgent::default();
        let fqin = create_test_fqin();
        // THEN
        assert_transition_from_state(
            &mut agent,
            fqin.clone(),
            ServiceBundleState::Created,
            vec![AgentCall::Start],
            vec![],
        );
        // WHEN
        let wrapper = AgentAdapter::new(Arc::new(agent));
        let res = wrapper.start_service(&fqin);
        assert!(res.is_ok());
    }

    #[test]
    fn test_transition_created_to_destroyed() {
        // GIVEN
        let mut agent = MockLmAgent::default();
        let fqin = create_test_fqin();
        // THEN
        assert_transition_from_state(
            &mut agent,
            fqin.clone(),
            ServiceBundleState::Created,
            vec![AgentCall::Shutdown],
            vec![],
        );
        // WHEN
        let wrapper = AgentAdapter::new(Arc::new(agent));
        let res = wrapper.shutdown_service(&fqin);
        assert!(res.is_ok());
    }

    #[test]
    fn test_transition_started_to_started() {
        // GIVEN
        let mut agent = MockLmAgent::default();
        let fqin = create_test_fqin();
        // THEN
        assert_transition_from_state(
            &mut agent,
            fqin.clone(),
            ServiceBundleState::Started,
            vec![],
            vec![],
        );
        // WHEN
        let wrapper = AgentAdapter::new(Arc::new(agent));
        let res = wrapper.start_service(&fqin);
        assert!(res.is_ok());
    }

    #[test]
    fn test_transition_started_to_created() {
        // GIVEN
        let mut agent = MockLmAgent::default();
        let fqin = create_test_fqin();
        // THEN
        assert_transition_from_state(
            &mut agent,
            fqin.clone(),
            ServiceBundleState::Started,
            vec![AgentCall::Stop],
            vec![],
        );
        // WHEN
        let wrapper = AgentAdapter::new(Arc::new(agent));
        let res = wrapper.stop_service(&fqin);
        assert!(res.is_ok());
    }

    #[test]
    fn test_transition_started_to_destroyed() {
        // GIVEN
        let mut agent = MockLmAgent::default();
        let fqin = create_test_fqin();
        // THEN
        assert_transition_from_state(
            &mut agent,
            fqin.clone(),
            ServiceBundleState::Started,
            vec![AgentCall::Stop, AgentCall::Shutdown],
            vec![],
        );
        // WHEN
        let wrapper = AgentAdapter::new(Arc::new(agent));
        let res = wrapper.shutdown_service(&fqin);
        assert!(res.is_ok());
    }

    // Test calls are redirected to LM Agent

    #[test]
    fn test_kill_service_redirects_success() {
        // GIVEN
        let mut agent = MockLmAgent::default();
        let fqin = create_test_fqin();
        let fqin_clone = fqin.clone();
        // THEN
        agent
            .expect_kill_service()
            .once()
            .withf(move |call_fqin| fqin_clone == *call_fqin)
            .returning(|_| Ok(()));
        // WHEN
        let wrapper = AgentAdapter::new(Arc::new(agent));
        let res = wrapper.kill_service(&fqin);
        assert!(res.is_ok());
    }

    #[test]
    fn test_kill_service_redirects_failure() {
        // GIVEN
        let mut agent = MockLmAgent::default();
        let fqin = create_test_fqin();
        let fqin_clone = fqin.clone();
        // THEN
        agent
            .expect_kill_service()
            .once()
            .withf(move |call_fqin| fqin_clone == *call_fqin)
            .returning(|_| Err(SdvStatus::new(SdvStatusCode::Unknown)));
        // WHEN
        let wrapper = AgentAdapter::new(Arc::new(agent));
        let res = wrapper.kill_service(&fqin);
        assert!(res.is_err());
    }

    #[test]
    fn test_is_service_running_redirects_success() {
        // GIVEN
        let mut agent = MockLmAgent::default();
        let fqin = create_test_fqin();
        let fqin_clone = fqin.clone();
        // THEN
        agent
            .expect_is_service_running()
            .once()
            .withf(move |call_fqin| fqin_clone == *call_fqin)
            .returning(|_| Ok(true));
        // WHEN
        let wrapper = AgentAdapter::new(Arc::new(agent));
        let res = wrapper.is_service_running(&fqin);
        assert!(res.is_ok());
    }

    #[test]
    fn test_is_service_running_redirects_failure() {
        // GIVEN
        let mut agent = MockLmAgent::default();
        let fqin = create_test_fqin();
        let fqin_clone = fqin.clone();
        // THEN
        agent
            .expect_is_service_running()
            .once()
            .withf(move |call_fqin| fqin_clone == *call_fqin)
            .returning(|_| Err(SdvStatus::new(SdvStatusCode::Unknown)));
        // WHEN
        let wrapper = AgentAdapter::new(Arc::new(agent));
        let res = wrapper.is_service_running(&fqin);
        assert!(res.is_err());
    }

    #[test]
    fn test_get_bundle_state_redirects_success() {
        // GIVEN
        let mut agent = MockLmAgent::default();
        let fqin = create_test_fqin();
        let fqin_clone = fqin.clone();
        // THEN
        agent
            .expect_get_service_bundle_state()
            .once()
            .withf(move |call_fqin| fqin_clone == *call_fqin)
            .returning(|_| Ok(ServiceBundleState::Created));
        // WHEN
        let wrapper = AgentAdapter::new(Arc::new(agent));
        let res = wrapper.get_service_bundle_state(&fqin);
        assert!(res.is_ok());
        assert!(res.unwrap() == ServiceBundleState::Created);
    }

    #[test]
    fn test_get_bundle_state_redirects_failure() {
        // GIVEN
        let mut agent = MockLmAgent::default();
        let fqin = create_test_fqin();
        let fqin_clone = fqin.clone();
        // THEN
        agent
            .expect_get_service_bundle_state()
            .once()
            .withf(move |call_fqin| fqin_clone == *call_fqin)
            .returning(|_| Err(SdvStatus::new(SdvStatusCode::Unknown)));
        // WHEN
        let wrapper = AgentAdapter::new(Arc::new(agent));
        let res = wrapper.get_service_bundle_state(&fqin);
        assert!(res.is_err());
    }

    #[test]
    fn test_dump_redirects_success() {
        // GIVEN
        let mut agent = MockLmAgent::default();
        let mut writer = vec![];
        // THEN
        agent.expect_dump().once().returning(|_| Ok(()));
        // WHEN
        let wrapper = AgentAdapter::new(Arc::new(agent));
        let res = wrapper.dump(&mut writer);
        assert!(res.is_ok());
    }

    #[test]
    fn test_dump_redirects_failure() {
        // GIVEN
        let mut agent = MockLmAgent::default();
        let mut writer = vec![];
        // THEN
        agent.expect_dump().once().returning(|_| Err(SdvStatus::new(SdvStatusCode::Unknown)));
        // WHEN
        let wrapper = AgentAdapter::new(Arc::new(agent));
        let res = wrapper.dump(&mut writer);
        assert!(res.is_err());
    }

    // Failure scenarios

    #[test]
    fn test_transition_from_created_to_started_should_return_error_if_start_failed() {
        // GIVEN
        let mut agent = MockLmAgent::default();
        let fqin = create_test_fqin();
        // THEN
        assert_transition_from_state(
            &mut agent,
            fqin.clone(),
            ServiceBundleState::Created,
            vec![AgentCall::Start],
            vec![AgentCall::Start],
        );
        // WHEN
        let wrapper = AgentAdapter::new(Arc::new(agent));
        let res = wrapper.start_service(&fqin);
        // THEN
        assert!(res.is_err());
    }

    #[test]
    fn test_transition_from_destroyed_to_started_should_return_error_if_launch_failed() {
        // GIVEN
        let mut agent = MockLmAgent::default();
        let fqin = create_test_fqin();
        // THEN
        assert_transition_from_destroyed(
            &mut agent,
            fqin.clone(),
            vec![AgentCall::Launch],
            vec![AgentCall::Launch],
        );
        // WHEN
        let wrapper = AgentAdapter::new(Arc::new(agent));
        let res = wrapper.start_service(&fqin);
        // THEN
        assert!(res.is_err());
    }

    #[test]
    fn test_transition_from_destroyed_to_started_should_return_error_if_start_failed() {
        // GIVEN
        let mut agent = MockLmAgent::default();
        let fqin = create_test_fqin();
        // THEN
        assert_transition_from_destroyed(
            &mut agent,
            fqin.clone(),
            vec![AgentCall::Launch, AgentCall::Start],
            vec![AgentCall::Start],
        );
        // WHEN
        let wrapper = AgentAdapter::new(Arc::new(agent));
        let res = wrapper.start_service(&fqin);
        // THEN
        assert!(res.is_err());
    }

    #[test]
    fn test_transition_from_started_to_create_should_return_error_if_stop_failed() {
        // GIVEN
        let mut agent = MockLmAgent::default();
        let fqin = create_test_fqin();
        // THEN
        assert_transition_from_state(
            &mut agent,
            fqin.clone(),
            ServiceBundleState::Started,
            vec![AgentCall::Stop],
            vec![AgentCall::Stop],
        );
        // WHEN
        let wrapper = AgentAdapter::new(Arc::new(agent));
        let res = wrapper.stop_service(&fqin);
        // THEN
        assert!(res.is_err());
    }

    #[test]
    fn test_transition_from_destroyed_to_created_should_return_error_if_launch_failed() {
        // GIVEN
        let mut agent = MockLmAgent::default();
        let fqin = create_test_fqin();
        // THEN
        assert_transition_from_destroyed(
            &mut agent,
            fqin.clone(),
            vec![AgentCall::Launch],
            vec![AgentCall::Launch],
        );
        // WHEN
        let wrapper = AgentAdapter::new(Arc::new(agent));
        let res = wrapper.launch_service(&fqin);
        // THEN
        assert!(res.is_err());
    }

    #[test]
    fn test_transition_from_created_to_destroy_should_return_error_if_shutdown_failed() {
        // GIVEN
        let mut agent = MockLmAgent::default();
        let fqin = create_test_fqin();
        // THEN
        assert_transition_from_state(
            &mut agent,
            fqin.clone(),
            ServiceBundleState::Created,
            vec![AgentCall::Shutdown],
            vec![AgentCall::Shutdown],
        );
        // WHEN
        let wrapper = AgentAdapter::new(Arc::new(agent));
        let res = wrapper.shutdown_service(&fqin);
        // THEN
        assert!(res.is_err());
    }

    #[test]
    fn test_transition_from_started_to_destroy_should_return_error_if_stop_succeed_and_shutdown_failed(
    ) {
        // GIVEN
        let mut agent = MockLmAgent::default();
        let fqin = create_test_fqin();
        // THEN
        assert_transition_from_state(
            &mut agent,
            fqin.clone(),
            ServiceBundleState::Started,
            vec![AgentCall::Stop, AgentCall::Shutdown],
            vec![AgentCall::Shutdown],
        );
        // WHEN
        let wrapper = AgentAdapter::new(Arc::new(agent));
        let res = wrapper.shutdown_service(&fqin);
        // THEN
        assert!(res.is_err());
    }

    #[test]
    fn test_transition_from_started_to_destroy_should_fail_if_stop_failed() {
        // GIVEN
        let mut agent = MockLmAgent::default();
        let fqin = create_test_fqin();
        // THEN
        assert_transition_from_state(
            &mut agent,
            fqin.clone(),
            ServiceBundleState::Started,
            vec![AgentCall::Stop],
            vec![AgentCall::Stop],
        );
        // WHEN
        let wrapper = AgentAdapter::new(Arc::new(agent));
        let res = wrapper.shutdown_service(&fqin);
        // THEN
        assert!(res.is_err());
    }
}
