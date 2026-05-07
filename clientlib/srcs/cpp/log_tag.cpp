// Copyright (C) 2025 The Android Open Source Project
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

#include "sdv/log_tag.h"

#include <sdv/logging.h>

#include <service_metadata_provider.h>

namespace android::sdv::service_bundle::log_tag {
std::string GetLogTag(ASDV_Context* context) {
    auto ctx = sdv_comms::ctx::Context::Create(context);
    if (!ctx.has_value()) {
        LOG(WARNING) << "Failed to create context, initializing logging without tag.";
        return "";
    }

    auto fqin = ctx.value().GetSelfFqin();
    if (!fqin.has_value()) {
        LOG(WARNING) << "Failed to get FQIN, initializing logging without tag.";
        return "";
    }

    /* Initializes logging with custom tag configured in metadata. */
    auto service_metadata = android::sdv::GetServiceBundleMetadata(fqin.value());
    if (service_metadata.has_value() && service_metadata.value().has_log_tag()) {
        return service_metadata.value().log_tag();
    }

    /* Initializes logging with FQIN-derived tag. */
    auto fqin_str = fqin.value().ToString();
    std::string fqin_without_vm;
    size_t colon_pos = fqin_str.find(':');
    if (colon_pos != std::string::npos) {
        return fqin_str.substr(colon_pos + 1);
    }
    return fqin_str;
}
}  // namespace android::sdv::service_bundle::log_tag
