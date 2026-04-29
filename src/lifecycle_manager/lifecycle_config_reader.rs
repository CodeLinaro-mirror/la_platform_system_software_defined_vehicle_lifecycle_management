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
use std::path::PathBuf;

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
}
