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
//! This module initializes logger for a specific Context.

use super::_ContextRef;

use sdv_comms::id::ServiceFqin;
use sdv_service_bundles_manifest::sdv_service_bundles_manifest::SdvServiceBundleManifestEntry;

use std::borrow::Cow;

/// Initializes logger based on the log tag specified in Service Bundle metadata.
/// If the log tag is not provided by user, log tag will be derived from the FQIN
/// retrieved from the context.
pub fn init_logger(ctx: &_ContextRef) {
    init_logger_impl(
        &ctx.get_self_fqin(),
        &sdv_service_bundle_metadata::get_current_apex_service_bundles_metadata,
        &sdv_log::init_logger_permissive,
    )
}

/// Internal implementation of `init_logger` to allow for testing with mock dependencies.
fn init_logger_impl(
    fqin: &ServiceFqin,
    get_metadata: &dyn Fn(&ServiceFqin) -> anyhow::Result<SdvServiceBundleManifestEntry>,
    init_logger: &dyn Fn(&str) -> sdv_status_rs::SdvResult<()>,
) {
    let service_metadata = get_metadata(fqin);

    let tag = service_metadata
        .as_ref()
        .ok()
        .and_then(|metadata| metadata.log_tag.as_ref())
        .map(Cow::Borrowed)
        .unwrap_or_else(|| {
            let fqin_string = fqin.to_string();
            let fqin_without_vm = fqin_string
                .split_once(':')
                .map_or(fqin_string.as_str(), |(_prefix, suffix)| suffix);
            Cow::Owned(fqin_without_vm.to_string())
        });

    if let Err(e) = init_logger(tag.as_ref()) {
        eprintln!("Warning: Failed to initialize logger for Service Bundle '{fqin:?}': {e}",);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdv_service_bundles_manifest::sdv_service_bundles_manifest::SdvServiceBundleManifestEntry;
    use sdv_status_rs::{SdvStatus, SdvStatusCode};
    use std::cell::RefCell;
    use std::str::FromStr;

    #[test]
    fn test_init_logger_with_log_tag_from_metadata() {
        let fqin = ServiceFqin::from_str("vm:com.package.TestService/instance").unwrap();
        let expected_tag = "test_tag";
        let captured_tag = RefCell::new(String::new());
        let init_logger = |tag: &str| {
            *captured_tag.borrow_mut() = tag.to_string();
            Ok(())
        };
        let get_metadata = |input_fqin: &ServiceFqin| {
            Ok(SdvServiceBundleManifestEntry {
                log_tag: if input_fqin == &fqin { Some(expected_tag.to_string()) } else { None },
                ..Default::default()
            })
        };

        init_logger_impl(&fqin, &get_metadata, &init_logger);

        assert_eq!(*captured_tag.borrow(), expected_tag);
    }

    #[test]
    fn test_init_logger_with_tag_from_fqin_when_metadata_has_error() {
        let fqin = ServiceFqin::from_str("vm:com.package.TestService/instance").unwrap();
        let expected_tag = "com.package.TestService/instance";
        let captured_tag = RefCell::new(String::new());
        let init_logger = |tag: &str| {
            *captured_tag.borrow_mut() = tag.to_string();
            Ok(())
        };
        let get_metadata = |_fqin: &ServiceFqin| {
            anyhow::bail!("Failed to get metadata");
        };

        init_logger_impl(&fqin, &get_metadata, &init_logger);

        assert_eq!(*captured_tag.borrow(), expected_tag);
    }

    #[test]
    fn test_init_logger_with_tag_from_fqin_when_metadata_has_no_tag() {
        let fqin = ServiceFqin::from_str("vm:com.package.TestService/instance").unwrap();
        let expected_tag = "com.package.TestService/instance";
        let captured_tag = RefCell::new(String::new());
        let init_logger = |tag: &str| {
            *captured_tag.borrow_mut() = tag.to_string();
            Ok(())
        };
        let get_metadata = |_fqin: &ServiceFqin| {
            Ok(SdvServiceBundleManifestEntry { log_tag: None, ..Default::default() })
        };

        init_logger_impl(&fqin, &get_metadata, &init_logger);

        assert_eq!(*captured_tag.borrow(), expected_tag);
    }

    #[test]
    fn test_init_logger_failure_is_handled() {
        let fqin = ServiceFqin::from_str("vm:com.package.TestService/instance").unwrap();
        let get_metadata = |_fqin: &ServiceFqin| {
            Ok(SdvServiceBundleManifestEntry {
                log_tag: Some("SomeTag".to_string()),
                ..Default::default()
            })
        };
        let init_logger = |_tag: &str| Err(SdvStatus::new(SdvStatusCode::Internal));

        init_logger_impl(&fqin, &get_metadata, &init_logger);
    }
}
