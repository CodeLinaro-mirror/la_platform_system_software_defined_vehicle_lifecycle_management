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

use anyhow::anyhow;
use binder::Strong;
use bytemuck::TransparentWrapper;
use dyn_lib_loader::library_loader::LibraryLoader;
use google_sdv_lifecycle::aidl::google::sdv::lifecycle::internal::IService::{BnService, IService};

use log::trace;
use sdv_comms_ctx::ffi::ASDV_Context;
use sdv_comms_ctx::ContextImpl;
use std::ffi::c_void;
use std::ffi::CString;
use std::ptr;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::thread;

/// Implements IService binder interface. Implementation propagates the calls from the binder interface
/// called by LM agent to the dynamically loaded service bundle shared library defined by OEM.
pub struct ServiceBinder<L>
where
    L: LibraryLoader,
{
    library: L,
    service_bundle: Mutex<ServiceBundlePointerWrapper>,
    context: OnceLock<ContextImpl>,
    context_handle: Mutex<Option<thread::JoinHandle<Result<ContextImpl, anyhow::Error>>>>,
    service_name: CString,
}

// ServiceBundlePointerWrapper might only contain null or
// value created in ASDV_ServiceBundle_create function. Created value
// is then passed to the other ASDV_ServiceBundle_* functions which are called
// from binder thread pool threads. The wrapped pointer is valid from the moment
// it is created in ASDV_ServiceBundle_create function and to the moment when
// ASDV_ServiceBundle_destroy function is called.
// There is additional synchronization on the binder caller side that guarantees that the
// created service bundle is not used after it is destroyed.
struct ServiceBundlePointerWrapper {
    pointer: *mut c_void,
}

impl ServiceBundlePointerWrapper {
    fn new(pointer: *mut c_void) -> Self {
        Self { pointer }
    }
}

/// Safety: ServiceBundlePointerWrapper's payload is a pointer which is either null or an abstract pointer to a C ABI created service bundle.
/// This pointer is only ever passed to the ASDV_ServiceBundle_* family of functions, which are threadsafe if synchronized.
unsafe impl Send for ServiceBundlePointerWrapper {}

impl<L: LibraryLoader + 'static> binder::Interface for ServiceBinder<L> {}

impl<L: LibraryLoader + 'static> ServiceBinder<L> {
    /// Creates a new instance.
    ///
    /// # Safety
    ///
    /// Caller must ensure that the passed LibraryLoader is obtained via loading
    /// service bundle library that exposes ASDV_ServiceBundle_* C API functions.
    /// This API provides a functions to create/start/stop/destroy service bundle instances and needs to be implemented
    /// in the form of shared library by OEM developers.
    pub unsafe fn new(
        library: L,
        context_handle: Option<thread::JoinHandle<Result<ContextImpl, anyhow::Error>>>,
        service_name: CString,
    ) -> Self {
        ServiceBinder {
            library,
            service_bundle: Mutex::new(ServiceBundlePointerWrapper::new(ptr::null_mut())),
            context: OnceLock::new(),
            context_handle: Mutex::new(context_handle),
            service_name,
        }
    }

    /// Converts this object to a reference to the binder interface.
    /// This call consumes self.
    pub fn convert_to_binder(self) -> Strong<dyn IService> {
        BnService::new_binder(self, binder::BinderFeatures::default())
    }
}

