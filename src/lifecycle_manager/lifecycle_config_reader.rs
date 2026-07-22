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

use sdv_service_bundles_scheduling_proto::sdv_service_bundles_scheduling::{
    SchedulingPreset, SchedulingPresets,
};
use sdv_status_rs::{SdvStatus, SdvStatusCode};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const LIFECYCLE_CONFIG_PATH_PROP: &str = "ro.boot.sdv.lifecycle.config_path";
const DEFAULT_LIFECYCLE_CONFIG_FILE_PATH: &str = "/system/etc/lifecycle_config.textproto";
const ALLOWED_PREFIXES: &[&str] = &["/system/etc/", "/vendor/etc/", "/product/etc/"];

/// Reads the lifecycle config path from the system property.
/// If the property is set, it validates that the path is absolute and has the correct prefix
/// in canonical form. Otherwise, it returns the default path.
pub fn read_lifecycle_config_path() -> Result<PathBuf, SdvStatus> {
    match rustutils::android::system_properties::read(LIFECYCLE_CONFIG_PATH_PROP) {
        Ok(Some(path_str)) if !path_str.is_empty() => {
            log::info!("Lifecycle config property '{LIFECYCLE_CONFIG_PATH_PROP}' is '{path_str}'");
            let path = PathBuf::from(&path_str);
            verify_path_is_valid(&path)?;
            Ok(path)
        }
        Ok(_) => {
            log::warn!("'{LIFECYCLE_CONFIG_PATH_PROP}' property is empty. Using default path.");
            Ok(PathBuf::from(DEFAULT_LIFECYCLE_CONFIG_FILE_PATH))
        }
        Err(e) => Err(SdvStatus::with_cause_and_message(
            SdvStatusCode::FailedPrecondition,
            e,
            format!("Error reading lifecycle config property '{LIFECYCLE_CONFIG_PATH_PROP}'"),
        )),
    }
}

