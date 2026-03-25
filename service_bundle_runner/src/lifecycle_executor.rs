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

use anyhow::{anyhow, Context, Result as AnyhowResult};
use log::debug;
use sdv_comms_ctx::ffi::ASDV_Context;
use std::ffi::c_void;
use std::ffi::CString;
use std::ptr::NonNull;
use std::sync::mpsc::{channel, Receiver, Sender};

use dyn_lib_loader::library_loader::LibraryLoader;

/// Function pointer type for ASDV_ServiceBundle_create.
///
/// # Safety
///   * `ctx` must be a pointer to ASDV_Context which is valid for the duration of this call
///   * `name` must point to a nul-terminated C string which is valid to read for the duration of this call
///   * Function must return a pointer that can be used as an argument for BundleLifecycleFn or nullptr on failure
pub type BundleCreateFn =
    unsafe extern "C" fn(*const ASDV_Context, *const std::os::raw::c_char) -> *mut c_void;

/// Function pointer type for ASDV_ServiceBundle_start, ASDV_ServiceBundle_stop, ASDV_ServiceBundle_destroy.
///
/// # Safety
///   * `bundle` must be a valid pointer returned by `BundleCreateFn`
///   * `name` must point to a nul-terminated C string which is valid to read for the duration of this call
pub type BundleLifecycleFn = unsafe extern "C" fn(*mut c_void, *const std::os::raw::c_char);

/// Wrapper for raw pointers to be sent across threads.
pub struct SendPtr<T>(pub NonNull<T>);

impl<T> SendPtr<T> {
    /// Returns the underlying raw pointer.
    pub fn as_ptr(&self) -> *mut T {
        self.0.as_ptr()
    }
}

impl<T> std::fmt::Debug for SendPtr<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("SendPtr").field(&self.0).finish()
    }
}

impl<T> Clone for SendPtr<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for SendPtr<T> {}

impl<T> From<NonNull<T>> for SendPtr<T> {
    fn from(ptr: NonNull<T>) -> Self {
        Self(ptr)
    }
}

impl<T> From<&T> for SendPtr<T> {
    fn from(r: &T) -> Self {
        Self(NonNull::from(r))
    }
}

// SAFETY: SendPtr wraps a raw pointer that is intended to be sent across threads.
// It is the caller's responsibility to ensure that the pointer is valid and that data access is synchronized.
unsafe impl<T> Send for SendPtr<T> {}

/// Actions that can be performed on a service bundle.
#[derive(Debug, Clone, Copy)]
pub enum LifecycleAction {
    Create { context: SendPtr<ASDV_Context> },
    Start { bundle: SendPtr<c_void> },
    Stop { bundle: SendPtr<c_void> },
    Destroy { bundle: SendPtr<c_void> },
}

/// Result of a lifecycle action.
pub enum TaskResult {
    /// Action succeeded and returned a pointer (e.g., Create).
    Ptr(SendPtr<c_void>),
    /// Action succeeded without returning a value (e.g., Start, Stop, Destroy).
    Unit,
}

/// Request to execute a task.
pub struct Task {
    action: LifecycleAction,
    name: CString,
    tx: Sender<binder::Result<TaskResult>>,
}

/// Handle to submit tasks to the executor.
#[derive(Clone)]
pub struct LifecycleExecutorHandle {
    sender: Sender<Task>,
}

impl LifecycleExecutorHandle {
    fn send_task(&self, action: LifecycleAction, name: CString) -> binder::Result<TaskResult> {
        let (tx, rx) = channel();
        self.sender.send(Task { action, name, tx }).map_err(to_binder_error)?;
        rx.recv().map_err(to_binder_error)?
    }

    /// Executes service bundle creation on the executor thread.
    pub fn execute_create(
        &self,
        context: SendPtr<ASDV_Context>,
        name: CString,
    ) -> binder::Result<SendPtr<c_void>> {
        match self.send_task(LifecycleAction::Create { context }, name)? {
            TaskResult::Ptr(ptr) => Ok(ptr),
            TaskResult::Unit => panic!("Create must return a pointer"),
        }
    }

