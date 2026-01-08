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

#include <iostream>

#include <sdv/context.hpp>

REGISTER_SERVICE_BUNDLE(TestServiceBundle);

TestServiceBundle::TestServiceBundle(sdv_comms::ctx::Context context) :
      ServiceBundle(context),
      service_callback_verifier(ndk::SharedRefBase::make<CallbackVerifier>()) {
    ABinderProcess_startThreadPool();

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
