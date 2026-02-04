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

//! WARNING: This is an experimental API and not expected to be stable or final.
//! Content of the file might drastically change with further development iterations.
//!
//! ServiceBundle is a high-level abstraction for SDV application execution.
//! Service bundle provides the basic lifecycle notifications for starting and
//! stopping the dynamic activities.
//!
//! OEM service bundles are expected to implement this trait to subscribe
//! service bundles to lifecycle events.

/// Single entry point for all SDV comms stack APIs.
use sdv_comms::ContextRef;

/// Service bundles need to be registered to be able to receive lifecycle events.
/// See [`register_service_bundle`] macro documentation for details.
///
/// If the service bundle needs to do memory allocations and static data loading,
/// it needs to be performed as part of the trait instance creation by defining a constructor
/// like new() function.
/// Allocating dynamic resources (sockets, files, etc) at this phase is strongly discouraged
/// due to the possible system Suspend-to-RAM/DISK.
///
/// To deallocate static resources, developers need to implement [std::ops::Drop] trait.
///
/// Error handling.
///
/// Non critical errors that might occur inside service bundle methods are expected to be
/// handled gracefully by service bundle developers.
/// Explicit panicking or unwrapping of the error types is strongly discouraged and leads
/// to service bundle process crashes.
pub trait ServiceBundle: Send + Sync {
    /// Creates the new instance of the service bundle.
    ///
    /// Memory allocations and static data loading should be done as
    /// part of this method.
    ///
    /// Loading of the dynamic resources (sockets, files, etc)
    /// is strongly discouraged due to possible Suspend-to-RAM scenario.
    ///
    /// The dynamic data can be loaded in the [Self::on_start()] method.
    ///
    /// Context object is provided as a parameter that gives access to the
    /// communication stack APIs.
    fn new(context: ContextRef) -> Self;

    /// Notifies the service bundle about the start phase.
    ///
    /// Start phase allows service bundle to start loading the dynamic resources
    /// (sockets, files, etc) and initialize the SDV service discovery, RPC
    /// and data tunnel routines.
    ///
    /// Memory allocations and static data loading should be done as
    /// part of the new method.
    ///
    /// Warning: the communication availability is not implemented yet.
    /// The [`Self::on_start`] notifies about the service discovery and SDV
    /// communication channels availability.
    ///
    /// The on_start implementation shall not be blocking.
    /// [`Self::on_start`] and [`Self::on_stop`] functions are guaranteed to be called consecutively.
    fn on_start(&mut self);

    /// Notifies the service bundle about the stop phase.
    ///
    /// Indicates the service bundle preparation for shutdown or suspending
    /// to RAM or disk.
    ///
    /// Stop phase requires the service bundle to delete the dynamic resources
    /// (sockets, files, etc) and de-initialize the service discovery, RPC and data
    /// tunnel routines.
    ///
    /// The service bundle can cache dynamic data to improve startup time.
    /// However, the amount of data that can be cached shall be limited due to
    /// the possibility of the service bundle being suspended to disk.
    ///
    /// Note: Memory deallocation is preferred to be done as part of
    /// [std::ops::Drop] trait implementation.
    ///
    /// Warning: the communication unavailability is not implemented yet.
    /// The [`Self::on_stop`] notifies about the service discovery and SDV
    /// communication channels to become unavailable.
    ///
    /// The [`Self::on_stop`] implementation shall not be blocking.
    /// [`Self::on_start`] and [`Self::on_stop`] functions are guaranteed to be called consecutively.
    fn on_stop(&mut self);
}