impl<L: LibraryLoader + 'static> IService for ServiceBinder<L> {
    fn onCreate(&self) -> binder::Result<()> {
        trace!("ServiceBinder::create");
        // Safety: We require the caller to provide the LibraryLoader instance on ServiceBinder object creation
        // that exposes the ASDV_ServiceBundle_create C API function
        let bundle_create_fn = unsafe {
            self.library
                .get_symbol::<extern "C" fn(
                    *const ASDV_Context,
                    *const ::std::os::raw::c_char,
                ) -> *mut std::os::raw::c_void>(c"ASDV_ServiceBundle_create")
                .unwrap()
        };
        let context_handle = self.context_handle.lock().unwrap().take();
        let context = (if let Some(handle) = context_handle {
            handle.join().expect("Context join handle failed to execute")
        } else {
            // This case should not happen in production code.
            Err(anyhow!("Handle for context was not set"))
        })
        .expect("Failed to create context");

        let mut lock = self.service_bundle.lock().unwrap();
        let context = self.context.get_or_init(|| context);
        let context = ASDV_Context::wrap_ref(context) as *const ASDV_Context;

        let result = bundle_create_fn(context, self.service_name.as_ptr());
        *lock = ServiceBundlePointerWrapper::new(result);
        Ok(())
    }

    fn onStart(&self) -> binder::Result<()> {
        trace!("ServiceBinder::start");
        let lock = self.service_bundle.lock().unwrap();
        // Safety: We require the caller to provide the LibraryLoader instance on ServiceBinder object creation
        // that exposes the ASDV_ServiceBundle_start C API function
        let bundle_start_fn = unsafe {
            self.library
                .get_symbol::<unsafe extern "C" fn(*mut std::os::raw::c_void, *const ::std::os::raw::c_char,)>(
                    c"ASDV_ServiceBundle_start",
                )
                .unwrap()
        };

        // Safety: we pass the pointer to the service bundle object created by ASDV_ServiceBundle_create
        // function and not destroyed
        unsafe { bundle_start_fn(lock.pointer, self.service_name.as_ptr()) };
        Ok(())
    }

    fn onStop(&self) -> binder::Result<()> {
        trace!("ServiceBinder::stop");
        let lock = self.service_bundle.lock().unwrap();
        // Safety: We require the caller to provide the LibraryLoader instance on ServiceBinder object creation
        // that exposes the ASDV_ServiceBundle_stop C API function
        let bundle_stop_fn = unsafe {
            self.library
                .get_symbol::<unsafe extern "C" fn(*mut std::os::raw::c_void, *const ::std::os::raw::c_char,)>(
                    c"ASDV_ServiceBundle_stop",
                )
                .unwrap()
        };

        // Safety: we pass the pointer to the service bundle object created by ASDV_ServiceBundle_create
        // function and not destroyed
        unsafe { bundle_stop_fn(lock.pointer, self.service_name.as_ptr()) };
        Ok(())
    }

    fn onDestroy(&self) -> binder::Result<()> {
        trace!("ServiceBinder::destroy");
        let mut lock = self.service_bundle.lock().unwrap();
        // Safety: We require the caller to provide the LibraryLoader instance on ServiceBinder object creation
        // that exposes the ASDV_ServiceBundle_destroy C API function
        let bundle_drop_fn = unsafe {
            self.library
                .get_symbol::<unsafe extern "C" fn(*mut std::os::raw::c_void, *const ::std::os::raw::c_char,)>(
                    c"ASDV_ServiceBundle_destroy",
                )
                .unwrap()
        };

        // Safety: we pass the pointer to the service bundle object created by ASDV_ServiceBundle_create
        // function and not destroyed
        unsafe { bundle_drop_fn(lock.pointer, self.service_name.as_ptr()) };
        *lock = ServiceBundlePointerWrapper::new(ptr::null_mut());
        Ok(())
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::mock_library_loader::MockLibraryLoader;
    use sdv_comms_id::ServiceFqin;
    use std::str::FromStr;

    #[test]
    fn test_service_bundle_on_create_called_when_service_binder_on_create_triggered() {
        extern "C" fn sample(
            _t: *const ASDV_Context,
            _name: *const ::std::os::raw::c_char,
        ) -> *mut std::os::raw::c_void {
            ptr::null_mut()
        }

        let mut mock = MockLibraryLoader::new();
        // defines the test expectation, fails if method is not called
        mock.define::<extern "C" fn(
            *const ASDV_Context,
            *const ::std::os::raw::c_char,
        ) -> *mut std::os::raw::c_void>(c"ASDV_ServiceBundle_create", sample);

        let fqin = ServiceFqin::from_str("local-vm:com.android.sdv.samples.lifecycle.apex.LifecycleRustSampleServiceBundle/instance-10").unwrap();
        let fqin_clone = fqin.clone();
        let context_handle = thread::spawn(move || {
            sdv_comms_ctx::initialise(fqin_clone).map_err(anyhow::Error::from)
        });

        // SAFETY: provided 'mock' library exposes ASDV_ServiceBundle_* C API function relevant for this test call
        let service_binder =
            unsafe { ServiceBinder::new(mock, Some(context_handle), c"instance-10".into()) };
        let result = service_binder.onCreate();
        assert!(result.is_ok());
    }

    #[test]
    fn test_service_bundle_on_start_called_when_service_binder_on_start_triggered() {
        unsafe extern "C" fn sample(
            _t: *mut std::os::raw::c_void,
            _name: *const ::std::os::raw::c_char,
        ) {
        }

        let mut mock = MockLibraryLoader::new();
        // defines the test expectation, fails if method is not called
        mock.define::<unsafe extern "C" fn(*mut std::os::raw::c_void, *const ::std::os::raw::c_char)>(
            c"ASDV_ServiceBundle_start",
            sample,
        );

        // SAFETY: provided 'mock' library exposes ASDV_ServiceBundle_* C API function relevant for this test call
        let service_binder = unsafe { ServiceBinder::new(mock, None, c"ServiceName".into()) };
        let result = service_binder.onStart();
        assert!(result.is_ok());
    }

    #[test]
    fn test_service_bundle_on_stop_called_when_service_binder_on_stop_triggered() {
        unsafe extern "C" fn sample(
            _t: *mut std::os::raw::c_void,
            _name: *const ::std::os::raw::c_char,
        ) {
        }

        let mut mock = MockLibraryLoader::new();
        // defines the test expectation, fails if method is not called
        mock.define::<unsafe extern "C" fn(*mut std::os::raw::c_void, *const ::std::os::raw::c_char)>(
            c"ASDV_ServiceBundle_stop",
            sample,
        );

        // SAFETY: provided 'mock' library exposes ASDV_ServiceBundle_* C API function relevant for this test call
        let service_binder = unsafe { ServiceBinder::new(mock, None, c"ServiceName".into()) };
        let result = service_binder.onStop();
        assert!(result.is_ok());
    }

    #[test]
    fn test_service_bundle_on_destroy_called_when_service_binder_on_destroy_triggered() {
        unsafe extern "C" fn sample(
            _t: *mut std::os::raw::c_void,
            _name: *const ::std::os::raw::c_char,
        ) {
        }

        let mut mock = MockLibraryLoader::new();
        // defines the test expectation, fails if method is not called
        mock.define::<unsafe extern "C" fn(*mut std::os::raw::c_void, *const ::std::os::raw::c_char)>(
            c"ASDV_ServiceBundle_destroy",
            sample,
        );

        // SAFETY: provided 'mock' library exposes ASDV_ServiceBundle_* C API function relevant for this test call
        let service_binder = unsafe { ServiceBinder::new(mock, None, c"ServiceName".into()) };
        let result = service_binder.onDestroy();
        assert!(result.is_ok());
    }
}
