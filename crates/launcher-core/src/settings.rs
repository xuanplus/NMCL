//! 全局设置 launcher.json：下载网络、默认 Java/JVM、外观与启动后行为。

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, Result};

/// 默认下载源。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadSource {
    #[default]
    Bmclapi,
    Official,
}

/// 主题。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    Light,
    Dark,
    HighContrast,
}

/// 启动游戏后启动器行为。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AfterLaunch {
    #[default]
    Keep,
    ShowLogs,
    Minimize,
}

/// launcher.json 内容；所有字段有默认值，缺字段可向前兼容。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct GlobalSettings {
    pub download_source: DownloadSource,
    pub max_concurrent: usize,
    pub timeout_secs: u64,
    pub retries: u32,
    pub java_path: Option<PathBuf>,
    pub min_mem_mb: u32,
    pub max_mem_mb: u32,
    pub jvm_args: Vec<String>,
    pub theme: ThemeMode,
    pub after_launch: AfterLaunch,
}

impl Default for GlobalSettings {
    fn default() -> Self {
        Self {
            download_source: DownloadSource::Bmclapi,
            max_concurrent: 16,
            timeout_secs: 60,
            retries: 3,
            java_path: None,
            min_mem_mb: 512,
            max_mem_mb: 4096,
            jvm_args: Vec::new(),
            theme: ThemeMode::Light,
            after_launch: AfterLaunch::Keep,
        }
    }
}

impl GlobalSettings {
    /// 修正越界值；max 不得小于 min。
    pub fn normalize(&mut self) {
        self.max_concurrent = self.max_concurrent.clamp(4, 64);
        self.timeout_secs = self.timeout_secs.clamp(10, 600);
        self.retries = self.retries.min(10);
        self.min_mem_mb = self.min_mem_mb.clamp(256, 65536);
        self.max_mem_mb = self.max_mem_mb.clamp(512, 131072);
        if self.max_mem_mb < self.min_mem_mb {
            self.max_mem_mb = self.min_mem_mb;
        }
        self.jvm_args.retain(|arg| !arg.trim().is_empty());
    }

    pub fn path(root: &Path) -> PathBuf {
        root.join("launcher.json")
    }

    /// 读取配置；缺失时返回默认值，损坏时返回错误由上层决定是否回退。
    pub fn load(root: &Path) -> Result<Self> {
        let path = Self::path(root);
        if !path.exists() {
            return Ok(Self::default());
        }
        let bytes = fs::read(&path).map_err(|error| CoreError::io(&path, error))?;
        let mut settings: Self = serde_json::from_slice(&bytes).map_err(|error| {
            CoreError::invalid_metadata(format!("解析 launcher.json 失败：{error}"))
        })?;
        settings.normalize();
        Ok(settings)
    }

    pub fn save(&self, root: &Path) -> Result<()> {
        let path = Self::path(root);
        let mut settings = self.clone();
        settings.normalize();
        let bytes = serde_json::to_vec_pretty(&settings)
            .map_err(|error| CoreError::json("launcher.json", error))?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| CoreError::io(parent, error))?;
        }
        let temp = path.with_extension("json.tmp");
        fs::write(&temp, bytes).map_err(|error| CoreError::io(&temp, error))?;
        fs::rename(&temp, &path).map_err(|error| CoreError::io(&path, error))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_and_round_trip() {
        let temp = tempfile::tempdir().expect("临时目录");
        let settings = GlobalSettings {
            max_concurrent: 200,
            timeout_secs: 3,
            max_mem_mb: 128,
            ..GlobalSettings::default()
        };
        settings.save(temp.path()).expect("保存");
        let loaded = GlobalSettings::load(temp.path()).expect("加载");
        assert_eq!(loaded.max_concurrent, 64);
        assert_eq!(loaded.timeout_secs, 10);
        assert!(loaded.max_mem_mb >= loaded.min_mem_mb);
        assert_eq!(loaded.theme, ThemeMode::Light);
    }

    #[test]
    fn missing_fields_use_defaults() {
        let temp = tempfile::tempdir().expect("临时目录");
        fs::write(
            GlobalSettings::path(temp.path()),
            br#"{"theme":"dark","retries":99}"#,
        )
        .expect("写入");
        let loaded = GlobalSettings::load(temp.path()).expect("加载");
        assert_eq!(loaded.theme, ThemeMode::Dark);
        assert_eq!(loaded.retries, 10);
        assert_eq!(loaded.download_source, DownloadSource::Bmclapi);
    }
}