    /// Executes a service bundle start on the executor thread.
    pub fn execute_start(&self, bundle: SendPtr<c_void>, name: CString) -> binder::Result<()> {
        match self.send_task(LifecycleAction::Start { bundle }, name)? {
            TaskResult::Unit => Ok(()),
            TaskResult::Ptr(_) => panic!("Start must not return a pointer"),
        }
    }

    /// Executes a service bundle stop on the executor thread.
    pub fn execute_stop(&self, bundle: SendPtr<c_void>, name: CString) -> binder::Result<()> {
        match self.send_task(LifecycleAction::Stop { bundle }, name)? {
            TaskResult::Unit => Ok(()),
            TaskResult::Ptr(_) => panic!("Stop must not return a pointer"),
        }
    }

    /// Executes a service bundle destruction on the executor thread.
    pub fn execute_destroy(&self, bundle: SendPtr<c_void>, name: CString) -> binder::Result<()> {
        match self.send_task(LifecycleAction::Destroy { bundle }, name)? {
            TaskResult::Unit => Ok(()),
            TaskResult::Ptr(_) => panic!("Destroy must not return a pointer"),
        }
    }
}

fn to_binder_error<E: std::fmt::Display>(e: E) -> binder::Status {
    binder::Status::new_service_specific_error(
        1,
        Some(&CString::new(e.to_string()).unwrap_or_default()),
    )
}

/// Executor that runs tasks on the current thread.
pub struct LifecycleExecutor<L: LibraryLoader> {
    #[allow(dead_code)]
    library: L,
    bundle_create_fn: BundleCreateFn,
    bundle_start_fn: BundleLifecycleFn,
    bundle_stop_fn: BundleLifecycleFn,
    bundle_destroy_fn: BundleLifecycleFn,
    receiver: Receiver<Task>,
}

impl<L: LibraryLoader> LifecycleExecutor<L> {
    /// Creates a new LifecycleExecutor and its associated handle.
    ///
    /// # SAFETY
    /// The library loaded by the provided LibraryLoader must expose:
    ///   * ASDV_ServiceBundle_create, with signature matching the
    ///     BundleCreateFn type
    ///   * ASDV_ServiceBundle_<action>, with signature matching the
    ///     BundleLifecycleFn type, for each of the other LifecycleAction
    //      kinds.
    pub unsafe fn create_executor_and_handle(
        library: L,
    ) -> AnyhowResult<(Self, LifecycleExecutorHandle)> {
        let (sender, receiver) = channel();
        // SAFETY: The safety requirements for try_new are the same as for `create_executor_and_handle`:
        // the provided library must expose the expected service bundle C API.
        let executor = unsafe { Self::try_new(library, receiver)? };
        Ok((executor, LifecycleExecutorHandle { sender }))
    }

    /// Internal constructor that takes the receiver end of the channel.
    /// # SAFETY
    /// The safety requirements for try_new are the same as for `create_executor_and_handle`:
    /// the provided library must expose the expected service bundle C API.
    unsafe fn try_new(library: L, receiver: Receiver<Task>) -> AnyhowResult<Self> {
        // SAFETY: The provided library must expose the 'ASDV_ServiceBundle_create' symbol
        // with the 'BundleCreateFn' signature.
        let bundle_create_fn = unsafe {
            *library
                .get_symbol::<BundleCreateFn>(c"ASDV_ServiceBundle_create")
                .context("Failed to get symbol ASDV_ServiceBundle_create")?
        };
        // SAFETY: The provided library must expose the 'ASDV_ServiceBundle_start' symbol
        // with the 'BundleLifecycleFn' signature.
        let bundle_start_fn = unsafe {
            *library
                .get_symbol::<BundleLifecycleFn>(c"ASDV_ServiceBundle_start")
                .context("Failed to get symbol ASDV_ServiceBundle_start")?
        };
        // SAFETY: The provided library must expose the 'ASDV_ServiceBundle_stop' symbol
        // with the 'BundleLifecycleFn' signature.
        let bundle_stop_fn = unsafe {
            *library
                .get_symbol::<BundleLifecycleFn>(c"ASDV_ServiceBundle_stop")
                .context("Failed to get symbol ASDV_ServiceBundle_stop")?
        };
        // SAFETY: The provided library must expose the 'ASDV_ServiceBundle_destroy' symbol
        // with the 'BundleLifecycleFn' signature.
        let bundle_destroy_fn = unsafe {
            *library
                .get_symbol::<BundleLifecycleFn>(c"ASDV_ServiceBundle_destroy")
                .context("Failed to get symbol ASDV_ServiceBundle_destroy")?
        };

        Ok(Self {
            library,
            bundle_create_fn,
            bundle_start_fn,
            bundle_stop_fn,
            bundle_destroy_fn,
            receiver,
        })
    }

