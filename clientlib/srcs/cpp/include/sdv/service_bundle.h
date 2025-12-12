// Copyright (C) 2023 The Android Open Source Project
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
#pragma once

#include <memory>
#include <string_view>

#include <sdv/context.hpp>

namespace android::sdv::service_bundle {

/**
 * Service bundle is a high-level abstraction for SDV application execution.
 * Service bundle provides the basic lifecycle notifications for starting and
 * stopping the dynamic activities.
 *
 * Error handling.
 *
 * Non critical errors that might occur inside service bundle methods are expected to be
 * handled gracefully by service bundle developers.
 * Throwing uncatched exceptions is strongly discouraged and leads
 * to service bundle process crashes.
 */
class ServiceBundle {
public:
    /**
     * Constructs Service bundle object.
     * Memory allocations and static data loading.
     *
     * The dynamic resources (sockets, files, etc) loading is strongly discouraged
     * in the derived class constructor due to the possible system Suspend-to-RAM.
     * The dynamic data can be loaded when ServiceBundle::onStart() is triggered.
     *
     * Context object is provided as a parameter that gives access to the
     * communication stack APIs.
     */
    ServiceBundle(sdv_comms::ctx::Context context);

    /**
     * Destructs service bundle.
     * Memory deallocations and static data releasing.
     *
     * The service bundle persistency is strongly discouraged in the derived class
     * destructor.
     * The service data can persist when ServiceBundle::onStop() is triggered.
     */
    virtual ~ServiceBundle();

    /**
     * Notifies the service bundle about the start phase.
     *
     * Start phase allows service bundle to start loading the dynamic resources
     * (sockets, files, etc) and initialize the SDV service discovery, RPC
     * and data tunnel routines.
     *
     * Warning: the communication availability is not implemented yet.
     * The onStart() notifies about the service discovery and SDV
     * communication channels availability.
     *
     * The onStart implementation shall not be blocking.
     * OnStart and onStop functions are guaranteed to be called consecutively.
     */
    virtual void onStart() = 0;

    /**
     * Notifies the service bundle about the stop phase.
     *
     * Indicates the service bundle preparation for shutdown or suspending
     * to RAM or disk.
     *
     * Stop phase requires the service bundle to delete the dynamic resources
     * (sockets, files, etc) and de-initialize the service discovery, RPC and data
     * tunnel routines.
     * The service bundle can cache dynamic data to improve startup time.
     * However, the amount of data that can be cached shall be limited due to
     * the possibility of the service being suspended to disk.
     *
     * Warning: the communication unavailability is not implemented yet.
     * The onStop() notifies about the service discovery and SDV
     * communication channels to become unavailable.
     *
     * The onStop implementation shall not be blocking.
     * OnStart and onStop functions are guaranteed to be called consecutively.
     */
    virtual void onStop() = 0;

private:
    // Delete copy/move constructors to guaranty that service bundle is not copied
    ServiceBundle(ServiceBundle&) = delete;
    ServiceBundle(ServiceBundle&&) = delete;
    ServiceBundle& operator=(ServiceBundle&) = delete;
    ServiceBundle& operator=(ServiceBundle&&) = delete;
};
}  // namespace android::sdv::service_bundle
