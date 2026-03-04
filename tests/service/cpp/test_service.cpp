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
#include "test_service.hpp"

#include "service_callback_verifier.hpp"

#include <aidl/google/sdv/lifecycle/test/BnServiceCallbackVerifier.h>
#include <android/binder_manager.h>
#include <android/binder_process.h>
#include <sdv/logging.h>
#include <sdv/sb_macro.h>

#include <atomic>
#include <csignal>
#include <iostream>
#include <thread>

#include <sdv/context.hpp>

REGISTER_SERVICE_BUNDLE(TestServiceBundle);

static std::atomic<bool> sigterm_received(false);

void handle_sigterm(int /*signal*/) {
    // Signal handlers must be async-signal-safe to avoid deadlocks or undefined behavior.
    // Therefore, we only set an atomic flag here and perform the Binder notification in a
    // background thread.
    sigterm_received.store(true);
}

void watch_sigterm_received(std::shared_ptr<CallbackVerifier> verifier) {
    while (!sigterm_received.load()) {
        std::this_thread::sleep_for(std::chrono::milliseconds(10));
    }

    LOG(INFO) << "Background thread detected SIGTERM, notifying callback...";
    auto callback = verifier->getSigtermCallback();
    if (callback) {
        auto status = callback->onSigtermReceived();
        if (!status.isOk()) {
            LOG(ERROR) << "Failed to notify SIGTERM received: " << status.getDescription();
        } else {
            LOG(INFO) << "Successfully notified test of SIGTERM";
        }
    } else {
        LOG(ERROR) << "SIGTERM received but no callback was registered!";
    }
}

TestServiceBundle::TestServiceBundle(sdv_comms::ctx::Context context) :
      ServiceBundle(context),
      service_callback_verifier(ndk::SharedRefBase::make<CallbackVerifier>()) {
    ABinderProcess_startThreadPool();

    // Register SIGTERM handler
    std::signal(SIGTERM, handle_sigterm);

    // Watch for SIGTERM in a background thread and notify the test.
    std::thread(watch_sigterm_received, service_callback_verifier).detach();

    service_callback_verifier->setOnCreateCalled(true);

    auto descriptor =
            std::string(aidl::google::sdv::lifecycle::test::BnServiceCallbackVerifier::descriptor) +
            "/default";
    AServiceManager_addService(service_callback_verifier->asBinder().get(), descriptor.c_str());

    LOG(INFO) << "TestService::constructor";
}

void TestServiceBundle::onStart() {
    service_callback_verifier->setOnStartCalled(true);
    LOG(INFO) << "TestService::onStart";
}

void TestServiceBundle::onStop() {
    service_callback_verifier->setOnStopCalled(true);
    LOG(INFO) << "TestService::onStop";
}
