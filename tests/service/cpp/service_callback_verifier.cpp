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

#include "service_callback_verifier.hpp"

void CallbackVerifier::setOnCreateCalled(bool value) {
    on_create_called = value;
}

void CallbackVerifier::setOnStartCalled(bool value) {
    on_start_called = value;
}

void CallbackVerifier::setOnStopCalled(bool value) {
    on_stop_called = value;
}

ndk::ScopedAStatus CallbackVerifier::onCreateCalled(bool* out) {
    *out = on_create_called;
    return ndk::ScopedAStatus::ok();
}

ndk::ScopedAStatus CallbackVerifier::onStartCalled(bool* out) {
    *out = on_start_called;
    return ndk::ScopedAStatus::ok();
}

ndk::ScopedAStatus CallbackVerifier::onStopCalled(bool* out) {
    *out = on_stop_called;
    return ndk::ScopedAStatus::ok();
}

ndk::ScopedAStatus CallbackVerifier::registerSigtermReceivedCallback(
        const std::shared_ptr<aidl::google::sdv::lifecycle::test::ISigtermReceivedCallback>&
                in_callback) {
    sigterm_callback = in_callback;
    return ndk::ScopedAStatus::ok();
}

std::shared_ptr<aidl::google::sdv::lifecycle::test::ISigtermReceivedCallback>
CallbackVerifier::getSigtermCallback() {
    return sigterm_callback;
}
