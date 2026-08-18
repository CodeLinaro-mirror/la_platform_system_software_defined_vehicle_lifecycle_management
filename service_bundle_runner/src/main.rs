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

//! Service bundle runner is a process that is spawned by lifecycle manager agent
//! that loads service bundles as dynamically loaded libraries.
//!
//! Service bundle runner registers service bundles in lifecycle manager agent
//! to receive lifecycle event notifications.

// Module that provides an implementation of IService bundle interface to receive calls from
// lifecycle manager agent.
mod service_binder;

// Module that registers service bundles to receive lifecycle updates from lifecycle manager agent.
mod service_manager_binder;

// Module that executes requests on the main thread.
mod lifecycle_executor;
// Mock library loader used in unit tests.
mod mock_library_loader;
// Module that manages scheduling attributes for runner.
mod scheduling;

use anyhow::{Context, Result, ensure};
use google_sdv_identity::aidl::google::sdv::identity::ServiceFqin::ServiceFqin as ServiceFqinAidl;
use google_sdv_lifecycle::aidl::google::sdv::lifecycle::internal::IServiceManager::{
    BpServiceManager, IServiceManager,
};
use google_sdv_lifecycle::binder::Strong;
use sdv_comms_id::ServiceFqin;
use std::env;
use std::ffi::CString;
use std::str::FromStr;
use std::thread;

use crate::lifecycle_executor::LifecycleExecutor;
use crate::service_binder::ServiceBinder;
use crate::service_manager_binder::ServiceManagerBinder;
use dyn_lib_loader::apex_library_loader::ApexLibraryLoader;
use log::{debug, error, trace, warn};

/// Loads service bundle shared library from the apex.
/// Implements service bundle binder interface that creates, starts, stops and destroys
/// the service bundle instances.
///
fn main() -> anyhow::Result<()> {
    main_impl().inspect_err(|e| {
        error!("Service bundle runner execution failed with an error: {e}");
    })
}

/// SAFETY: The service bundle shared library to be loaded must expose the service bundle C API
/// (ASDV_ServiceBundle_*) with the expected signatures. This is guaranteed because the
/// service_bundle_path is provided by the LifecycleManager, which only loads OEM-signed
/// libraries that cannot be modified by users.
fn main_impl() -> anyhow::Result<()> {
    let args: Vec<String> = env::args().collect();
    ensure!(args.len() >= 3, "Missing service bundle path and fqin");
    let service_bundle_path = args[1].clone();
    let fqin_str = args[2].clone();

    let reset_on_fork = args.iter().any(|arg| arg == "--reset-on-fork");
    let non_flag_args: Vec<&String> = args.iter().filter(|arg| !arg.starts_with("--")).collect();

    let log_tag = if non_flag_args.len() >= 4 {
        non_flag_args[3].as_str()
    } else {
        fqin_str.split_once(':').map_or("service_bundle_runner", |(_prefix, suffix)| suffix)
    };
    sdv_log::init_logger_permissive(log_tag)?;

    // Wait for the parent to signal before continuing.
    // This ensures scheduling parameters are applied.
    debug!("Waiting for parent process to signal continue...");
    let mut buffer = [0u8; 1];
    use std::io::Read;
    if let Err(e) = std::io::stdin().read_exact(&mut buffer) {
        warn!("Failed to read signal from parent: {e}. Proceeding anyway.");
    } else {
        debug!("Received signal to continue.");
    }

    trace!("Service bundle '{fqin_str}' to be loaded and executed from {service_bundle_path}.");
    let fqin = ServiceFqin::from_str(&fqin_str)
        .with_context(|| format!("Failed to parse FQIN from string: {fqin_str})"))?;
    let fqin_aidl = ServiceFqinAidl::from(fqin.clone());

    let cloned_fqin_aidl = fqin_aidl.clone();

    let load_lib_task = thread::spawn(move || {
        debug!("Loading {service_bundle_path} as {cloned_fqin_aidl:?}");
        ApexLibraryLoader::new(&service_bundle_path, &cloned_fqin_aidl.sdvPackageName)
            .with_context(|| format!("Failed to load [{fqin_str}] from \"{service_bundle_path}\""))
    });

    binder::ProcessState::start_thread_pool();

    let service_name = CString::new(fqin.service_name().name())
        .with_context(|| "Failed to convert service name to CString")?;

    let context_handle = thread::spawn(move || {
        sdv_comms_ctx::wait_for_agents()
            .with_context(|| "Waiting for communication stack agents failed")?;
        sdv_comms_ctx::initialise(fqin).with_context(|| "Failed to create context object")
    });

    debug!("Creating IService binder.");
    let service_manager_binder_task = thread::spawn(move || {
        get_service_manager_binder().with_context(|| "Failed to get service manager binder")
    });

    let lib = load_lib_task
        .join()
        .expect("Load library task failed")
        .expect("Failed to load bundle libraries");

    let service_manager_binder = service_manager_binder_task
        .join()
        .expect("Service binder task failed")
        .expect("Failed to get service manager binder");

    // SAFETY: The library is loaded from service_bundle_path, which is provided by the
    // LifecycleManager. This path is trusted to point to a valid service bundle library with
    // the expected C API (ASDV_ServiceBundle_*), as these libraries are signed by OEMs
    // and cannot be modified. It is OEM's responsibility to validate that service bundles
    // comply with API requirements.
    let (mut executor, executor_handle) =
        unsafe { LifecycleExecutor::create_executor_and_handle(lib)? };

    debug!("Creating and registering IService binder.");
    let service_binder = ServiceBinder::new(Some(context_handle), service_name, executor_handle);
    let _binder = ServiceManagerBinder::new(service_binder, service_manager_binder, fqin_aidl);

    // We enforce the flag after finishing initializing the bundle, so that the threads
    // spawned before this point inherit the scheduling configuration previously set.
    if reset_on_fork {
        scheduling::apply_reset_on_fork();
    }

    executor.run();

    Ok(())
}

fn get_service_manager_binder() -> Result<Strong<dyn IServiceManager>> {
    let interface_name =
        <BpServiceManager as IServiceManager>::get_descriptor().to_owned() + "/default";
    binder::wait_for_interface(&interface_name)
        .with_context(|| format!("Failed to find a binder interface '{interface_name}'"))
}
