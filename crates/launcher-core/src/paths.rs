//! 数据目录布局。
//!
//! 默认采用便携模式：所有数据放在可执行文件同级的 data 目录，方便整体拷贝、调试与
//! 多版本共存；也可显式切换到系统标准目录（directories crate）。
//! 无论哪种模式，都可以用环境变量 NMCL_DATA_ROOT 覆盖根目录（测试与绿色版常用）。

use std::path::{Path, PathBuf};

use crate::error::{CoreError, Result};

/// 数据根目录下使用的应用目录名。
pub const APP_DIR_NAME: &str = "nmcl";

/// 覆盖数据根目录的环境变量。
pub const DATA_ROOT_ENV: &str = "NMCL_DATA_ROOT";

/// 启动器运行期用到的全部数据路径。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorePaths {
    data_root: PathBuf,
}

impl CorePaths {
    /// 用显式目录构造。
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            data_root: root.into(),
        }
    }

    /// 便携模式：优先 NMCL_DATA_ROOT，否则使用可执行文件同级的 data 目录。
    pub fn portable() -> Result<Self> {
        if let Some(root) = env_data_root() {
            return Ok(Self::new(root));
        }

        let executable =
            std::env::current_exe().map_err(|error| CoreError::io("<current_exe>", error))?;
        let directory = executable.parent().ok_or_else(|| {
            CoreError::unsupported_platform("无法确定可执行文件所在目录，可设置 NMCL_DATA_ROOT")
        })?;
        Ok(Self::new(directory.join("data")))
    }

    /// 系统标准目录：directories 定位的 data_dir，例如 Windows 的 AppData；
    /// 仍允许 NMCL_DATA_ROOT 覆盖。
    pub fn system() -> Result<Self> {
        if let Some(root) = env_data_root() {
            return Ok(Self::new(root));
        }

        let directories = directories::ProjectDirs::from("dev", APP_DIR_NAME, APP_DIR_NAME)
            .ok_or_else(|| CoreError::unsupported_platform("无法定位系统数据目录"))?;
        Ok(Self::new(directories.data_dir().to_path_buf()))
    }

    /// 默认布局（便携模式）。
    pub fn default_layout() -> Result<Self> {
        Self::portable()
    }

    /// 数据根目录。
    pub fn root(&self) -> &Path {
        &self.data_root
    }

    /// 在根目录下拼接相对路径。
    pub fn join(&self, relative: impl AsRef<Path>) -> PathBuf {
        self.data_root.join(relative)
    }

    /// 实例目录。
    pub fn instances_dir(&self) -> PathBuf {
        self.data_root.join("instances")
    }

    /// 版本 JSON 与客户端 jar。
    pub fn versions_dir(&self) -> PathBuf {
        self.data_root.join("versions")
    }

    /// 共享库目录。
    pub fn libraries_dir(&self) -> PathBuf {
        self.data_root.join("libraries")
    }

    /// 资源索引与对象目录。
    pub fn assets_dir(&self) -> PathBuf {
        self.data_root.join("assets")
    }

    /// 本地隔离的 Java 运行时。
    pub fn java_dir(&self) -> PathBuf {
        self.data_root.join("java")
    }

    /// 版本清单缓存。
    pub fn meta_dir(&self) -> PathBuf {
        self.data_root.join("meta")
    }

    /// 通用缓存（下载中的临时文件等）。
    pub fn cache_dir(&self) -> PathBuf {
        self.data_root.join("cache")
    }

    /// 启动器自身日志。
    pub fn logs_dir(&self) -> PathBuf {
        self.data_root.join("logs")
    }

    /// 创建全部一级目录；已存在时幂等。
    pub fn ensure(&self) -> Result<()> {
        for directory in [
            self.data_root.clone(),
            self.instances_dir(),
            self.versions_dir(),
            self.libraries_dir(),
            self.assets_dir(),
            self.java_dir(),
            self.meta_dir(),
            self.cache_dir(),
            self.logs_dir(),
        ] {
            std::fs::create_dir_all(&directory)
                .map_err(|error| CoreError::io(&directory, error))?;
        }
        Ok(())
    }
}

impl From<PathBuf> for CorePaths {
    fn from(root: PathBuf) -> Self {
        Self::new(root)
    }
}

impl From<&Path> for CorePaths {
    fn from(root: &Path) -> Self {
        Self::new(root)
    }
}

fn env_data_root() -> Option<PathBuf> {
    let value = std::env::var_os(DATA_ROOT_ENV)?;
    if value.is_empty() {
        None
    } else {
        Some(PathBuf::from(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn explicit_root_layout() {
        let temp = tempdir().expect("临时目录");
        let paths = CorePaths::new(temp.path());

        assert_eq!(paths.root(), temp.path());
        assert_eq!(paths.instances_dir(), temp.path().join("instances"));
        assert_eq!(paths.libraries_dir(), temp.path().join("libraries"));
        assert_eq!(paths.assets_dir(), temp.path().join("assets"));
        assert_eq!(paths.versions_dir(), temp.path().join("versions"));
        assert_eq!(paths.java_dir(), temp.path().join("java"));
        assert_eq!(paths.meta_dir(), temp.path().join("meta"));
        assert_eq!(paths.cache_dir(), temp.path().join("cache"));
        assert_eq!(paths.logs_dir(), temp.path().join("logs"));
    }

    #[test]
    fn ensure_creates_directories_idempotently() {
        let temp = tempdir().expect("临时目录");
        let paths = CorePaths::new(temp.path().join("data"));

        paths.ensure().expect("首次创建应成功");
        paths.ensure().expect("重复创建应幂等");

        for directory in [
            paths.instances_dir(),
            paths.libraries_dir(),
            paths.assets_dir(),
            paths.versions_dir(),
            paths.java_dir(),
            paths.meta_dir(),
            paths.cache_dir(),
            paths.logs_dir(),
        ] {
            assert!(directory.is_dir(), "目录应存在：{}", directory.display());
        }
    }

    #[test]
    fn join_resolves_relative_paths() {
        let temp = tempdir().expect("临时目录");
        let paths = CorePaths::new(temp.path());
        assert_eq!(
            paths.join("instances/demo"),
            temp.path().join("instances/demo")
        );
    }

    #[test]
    fn from_path_conversion() {
        let paths = CorePaths::from(PathBuf::from("C:/nmcl/data"));
        assert_eq!(paths.root(), Path::new("C:/nmcl/data"));
    }
}
