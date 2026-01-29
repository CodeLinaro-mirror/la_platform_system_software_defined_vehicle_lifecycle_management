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

use binder::Strong;
use google_sdv_lifecycle::aidl::google::sdv::lifecycle::internal::IService::{BnService, IService};

use crate::lifecycle_executor::{LifecycleExecutorHandle, SendPtr};
use bytemuck::TransparentWrapper;
use log::trace;
use sdv_comms_ctx::ffi::ASDV_Context;
use sdv_comms_ctx::ContextImpl;
use std::ffi::{c_void, CString};
use std::sync::Mutex;
use std::sync::OnceLock;
use std::thread;

/// Implements IService binder interface. Implementation propagates the calls from the binder interface
/// called by LM agent to the dynamically loaded service bundle shared library defined by OEM.
pub struct ServiceBinder {
    context: OnceLock<ContextImpl>,
    context_handle: Mutex<Option<thread::JoinHandle<Result<ContextImpl, anyhow::Error>>>>,
    service_bundle: Mutex<Option<SendPtr<c_void>>>,
    service_name: CString,
    request_sender: LifecycleExecutorHandle,
}

impl binder::Interface for ServiceBinder {}

impl ServiceBinder {
    /// Creates a new instance.
    pub fn new(
        context_handle: Option<thread::JoinHandle<Result<ContextImpl, anyhow::Error>>>,
        service_name: CString,
        request_sender: LifecycleExecutorHandle,
    ) -> Self {
        ServiceBinder {
            context: OnceLock::new(),
            context_handle: Mutex::new(context_handle),
            service_bundle: Mutex::new(None),
            service_name,
            request_sender,
        }
    }

    /// Converts this object to a reference to the binder interface.
    /// This call consumes self.
    pub fn convert_to_binder(self) -> Strong<dyn IService> {
        BnService::new_binder(self, binder::BinderFeatures::default())
    }

    fn get_bundle(&self) -> binder::Result<SendPtr<c_void>> {
        (*self.service_bundle.lock().unwrap()).ok_or_else(|| {
            binder::Status::new_service_specific_error(1, Some(c"Service bundle not created"))
        })
    }
}

impl IService for ServiceBinder {
    fn onCreate(&self) -> binder::Result<()> {
        trace!("ServiceBinder::onCreate");

        let context = self.context.get_or_init(|| {
            let context_handle = self.context_handle.lock().unwrap().take();
            if let Some(handle) = context_handle {
                handle
                    .join()
                    .expect("Context join handle failed to execute")
                    .expect("Failed to create context")
            } else {
                panic!("Handle for context was not set, and context wasn't initialized either.");
            }
        });

        // SAFETY: ASDV_Context::wrap_ref returns a pointer that remains valid as long as 'context' is alive.
        // Since 'context' is moved into the binder, it will stay alive for the duration of the binder.
        let context_ptr = SendPtr::from(ASDV_Context::wrap_ref(context));

        let bundle = self.request_sender.execute_create(context_ptr, self.service_name.clone())?;
        let mut guard = self.service_bundle.lock().unwrap();
        if guard.is_some() {
            log::warn!("Service bundle already created, overwriting previous bundle reference.");
        }
        *guard = Some(bundle);
        Ok(())
    }

    fn onStart(&self) -> binder::Result<()> {
        trace!("ServiceBinder::onStart");
        let bundle = self.get_bundle()?;
        self.request_sender.execute_start(bundle, self.service_name.clone())
    }

    fn onStop(&self) -> binder::Result<()> {
        trace!("ServiceBinder::onStop");
        let bundle = self.get_bundle()?;
        self.request_sender.execute_stop(bundle, self.service_name.clone())
    }

    fn onDestroy(&self) -> binder::Result<()> {
        trace!("ServiceBinder::onDestroy");
        let bundle = self.get_bundle()?;
        let result = self.request_sender.execute_destroy(bundle, self.service_name.clone());
        if result.is_ok() {
            *self.service_bundle.lock().unwrap() = None;
        }
        result
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::lifecycle_executor::{BundleCreateFn, BundleLifecycleFn, LifecycleExecutor};
    use crate::mock_library_loader::MockLibraryLoader;
    use sdv_comms_id::ServiceFqin;
    use std::ptr;
    use std::str::FromStr;

    fn setup_mock_library() -> MockLibraryLoader {
        unsafe extern "C" fn sample_create(
            _t: *const ASDV_Context,
            _name: *const std::os::raw::c_char,
        ) -> *mut std::os::raw::c_void {
            // Return a non-null pointer for "success"
            ptr::dangling_mut::<std::os::raw::c_void>()
        }

        unsafe extern "C" fn sample_lifecycle(
            _t: *mut std::os::raw::c_void,
            _name: *const std::os::raw::c_char,
        ) {
        }

        let mut mock = MockLibraryLoader::new();
        mock.define::<BundleCreateFn>(c"ASDV_ServiceBundle_create", sample_create);
        mock.define::<BundleLifecycleFn>(c"ASDV_ServiceBundle_start", sample_lifecycle);
        mock.define::<BundleLifecycleFn>(c"ASDV_ServiceBundle_stop", sample_lifecycle);
        mock.define::<BundleLifecycleFn>(c"ASDV_ServiceBundle_destroy", sample_lifecycle);
        mock
    }

    #[test]
    fn test_service_binder_on_create_multiple_times_succeeds() {
        let mock = setup_mock_library();
        let fqin = ServiceFqin::from_str("vm:com.package.TestService2/instance").unwrap();
        let fqin_clone = fqin.clone();
        let context_handle = thread::spawn(move || {
            sdv_comms_ctx::initialise(fqin_clone).map_err(anyhow::Error::from)
        });

        // SAFETY: provided mock library exposes ASDV_ServiceBundle_* C API functions with expected signatures.
        let (mut executor, handle) =
            unsafe { LifecycleExecutor::create_executor_and_handle(mock) }.unwrap();
        thread::spawn(move || {
            executor.run();
        });

        let service_binder = ServiceBinder::new(Some(context_handle), c"instance".into(), handle);

        assert!(service_binder.onCreate().is_ok());
        // Second onCreate call should succeed without panic.
        assert!(service_binder.onCreate().is_ok());
    }

    #[test]
    fn test_service_binder_recreate_after_destroy() {
        let mock = setup_mock_library();
        let fqin = ServiceFqin::from_str("vm:com.package.TestService3/instance").unwrap();
        let fqin_clone = fqin.clone();
        let context_handle = thread::spawn(move || {
            sdv_comms_ctx::initialise(fqin_clone).map_err(anyhow::Error::from)
        });

        // SAFETY: provided mock library exposes ASDV_ServiceBundle_* C API functions with expected signatures.
        let (mut executor, handle) =
            unsafe { LifecycleExecutor::create_executor_and_handle(mock) }.unwrap();
        thread::spawn(move || {
            executor.run();
        });

        let service_binder = ServiceBinder::new(Some(context_handle), c"instance".into(), handle);

        assert!(service_binder.onCreate().is_ok());
        assert!(service_binder.onStart().is_ok());
        assert!(service_binder.onStop().is_ok());
        assert!(service_binder.onDestroy().is_ok());

        // Calling Start after Destroy should fail since bundle is uninitialized
        assert!(service_binder.onStart().is_err());

        // Calling Create again should succeed and repopulate the bundle.
        assert!(service_binder.onCreate().is_ok());
        assert!(service_binder.onStart().is_ok());
    }
}
