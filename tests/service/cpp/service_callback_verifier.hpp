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

#include <aidl/google/sdv/lifecycle/test/BnServiceCallbackVerifier.h>
#include <aidl/google/sdv/lifecycle/test/ISigtermReceivedCallback.h>
#include <android/binder_manager.h>
#include <android/binder_process.h>

#include <memory>

/**
 * Callback verifier implements binder interface that allows lifecycle integration tests
 * to check whether onStart/onStop methods were called on the service bundle.
 */
class CallbackVerifier : public aidl::google::sdv::lifecycle::test::BnServiceCallbackVerifier {
public:
    ndk::ScopedAStatus onCreateCalled(bool* out) override;

    ndk::ScopedAStatus onStartCalled(bool* out) override;

    ndk::ScopedAStatus onStopCalled(bool* out) override;

    ndk::ScopedAStatus registerSigtermReceivedCallback(
            const std::shared_ptr<aidl::google::sdv::lifecycle::test::ISigtermReceivedCallback>&
                    in_callback) override;

    void setOnCreateCalled(bool value);

    void setOnStartCalled(bool value);

    void setOnStopCalled(bool value);

    std::shared_ptr<aidl::google::sdv::lifecycle::test::ISigtermReceivedCallback>
    getSigtermCallback();

private:
    bool on_create_called = false;
    bool on_start_called = false;
    bool on_stop_called = false;
    std::shared_ptr<aidl::google::sdv::lifecycle::test::ISigtermReceivedCallback> sigterm_callback;
};