    /// Runs the executor loop, blocking the current thread until the sender is dropped.
    pub fn run(&mut self) {
        debug!("Serving lifecycle requests on main thread.");
        while let Ok(Task { action, name, tx }) = self.receiver.recv() {
            debug!("Executing lifecycle request {:?} on main thread.", action);
            let res = self.handle_action(action, name);
            let _ = tx.send(res.map_err(to_binder_error));
        }
    }

    fn handle_action(
        &mut self,
        action: LifecycleAction,
        name: CString,
    ) -> AnyhowResult<TaskResult> {
        match action {
            LifecycleAction::Create { context } => {
                self.handle_create(context, name).map(TaskResult::Ptr)
            }
            LifecycleAction::Start { bundle } => {
                self.call_lifecycle_fn(self.bundle_start_fn, bundle, name)?;
                Ok(TaskResult::Unit)
            }
            LifecycleAction::Stop { bundle } => {
                self.call_lifecycle_fn(self.bundle_stop_fn, bundle, name)?;
                Ok(TaskResult::Unit)
            }
            LifecycleAction::Destroy { bundle } => {
                self.call_lifecycle_fn(self.bundle_destroy_fn, bundle, name)?;
                Ok(TaskResult::Unit)
            }
        }
    }

    fn handle_create(
        &mut self,
        context: SendPtr<ASDV_Context>,
        name: CString,
    ) -> AnyhowResult<SendPtr<c_void>> {
        // SAFETY: `context.as_ptr()` is valid as per `SendPtr` contract.
        // `name.as_ptr()` is valid because `name` is an owned `CString` that lives for the duration of this call.
        let ptr = unsafe { (self.bundle_create_fn)(context.as_ptr(), name.as_ptr()) };
        let ptr =
            NonNull::new(ptr).ok_or_else(|| anyhow!("ASDV_ServiceBundle_create returned NULL"))?;
        Ok(SendPtr::from(ptr))
    }

