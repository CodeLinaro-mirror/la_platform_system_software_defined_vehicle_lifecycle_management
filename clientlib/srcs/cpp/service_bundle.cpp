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
#include "sdv/service_bundle.h"

#include "sdv/logging.h"

#include <iostream>

namespace android::sdv::service_bundle {

ServiceBundle::ServiceBundle([[maybe_unused]] sdv_comms::ctx::Context context) {
    LOG(VERBOSE) << "SDV Service bundle is created.";
}

ServiceBundle::~ServiceBundle() {
    LOG(VERBOSE) << "SDV Service bundle is destroyed.";
}

void ServiceBundle::onStart() {
    LOG(VERBOSE) << "onStart is not implemented";
}

void ServiceBundle::onStop() {
    LOG(VERBOSE) << "onStop is not implemented";
}

}  // namespace android::sdv::service_bundle
