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

#include "service_callback_verifier.hpp"

#include <aidl/google/sdv/lifecycle/test/BnServiceCallbackVerifier.h>
#include <sdv/service_bundle.h>

#include <memory>

#include <sdv/context.hpp>

/**
 * Test implementation of the service bundle interface used in lifecycle manager integration test
 * suite.
 */
class TestServiceBundle : public android::sdv::service_bundle::ServiceBundle {
public:
    TestServiceBundle(sdv_comms::ctx::Context context);
    ~TestServiceBundle() = default;

    void onStart() override;

    void onStop() override;

private:
    std::shared_ptr<CallbackVerifier> service_callback_verifier;
    bool on_create_called = false;
    bool on_start_called = false;
    bool on_stop_called = false;
};
