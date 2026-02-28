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
//! Lifecycle manager device integration tests

#![allow(dead_code)]

#[cfg(test)]
mod tests {
    use google_sdv_identity::aidl::google::sdv::identity::ServiceFqin::ServiceFqin;
    use google_sdv_lifecycle_manager::aidl::google::sdv::lifecycle::ILifecycleManager::{
        BpLifecycleManager, ILifecycleManager,
    };
    use google_sdv_lifecycle_manager::aidl::google::sdv::lifecycle::IServiceBundleState::IServiceBundleState;
    use google_sdv_lifecycle_manager::aidl::google::sdv::lifecycle::ResponseCode::ResponseCode;
    use google_sdv_lifecycle_test::aidl::google::sdv::lifecycle::test::IServiceCallbackVerifier::{
        BpServiceCallbackVerifier, IServiceCallbackVerifier,
    };
    use google_sdv_lifecycle_test::aidl::google::sdv::lifecycle::test::ISigtermReceivedCallback::{
        BnSigtermReceivedCallback, ISigtermReceivedCallback,
    };
    use named_lock::NamedLock;
    use std::panic;
    use std::sync::{Arc, Mutex};
    use std::{thread, time::Duration};

    /// Binder callback implementation used to verify that service bundle notified this test
    /// executable that it a SIGTERM signal during test execution.
    struct SigtermReceivedCallback {
        received: Arc<Mutex<bool>>,
    }

    impl SigtermReceivedCallback {
        fn new(received: Arc<Mutex<bool>>) -> Self {
            Self { received }
        }
    }

    impl binder::Interface for SigtermReceivedCallback {}

    impl ISigtermReceivedCallback for SigtermReceivedCallback {
        fn onSigtermReceived(&self) -> binder::Result<()> {
            *self.received.lock().unwrap() = true;
            Ok(())
        }
    }

    // C++ service bundle binary to be executed in this test suite
    // cfg is a compiler flag that is provided by soong test target
    #[cfg(cpp)]
    fn get_service_bundle_fqin() -> ServiceFqin {
        ServiceFqin {
            sdvVmName: "test-vm-name".to_owned(),
            sdvPackageName: "com.sdv.google.sample.lifecycle.apex".to_owned(),
            serviceBundleName: "LifecycleCppTestServiceBundle".to_owned(),
            serviceInstanceName: "test-instance-name".to_owned(),
        }
    }

    // Rust service bundle binary to be executed in this test suite, controlled by a compiler flag in the soong test target
    // cfg is a compiler flag that is provided by soong test target
    #[cfg(rust)]
    fn get_service_bundle_fqin() -> ServiceFqin {
        ServiceFqin {
            sdvVmName: "test-vm-name".to_owned(),
            sdvPackageName: "com.sdv.google.sample.lifecycle.apex".to_owned(),
            serviceBundleName: "LifecycleRustTestServiceBundle".to_owned(),
            serviceInstanceName: "test-instance-name".to_owned(),
        }
    }

    /// Gets lifecycle manager binder service handler
    fn get_lifecycle_manager() -> binder::Strong<dyn ILifecycleManager> {
        let descriptor =
            <BpLifecycleManager as ILifecycleManager>::get_descriptor().to_owned() + "/default";
        let expect_str = "Unable to find {descriptor}";
        binder::wait_for_interface(&descriptor).expect(expect_str)
    }

    /// Gets test service binder handler which is used to verify that certain methods were called during test execution
    fn get_test_service() -> binder::Strong<dyn IServiceCallbackVerifier> {
        let descriptor = <BpServiceCallbackVerifier as IServiceCallbackVerifier>::get_descriptor()
            .to_owned()
            + "/default";
        let expect_str = "Unable to find {descriptor}.";
        binder::wait_for_interface(&descriptor).expect(expect_str)
    }

    /// Test helper that launches service binary at the start of the test and kills it at the end.
    /// Soong test runner runs each test in parallel in a separate process. This leads to errors
    /// when running tests overlap due to binder registration and using same service fqin.
    /// This function uses lock to execute tests sequentially to avoid mentioned issues.
    fn test_launch_service<F>(test: F)
    where
        F: FnOnce() + panic::UnwindSafe,
    {
        let lock = NamedLock::create("test_lock").unwrap();
        let _guard = lock.lock().unwrap();

        let fqin = get_service_bundle_fqin();

        let lifecycle_manager = get_lifecycle_manager();
        let result = lifecycle_manager.launchService(&fqin);
        assert!(result.is_ok());

        // Waiting to let service start
        let launched = wait_for_service_launch(&fqin);
        assert!(launched, "Service {} did not launch", &fqin.serviceBundleName);

        let result = panic::catch_unwind(|| {
            test();
        });

        // service might be killed during test execution so we don't check the status here
        let _res = lifecycle_manager.killService(&fqin);
        assert!(result.is_ok());
    }

    #[test]
    fn test_service_on_create_called_when_service_is_launched() {
        // WHEN
        test_launch_service(|| {
            let test_service = get_test_service();

            // THEN
            let result = test_service.onCreateCalled();
            assert!(result.is_ok());
            assert!(result.unwrap());
        });
    }