    fn call_lifecycle_fn(
        &self,
        f: BundleLifecycleFn,
        bundle: SendPtr<c_void>,
        name: CString,
    ) -> AnyhowResult<()> {
        // SAFETY: `bundle.as_ptr()` is a valid pointer returned by a previous call to `ASDV_ServiceBundle_create`.
        // `name.as_ptr()` is valid because `name` is an owned `CString` that lives for the duration of this call.
        unsafe { f(bundle.as_ptr(), name.as_ptr()) };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock_library_loader::MockLibraryLoader;
    use bytemuck::TransparentWrapper;
    use sdv_comms_id::ServiceFqin;
    use std::str::FromStr;
    use std::sync::Mutex;
    use std::thread;

    static CALL_LOGS: Mutex<Vec<(usize, String)>> = Mutex::new(Vec::new());

    fn setup_mock_library() -> MockLibraryLoader {
        /// # Safety
        /// This function has the same safety preconditions as `BundleCreateFn`:
        ///   * `ctx` must be valid to read for the duration of this call
        ///   * `name` must point to a nul-terminated C string which is valid to read for the duration of this call
        unsafe extern "C" fn sample_create(
            ctx: *const ASDV_Context,
            name: *const std::os::raw::c_char,
        ) -> *mut std::os::raw::c_void {
            // SAFETY: Caller promises that `name` is valid to read as a `CStr`
            let name_str = unsafe { std::ffi::CStr::from_ptr(name) }.to_string_lossy().into_owned();
            CALL_LOGS.lock().unwrap().push((ctx as usize, format!("create({})", name_str)));
            // Return context address as the bundle pointer to track it across calls.
            ctx as *mut std::os::raw::c_void
        }

        /// # Safety
        /// This function has the same safety preconditions as `BundleLifecycleFn`:
        ///   * `bundle` must be a valid pointer returned by `BundleCreateFn`
        ///   * `name` must point to a nul-terminated C string which is valid to read for the duration of this call
        unsafe extern "C" fn sample_start(
            bundle: *mut std::os::raw::c_void,
            name: *const std::os::raw::c_char,
        ) {
            // SAFETY: Caller promises that `name` is valid to read as a `CStr`
            let name_str = unsafe { std::ffi::CStr::from_ptr(name) }.to_string_lossy().into_owned();
            CALL_LOGS.lock().unwrap().push((bundle as usize, format!("start({})", name_str)));
        }

        /// # Safety
        /// This function has the same safety preconditions as `BundleLifecycleFn`:
        ///   * `bundle` must be a valid pointer returned by `BundleCreateFn`
        ///   * `name` must point to a nul-terminated C string which is valid to read for the duration of this call
        unsafe extern "C" fn sample_stop(
            bundle: *mut std::os::raw::c_void,
            name: *const std::os::raw::c_char,
        ) {
            // SAFETY: Caller promises that `name` is valid to read as a `CStr`
            let name_str = unsafe { std::ffi::CStr::from_ptr(name) }.to_string_lossy().into_owned();
            CALL_LOGS.lock().unwrap().push((bundle as usize, format!("stop({})", name_str)));
        }

        /// # Safety
        /// This function has the same safety preconditions as `BundleLifecycleFn`:
        ///   * `bundle` must be a valid pointer returned by `BundleCreateFn`
        ///   * `name` must point to a nul-terminated C string which is valid to read for the duration of this call
        unsafe extern "C" fn sample_destroy(
            bundle: *mut std::os::raw::c_void,
            name: *const std::os::raw::c_char,
        ) {
            // SAFETY: Caller promises that `name` is valid to read as a `CStr`
            let name_str = unsafe { std::ffi::CStr::from_ptr(name) }.to_string_lossy().into_owned();
            CALL_LOGS.lock().unwrap().push((bundle as usize, format!("destroy({})", name_str)));
        }

        let mut mock = MockLibraryLoader::new();
        mock.define::<BundleCreateFn>(c"ASDV_ServiceBundle_create", sample_create);
        mock.define::<BundleLifecycleFn>(c"ASDV_ServiceBundle_start", sample_start);
        mock.define::<BundleLifecycleFn>(c"ASDV_ServiceBundle_stop", sample_stop);
        mock.define::<BundleLifecycleFn>(c"ASDV_ServiceBundle_destroy", sample_destroy);
        mock
    }

    fn get_logs_for(id: usize) -> Vec<String> {
        CALL_LOGS
            .lock()
            .unwrap()
            .iter()
            .filter(|(log_id, _)| *log_id == id)
            .map(|(_, msg)| msg.clone())
            .collect()
    }

    #[test]
    fn test_executor_lifecycle_flow() {
        let mock = setup_mock_library();
        let fqin = ServiceFqin::from_str("vm:com.package.TestService/instance").unwrap();
        let context = sdv_comms_ctx::initialise(fqin).unwrap();
        let context_ptr = SendPtr::from(ASDV_Context::wrap_ref(&context));
        let ctx_id = context_ptr.as_ptr() as usize;

        // SAFETY: provided mock library exposes ASDV_ServiceBundle_* C API functions with expected signatures.
        let (mut executor, handle) =
            unsafe { LifecycleExecutor::create_executor_and_handle(mock) }.unwrap();

        thread::spawn(move || {
            executor.run();
        });

        let bundle = handle.execute_create(context_ptr, c"instance".into()).unwrap();
        assert!(handle.execute_start(bundle, c"instance".into()).is_ok());
        assert!(handle.execute_stop(bundle, c"instance".into()).is_ok());
        assert!(handle.execute_destroy(bundle, c"instance".into()).is_ok());

        let logs = get_logs_for(ctx_id);
        assert_eq!(
            logs,
            vec![
                "create(instance)".to_string(),
                "start(instance)".to_string(),
                "stop(instance)".to_string(),
                "destroy(instance)".to_string(),
            ]
        );
    }
}