fn verify_path_is_valid(path: &Path) -> Result<(), SdvStatus> {
    let mut last_err = None;
    for prefix in ALLOWED_PREFIXES {
        match verify_path_has_prefix(path, Path::new(prefix)) {
            Ok(()) => return Ok(()),
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err.unwrap_or_else(|| {
        SdvStatus::with_message(
            SdvStatusCode::InvalidArgument,
            format!("Path {} does not match any allowed prefix", path.display()),
        )
    }))
}

fn verify_path_has_prefix(path: &Path, allowed_prefix: &Path) -> Result<(), SdvStatus> {
    // Canonicalize the allowed prefix to resolve any symlinks (e.g., /product -> /system/product)
    // so that we can accurately compare it with the canonicalized input path.
    let canonical_prefix = std::fs::canonicalize(allowed_prefix).map_err(|e| {
        SdvStatus::with_cause_and_message(
            SdvStatusCode::FailedPrecondition,
            e,
            format!("Failed to canonicalize allowed prefix {}", allowed_prefix.display()),
        )
    })?;

    let canonical_path = std::fs::canonicalize(path).map_err(|e| {
        SdvStatus::with_cause_and_message(
            SdvStatusCode::InvalidArgument,
            e,
            format!("Failed to canonicalize path {}", path.display()),
        )
    })?;

    // Prevent directory traversal (e.g. /product/etc/../../data/config.textproto)
    // by ensuring the canonicalized path starts with the canonicalized allowed prefix.
    if canonical_path.starts_with(&canonical_prefix) {
        Ok(())
    } else {
        Err(SdvStatus::with_message(
            SdvStatusCode::InvalidArgument,
            format!(
                "Path {} (canonical: {}) does not start with allowed prefix {} (canonical: {})",
                path.display(),
                canonical_path.display(),
                allowed_prefix.display(),
                canonical_prefix.display()
            ),
        ))
    }
}

/// Represents the parsed lifecycle configuration.
#[derive(Debug)]
pub struct LifecycleConfig {
    pub scheduling_presets: HashMap<String, SchedulingPreset>,
}

/// Parser for lifecycle configuration file.
pub struct LifecycleConfigFileParser {
    config_file_path: PathBuf,
}

impl LifecycleConfigFileParser {
    pub fn new(config_file_path: PathBuf) -> Self {
        LifecycleConfigFileParser { config_file_path }
    }

    /// Parses the lifecycle configuration file.
    /// If the configuration file doesn't exist, an empty configuration is returned.
    pub fn parse(&self) -> Result<LifecycleConfig, SdvStatus> {
        if !self.config_file_path.exists() {
            return Ok(LifecycleConfig { scheduling_presets: HashMap::new() });
        }

        let config_text = std::fs::read_to_string(&self.config_file_path).map_err(|e| {
            SdvStatus::with_cause_and_message(
                SdvStatusCode::Internal,
                e,
                "Failed to read lifecycle config file",
            )
        })?;

        let config_proto: SchedulingPresets = protobuf::text_format::parse_from_str(&config_text)
            .map_err(|e| {
            SdvStatus::with_cause_and_message(
                SdvStatusCode::Internal,
                e,
                "Failed to parse lifecycle config file",
            )
        })?;

        let scheduling_presets = config_proto
            .scheduling_presets
            .into_iter()
            .map(|preset| (preset.name.clone(), preset))
            .collect();

        Ok(LifecycleConfig { scheduling_presets })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::Write;
    use tempfile::tempdir;

    #[test]
    fn test_parse_valid_config() {
        let dir = tempdir().unwrap();
        let config_path = dir.path().join("lifecycle_config.textproto");
        let mut file = File::create(&config_path).unwrap();
        writeln!(
            file,
            r#"
            scheduling_presets {{
                name: "NORMAL"
                thread_scheduling_configuration {{ nice_value: 0 }}
            }}
            scheduling_presets {{
                name: "ELEVATED"
                thread_scheduling_configuration {{ nice_value: -10 }}
            }}
        "#
        )
        .unwrap();

        let parser = LifecycleConfigFileParser::new(config_path);
        let config = parser.parse().unwrap();

        assert_eq!(config.scheduling_presets.len(), 2);
        assert_eq!(
            config
                .scheduling_presets
                .get("NORMAL")
                .unwrap()
                .thread_scheduling_configuration
                .nice_value,
            Some(0)
        );
        assert_eq!(
            config
                .scheduling_presets
                .get("ELEVATED")
                .unwrap()
                .thread_scheduling_configuration
                .nice_value,
            Some(-10)
        );
    }

    #[test]
    fn test_parse_config_with_rlimits() {
        let dir = tempdir().unwrap();
        let config_path = dir.path().join("lifecycle_config_rlimits.textproto");
        let mut file = File::create(&config_path).unwrap();
        writeln!(
            file,
            r#"
            scheduling_presets {{
                name: "CUSTOM"
                thread_scheduling_configuration {{ nice_value: -20 }}
                is_privileged: true
                rlimit_rtprio: 10
                rlimit_rttime: 50000
                rlimit_nice: 40
                rlimit_nproc: 500
            }}
        "#
        )
        .unwrap();

        let parser = LifecycleConfigFileParser::new(config_path);
        let config = parser.parse().unwrap();

        assert_eq!(config.scheduling_presets.len(), 1);
        let preset = config.scheduling_presets.get("CUSTOM").unwrap();
        assert_eq!(preset.is_privileged, Some(true));
        assert_eq!(preset.rlimit_rtprio, Some(10));
        assert_eq!(preset.rlimit_rttime, Some(50000));
        assert_eq!(preset.rlimit_nice, Some(40));
        assert_eq!(preset.rlimit_nproc, Some(500));
    }

    #[test]
    fn test_parse_missing_config() {
        let parser = LifecycleConfigFileParser::new(PathBuf::from("/non/existent/path"));
        let config = parser.parse().unwrap();
        assert!(config.scheduling_presets.is_empty());
    }

    #[test]
    fn test_parse_corrupted_config() {
        let dir = tempdir().unwrap();
        let config_path = dir.path().join("corrupted_config.textproto");
        let mut file = File::create(&config_path).unwrap();
        writeln!(file, "invalid_proto_content").unwrap();

        let parser = LifecycleConfigFileParser::new(config_path);
        let result = parser.parse();

        assert!(result.is_err());
        assert_eq!(result.unwrap_err().status_code(), SdvStatusCode::Internal);
    }

    #[test]
    fn test_verify_path_has_prefix() {
        let dir = tempdir().unwrap();
        let allowed_dir = dir.path().join("allowed");
        std::fs::create_dir(&allowed_dir).unwrap();

        let allowed_path = allowed_dir.join("config.textproto");
        File::create(&allowed_path).unwrap();

        // Valid path
        assert!(verify_path_has_prefix(&allowed_path, &allowed_dir).is_ok());

        // Path outside allowed dir
        let outside_path = dir.path().join("outside.textproto");
        File::create(&outside_path).unwrap();
        assert!(verify_path_has_prefix(&outside_path, &allowed_dir).is_err());

        // Path with .. trying to escape
        let escape_path = allowed_dir.join("../outside.textproto");
        assert!(verify_path_has_prefix(&escape_path, &allowed_dir).is_err());

        // Non-existent path
        let non_existent = allowed_dir.join("non_existent.textproto");
        assert!(verify_path_has_prefix(&non_existent, &allowed_dir).is_err());
    }

    #[test]
    fn test_default_lifecycle_config_valid() {
        let config_path =
            read_lifecycle_config_path().expect("Failed to read lifecycle config path");
        let parser = LifecycleConfigFileParser::new(config_path);
        let config = parser.parse().expect("Failed to parse default lifecycle config file");

        let normal_preset = config
            .scheduling_presets
            .get("NORMAL")
            .expect("Missing NORMAL preset in default lifecycle_config.textproto");
        assert_eq!(
            normal_preset.thread_scheduling_configuration.as_ref().and_then(|c| c.nice_value),
            Some(0)
        );
        assert_eq!(normal_preset.rlimit_nice, Some(20));

        let elevated_preset = config
            .scheduling_presets
            .get("ELEVATED")
            .expect("Missing ELEVATED preset in default lifecycle_config.textproto");
        assert_eq!(
            elevated_preset.thread_scheduling_configuration.as_ref().and_then(|c| c.nice_value),
            Some(-10)
        );
        assert_eq!(elevated_preset.rlimit_nice, Some(30));

        let idle_preset = config
            .scheduling_presets
            .get("IDLE")
            .expect("Missing IDLE preset in default lifecycle_config.textproto");
        assert_eq!(
            idle_preset.thread_scheduling_configuration.as_ref().and_then(|c| c.nice_value),
            Some(19)
        );
        assert_eq!(idle_preset.rlimit_nice, Some(1));

        let custom_preset = config
            .scheduling_presets
            .get("CUSTOM")
            .expect("Missing CUSTOM preset in default lifecycle_config.textproto");
        assert_eq!(
            custom_preset.thread_scheduling_configuration.as_ref().and_then(|c| c.nice_value),
            Some(-20)
        );
        assert_eq!(custom_preset.is_privileged, Some(true));
        assert_eq!(custom_preset.rlimit_rttime, Some(1000000));
        assert_eq!(custom_preset.rlimit_nproc, Some(500));
    }
}