    #[test]
    fn test_service_on_start_called_when_service_is_started() {
        // WHEN
        test_launch_service(|| {
            let test_service = get_test_service();

            let lifecycle_manager = get_lifecycle_manager();
            let fqin = get_service_bundle_fqin();

            // WHEN
            let result = lifecycle_manager.startService(&fqin);
            assert!(result.is_ok());

            // THEN
            let result = test_service.onStartCalled();
            assert!(result.is_ok());
            assert!(result.unwrap());
        });
    }

    #[test]
    fn test_service_on_stop_called_when_service_is_stopped() {
        test_launch_service(|| {
            // GIVEN
            let test_service = get_test_service();
            let result = test_service.onStopCalled();
            assert!(result.is_ok());
            assert!(!result.unwrap());

            let lifecycle_manager = get_lifecycle_manager();
            let fqin = get_service_bundle_fqin();
            // First we start the service to make sure it can be stopped after
            let result = lifecycle_manager.startService(&fqin);
            assert!(result.is_ok());

            // WHEN
            let result = lifecycle_manager.stopService(&fqin);
            assert!(result.is_ok());

            // THEN
            let result = test_service.onStopCalled();
            assert!(result.is_ok());
            assert!(result.unwrap());
        });
    }

    #[test]
    fn test_service_sigterm_received_on_shutdown() {
        test_launch_service(|| {
            // GIVEN
            let test_service = get_test_service();
            let lifecycle_manager = get_lifecycle_manager();
            let fqin = get_service_bundle_fqin();

            let sigterm_received = Arc::new(Mutex::new(false));
            let callback = BnSigtermReceivedCallback::new_binder(
                SigtermReceivedCallback::new(sigterm_received.clone()),
                binder::BinderFeatures::default(),
            );

            let result = test_service.registerSigtermReceivedCallback(&callback);
            assert_eq!(result, Ok(()));

            // Start the thread pool, if it hasn't been started already, so the
            // SigtermReceivedCallback has a thread where it can execute.
            binder::ProcessState::start_thread_pool();

            // WHEN
            let result = lifecycle_manager.shutdownService(&fqin);
            assert_eq!(result, Ok(()));

            // THEN
            // wait for SIGTERM to be received (Agent::shutdown_service sends it)
            let mut received = false;
            for _ in 1..40 {
                received = *sigterm_received.lock().unwrap();
                if received {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }

            assert!(received, "SIGTERM signal was not received by the service");
        });
    }

    // TODO(b/308389603): remove test when isServiceRunning API is removed
    #[test]
    fn test_service_is_running_after_being_launched() {
        // WHEN
        test_launch_service(|| {
            let lifecycle_manager = get_lifecycle_manager();
            let fqin = get_service_bundle_fqin();

            // THEN
            let result = lifecycle_manager.isServiceRunning(&fqin);
            assert!(result.is_ok());
            assert!(result.unwrap());
        });
    }

    #[test]
    fn test_bundle_state_created_after_being_launched() {
        // WHEN
        test_launch_service(|| {
            let lifecycle_manager = get_lifecycle_manager();
            let fqin = get_service_bundle_fqin();

            // THEN
            let result = lifecycle_manager.getServiceBundleState(&fqin);
            assert!(result.is_ok());
            assert_eq!(result.unwrap(), IServiceBundleState::CREATED);
        });
    }

    // TODO(b/308389603): remove test when isServiceRunning API is removed
    #[test]
    fn test_service_is_not_running_after_being_killed() {
        test_launch_service(|| {
            // GIVEN
            let fqin = get_service_bundle_fqin();
            let lifecycle_manager = get_lifecycle_manager();
            let result = lifecycle_manager.isServiceRunning(&fqin);
            assert!(result.is_ok());
            assert!(result.unwrap());

            // WHEN
            let result = lifecycle_manager.killService(&fqin);
            assert!(result.is_ok());

            wait_for_service_not_found(&fqin);

            // THEN
            let result = lifecycle_manager.isServiceRunning(&fqin);
            assert!(result.is_ok());
            assert!(!result.unwrap());
        });
    }

    #[test]
    fn test_bundle_state_not_found_after_being_killed() {
        test_launch_service(|| {
            // GIVEN
            let lifecycle_manager = get_lifecycle_manager();
            let fqin = get_service_bundle_fqin();
            let result = lifecycle_manager.getServiceBundleState(&fqin);
            assert!(result.is_ok());
            assert_eq!(result.unwrap(), IServiceBundleState::CREATED);

            // WHEN
            let result = lifecycle_manager.killService(&fqin);
            assert!(result.is_ok());

            let not_found = wait_for_service_not_found(&fqin);

            // THEN
            assert!(not_found, "Service {} was not killed.", &fqin.serviceBundleName);
        });
    }

    // TODO(b/308389603): remove test when isServiceRunning API is removed
    #[test]
    fn test_service_killed_and_started_again() {
        test_launch_service(|| {
            // GIVEN
            let fqin = get_service_bundle_fqin();
            let lifecycle_manager = get_lifecycle_manager();
            let result = lifecycle_manager.isServiceRunning(&fqin);
            assert!(result.is_ok());
            assert!(result.unwrap());

            // WHEN
            let result = lifecycle_manager.killService(&fqin);
            assert!(result.is_ok());

            wait_for_service_not_found(&fqin);

            let result = lifecycle_manager.isServiceRunning(&fqin);
            assert!(result.is_ok());
            assert!(!result.unwrap());
        });

        // THEN
        test_launch_service(|| {
            let lifecycle_manager = get_lifecycle_manager();
            let fqin = get_service_bundle_fqin();
            let result = lifecycle_manager.isServiceRunning(&fqin);
            assert!(result.is_ok());
            assert!(result.unwrap());
        });
    }

    #[test]
    fn test_bundle_state_created_when_service_killed_and_started_again() {
        test_launch_service(|| {
            // GIVEN
            let lifecycle_manager = get_lifecycle_manager();
            let fqin = get_service_bundle_fqin();
            let result = lifecycle_manager.getServiceBundleState(&fqin);
            assert!(result.is_ok());
            assert_eq!(result.unwrap(), IServiceBundleState::CREATED);

            // WHEN
            let result = lifecycle_manager.killService(&fqin);
            assert!(result.is_ok());

            let not_found = wait_for_service_not_found(&fqin);
            assert!(not_found, "Service {} not killed.", &fqin.serviceBundleName);
        });

        // THEN
        test_launch_service(|| {
            let lifecycle_manager = get_lifecycle_manager();
            let fqin = get_service_bundle_fqin();
            let result = lifecycle_manager.getServiceBundleState(&fqin);
            assert!(result.is_ok());
            assert_eq!(result.unwrap(), IServiceBundleState::CREATED);
        });
    }

    #[test]
    fn test_kill_non_started_service() {
        // GIVEN
        let lifecycle_manager = get_lifecycle_manager();
        let fqin =
            ServiceFqin { serviceBundleName: "NON_EXISTING".to_owned(), ..Default::default() };
        // WHEN
        let result = lifecycle_manager.killService(&fqin);
        // THEN
        assert!(result.is_err());
    }

    // TODO(b/308389603): remove test when isServiceRunning API is removed
    #[test]
    fn test_non_existing_service_not_running() {
        // GIVEN
        let lifecycle_manager = get_lifecycle_manager();
        let fqin =
            ServiceFqin { serviceBundleName: "NON_EXISTING".to_owned(), ..Default::default() };
        // WHEN
        let result = lifecycle_manager.isServiceRunning(&fqin);
        // THEN
        assert!(result.is_ok());
        assert!(!result.unwrap())
    }

    #[test]
    fn test_non_existing_service_bundle_state_error() {
        // GIVEN
        let lifecycle_manager = get_lifecycle_manager();
        let fqin =
            ServiceFqin { serviceBundleName: "NON_EXISTING".to_owned(), ..Default::default() };
        // WHEN
        let result = lifecycle_manager.getServiceBundleState(&fqin);
        // THEN
        assert!(result.is_err());
        assert_eq!(result.unwrap_err().service_specific_error(), ResponseCode::SERVICE_NOT_FOUND.0);
    }

    #[test]
    fn test_bundle_state_created_after_being_stopped() {
        test_launch_service(|| {
            // GIVEN
            let lifecycle_manager = get_lifecycle_manager();
            let fqin = get_service_bundle_fqin();
            let result = lifecycle_manager.getServiceBundleState(&fqin);

            assert!(result.is_ok());
            assert_eq!(result.unwrap(), IServiceBundleState::CREATED);
            // WHEN
            let result = lifecycle_manager.stopService(&fqin);
            assert!(result.is_ok());

            // THEN
            let result = lifecycle_manager.getServiceBundleState(&fqin);
            assert!(result.is_ok());
            assert_eq!(result.unwrap(), IServiceBundleState::CREATED);
        });
    }

    fn wait_for_service_not_found(fqin: &ServiceFqin) -> bool {
        for _ in 1..10 {
            thread::sleep(Duration::from_millis(300));
            let result = get_lifecycle_manager().getServiceBundleState(fqin);
            // In current LM logic, after service bundle stops, it deregisters it and removes it from internal states.
            // So we need to wait until the service returns SERVICE_NOT_FOUND error.
            if let Err(status) = result {
                return status.service_specific_error() == ResponseCode::SERVICE_NOT_FOUND.0;
            } else {
                continue;
            }
        }
        false
    }

    fn wait_for_service_launch(fqin: &ServiceFqin) -> bool {
        for _ in 1..10 {
            thread::sleep(Duration::from_millis(300));
            let result = get_lifecycle_manager().getServiceBundleState(fqin);
            if let Ok(state) = result {
                if state != IServiceBundleState::CREATED {
                    continue;
                } else {
                    return true;
                }
            }
        }
        false
    }
}
