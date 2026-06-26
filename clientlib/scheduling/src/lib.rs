// Copyright (C) 2024-2025 The Android Open Source Project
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

//! The library provides the scheduling metadata to service bundle.
//! The library allows to read own scheduling metadata from apex and be propagated
//! to the service bundle library.

use anyhow::{Context, Result, ensure};
use protobuf::text_format::parse_from_str;
use std::path::PathBuf;

// Service Bundle FQIN.
use sdv_comms::id::ServiceFqin;
// A protobuf representation of the scheduling configuration file.
use sdv_service_bundles_scheduling_proto::sdv_service_bundles_scheduling::DeadlineSchedulingConfiguration;

// The path to the apex mounted folder.
const APEX_ROOT_PATH: &str = "/apex";

// Provide the SDV scheduling metadata for the service bundle with `service_fqin`.
/// In case of errors, provide anyhow::Result.
pub fn get_scheduling_configuration(
    service_fqin: &ServiceFqin,
) -> Result<DeadlineSchedulingConfiguration> {
    let metadata =
        sdv_service_bundle_metadata::get_current_apex_service_bundles_metadata(service_fqin)?;
    let relative_path = metadata
        .scheduling_config_path
        .as_ref()
        .context(format!("No scheduling configuration is provided for {service_fqin}"))?;
    get_scheduling_configuration_from_package(service_fqin.get_sdv_package_name(), relative_path)
}

/// Provide the SDV scheduling metadata from `package_name` and `relative_path`.
pub fn get_scheduling_configuration_from_package(
    package_name: &str,
    relative_path: &str,
) -> Result<DeadlineSchedulingConfiguration> {
    // Build an absolute path /apex/PACKAGE_NAME/config_path.
    let mut absolute_path = PathBuf::from(APEX_ROOT_PATH);
    absolute_path.push(package_name);
    absolute_path.push(relative_path);
    let configuration_text = std::fs::read_to_string(&absolute_path)
        .with_context(|| format!("Path {absolute_path:?} was not found."))?;
    let config_proto_message: DeadlineSchedulingConfiguration = parse_from_str(&configuration_text)
        .with_context(|| format!("Corrupted protobuf message in {absolute_path:?}."))?;
    ensure!(
        !config_proto_message.thread_scheduling_configuration.is_empty()
            || config_proto_message.scheduling_preset_name.is_some(),
        "Empty scheduling metadata"
    );
    Ok(config_proto_message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn test_get_scheduling_configuration_returns_error_on_non_existing_bundle_package_name() {
        let fqin = ServiceFqin::from_str(
            "vm:com.google.sdv.nonexisting.LifecycleRustDeadlineSchedServiceBundle/sample",
        )
        .unwrap();

        let config = get_scheduling_configuration(&fqin);
        assert!(config.is_err());
    }

    #[test]
    fn test_get_scheduling_configuration_returns_error_on_non_existing_bundle_name() {
        let fqin = ServiceFqin::from_str(
            "vm:com.android.sdv.sample.lifecycle\
            .NonExistingBundle/sample",
        )
        .unwrap();

        let config = get_scheduling_configuration(&fqin);
        assert!(config.is_err());
    }

    #[test]
    fn test_get_scheduling_configuration_returns_sched_config_on_correct_fqin() {
        let fqin = ServiceFqin::from_str(
            "vm:com.android.sdv.sample.lifecycle\
            .LifecycleRustDeadlineSchedServiceBundle/instance",
        )
        .unwrap();

        let config = get_scheduling_configuration(&fqin);
        assert!(config.is_ok());

        let thread_sched_config = config.unwrap().thread_scheduling_configuration;
        let thread_config = thread_sched_config.get("execution-thread");
        assert!(thread_config.is_some());

        let thread_config = thread_config.unwrap();

        assert_eq!(thread_config.policy, Some(6));
        assert_eq!(thread_config.runtime, Some(10000000));
        assert_eq!(thread_config.deadline, Some(30000000));
        assert_eq!(thread_config.period, Some(30000000));
    }

    #[test]
    fn test_get_scheduling_configuration_returns_affinity_config_on_correct_fqin() {
        let fqin = ServiceFqin::from_str(
            "vm:com.android.sdv.sample.lifecycle\
            .LifecycleRustAffinitySchedServiceBundle/instance",
        )
        .unwrap();

        let config = get_scheduling_configuration(&fqin);
        assert!(config.is_ok());

        let cpu_affinity_config = config.unwrap().thread_scheduling_configuration;
        let cpu_affinity_config = cpu_affinity_config.get("execution-thread");
        assert!(cpu_affinity_config.is_some());

        let cpu_affinity_config = cpu_affinity_config.unwrap();

        assert!(!cpu_affinity_config.cpu_affinity_ids.is_empty());
        assert_eq!(cpu_affinity_config.cpu_affinity_ids[0], 0);
        assert_eq!(cpu_affinity_config.cpu_affinity_ids[1], 1);
    }

    #[test]
    fn test_get_scheduling_configuration_with_preset() {
        let fqin = ServiceFqin::from_str(
            "vm:com.google.sdv.sample.qos_scheduling\
            .PerformanceTesterElevated/instance",
        )
        .unwrap();

        let config = get_scheduling_configuration(&fqin);
        assert!(config.is_ok());

        let config = config.unwrap();
        assert_eq!(config.scheduling_preset_name, Some("ELEVATED".to_string()));
    }

    #[test]
    fn test_parse_scheduling_configuration_with_flags() {
        let textproto = r#"
            scheduling_preset_name: "CUSTOM"
            thread_scheduling_configuration {
              key: "execution-thread"
              value {
                policy: 1
                priority: 10
                flags: 1  # SCHED_FLAG_RESET_ON_FORK (0x01)
              }
            }
        "#;
        let config: DeadlineSchedulingConfiguration = parse_from_str(textproto).unwrap();
        assert_eq!(config.scheduling_preset_name, Some("CUSTOM".to_string()));
        let thread_config = config.thread_scheduling_configuration.get("execution-thread").unwrap();
        assert_eq!(thread_config.policy, Some(1));
        assert_eq!(thread_config.priority, Some(10));
        assert_eq!(thread_config.flags, Some(1));
    }

    #[test]
    fn test_get_scheduling_configuration_with_flags() {
        let fqin = ServiceFqin::from_str(
            "vm:com.google.sdv.sample.qos_scheduling\
            .PerformanceTesterRealtime/instance",
        )
        .unwrap();

        let config = get_scheduling_configuration(&fqin);
        assert!(config.is_ok());

        let config = config.unwrap();
        assert_eq!(config.scheduling_preset_name, Some("CUSTOM".to_string()));

        let thread_sched_config = config.thread_scheduling_configuration;
        let thread_config = thread_sched_config.get("execution-thread");
        assert!(thread_config.is_some());

        let thread_config = thread_config.unwrap();
        assert_eq!(thread_config.policy, Some(1));
        assert_eq!(thread_config.priority, Some(50));
        assert_eq!(thread_config.flags, Some(1));
    }
}
