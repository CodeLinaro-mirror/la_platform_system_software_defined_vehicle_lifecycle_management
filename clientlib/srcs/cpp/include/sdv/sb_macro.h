// Copyright (C) 2024 The Android Open Source Project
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

#include "log_tag.h"
#include "sb_api.h"

#include <memory>

#include <sdv/context.hpp>

/// Registers service bundle to receive lifecycle events.
///
/// Passed SERVICE_BUNDLE_CLASS_NAME parameter must be the child of
/// android::sdv::service_bundle::ServiceBundle class.
///
/// Example usage:
/// register_service_bundle!(MyServiceBundle);
///
/// where MyServiceBundle is the class that implements
/// [`android::sdv::service_bundle::ServiceBundle`] interface.
///
/// Macro exposes a set of C functions to be called dynamically
/// when service bundle dynamic library is loaded.
#define REGISTER_SERVICE_BUNDLE(SERVICE_BUNDLE_CLASS_NAME)                     \
    struct ASDV_ServiceBundle {                                                \
        std::unique_ptr<SERVICE_BUNDLE_CLASS_NAME> service_bundle_uptr;        \
        ASDV_ServiceBundle(ASDV_Context* context) :                            \
              service_bundle_uptr(std::make_unique<SERVICE_BUNDLE_CLASS_NAME>( \
                      sdv_comms::ctx::Context(context))) {}                    \
    };                                                                         \
                                                                               \
    ASDV_ServiceBundle* ASDV_ServiceBundle_create(ASDV_Context* context) {     \
        android::sdv::InitLoggingWithTag(                                      \
                android::sdv::service_bundle::log_tag::GetLogTag(context));    \
        return new ASDV_ServiceBundle(context);                                \
    }                                                                          \
                                                                               \
    void ASDV_ServiceBundle_start(ASDV_ServiceBundle* service_bundle) {        \
        if (service_bundle != nullptr) {                                       \
            service_bundle->service_bundle_uptr->onStart();                    \
        }                                                                      \
    }                                                                          \
                                                                               \
    void ASDV_ServiceBundle_stop(ASDV_ServiceBundle* service_bundle) {         \
        if (service_bundle != nullptr) {                                       \
            service_bundle->service_bundle_uptr->onStop();                     \
        }                                                                      \
    }                                                                          \
                                                                               \
    void ASDV_ServiceBundle_destroy(ASDV_ServiceBundle* service_bundle) {      \
        if (service_bundle != nullptr) {                                       \
            delete service_bundle;                                             \
        }                                                                      \
    }
