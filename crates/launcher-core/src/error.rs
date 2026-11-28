//! 统一的错误类型与 Result 别名。
//!
//! 设计原则：
//! - 所有失败都携带上下文（路径、字段名、配置键），便于 UI 状态栏直接展示；
//! - 不使用任何 unwrap / expect 处理外部输入；
//! - 保留 serde_json 与 std::io 的 source，方便上层记录链式错误。

use std::path::{Path, PathBuf};

use thiserror::Error;

/// 核心领域层的统一 Result 别名。
pub type Result<T, E = CoreError> = std::result::Result<T, E>;

/// 核心领域层可能返回的全部错误。
#[derive(Debug, Error)]
pub enum CoreError {
    /// 文件系统操作失败，附带具体路径。
    #[error("I/O 错误（{path}）：{source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    /// JSON 解析失败，附带数据来源说明。
    #[error("JSON 解析失败（{context}）：{source}")]
    Json {
        context: String,
        #[source]
        source: serde_json::Error,
    },

    /// 实例目录存在但内容不合法。
    #[error("实例目录无效（{path}）：{reason}")]
    InvalidInstance { path: PathBuf, reason: String },

    /// 指定的目录不是实例（缺少 instance.cfg）。
    #[error("未找到实例：{path}")]
    InstanceNotFound { path: PathBuf },

    /// 版本元数据（Mojang / 第三方加载器）字段不合法。
    #[error("元数据无效：{0}")]
    InvalidMetadata(String),

    /// 配置文件字段不合法。
    #[error("配置无效（{context}）：{message}")]
    InvalidConfig { context: String, message: String },

    /// 解析上游数据时缺少必需字段。
    #[error("缺少必需字段 {field}（{context}）")]
    MissingField {
        field: &'static str,
        context: &'static str,
    },

    /// 当前平台无法完成某项操作。
    #[error("当前平台不受支持：{0}")]
    UnsupportedPlatform(String),

    /// 启动参数中存在无法填值的占位符。
    #[error("启动参数缺少占位符取值：{0}")]
    MissingPlaceholders(String),
}

impl CoreError {
    /// 构造带路径的 I/O 错误。
    pub fn io(path: impl AsRef<Path>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.as_ref().to_path_buf(),
            source,
        }
    }

    /// 构造带来源说明的 JSON 错误。
    pub fn json(context: impl Into<String>, source: serde_json::Error) -> Self {
        Self::Json {
            context: context.into(),
            source,
        }
    }

    /// 构造实例目录错误。
    pub fn invalid_instance(path: impl AsRef<Path>, reason: impl Into<String>) -> Self {
        Self::InvalidInstance {
            path: path.as_ref().to_path_buf(),
            reason: reason.into(),
        }
    }

    /// 构造实例不存在错误。
    pub fn instance_not_found(path: impl AsRef<Path>) -> Self {
        Self::InstanceNotFound {
            path: path.as_ref().to_path_buf(),
        }
    }

    /// 构造元数据错误。
    pub fn invalid_metadata(reason: impl Into<String>) -> Self {
        Self::InvalidMetadata(reason.into())
    }

    /// 构造配置错误。
    pub fn invalid_config(context: impl Into<String>, message: impl Into<String>) -> Self {
        Self::InvalidConfig {
            context: context.into(),
            message: message.into(),
        }
    }

    /// 构造缺字段错误。
    pub fn missing_field(field: &'static str, context: &'static str) -> Self {
        Self::MissingField { field, context }
    }

    /// 构造平台错误。
    pub fn unsupported_platform(reason: impl Into<String>) -> Self {
        Self::UnsupportedPlatform(reason.into())
    }

    /// 错误是否表示「目标不存在」，UI 可据此展示创建引导。
    pub fn is_not_found(&self) -> bool {
        match self {
            Self::InstanceNotFound { .. } => true,
            Self::Io { source, .. } => source.kind() == std::io::ErrorKind::NotFound,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn io_error_keeps_path_and_kind() {
        let error = CoreError::io(
            "C:/nmcl/instances/demo/instance.cfg",
            std::io::Error::new(std::io::ErrorKind::NotFound, "missing"),
        );
        assert!(error.to_string().contains("instance.cfg"));
        assert!(error.is_not_found());
    }

    #[test]
    fn json_error_keeps_context() {
        let error = CoreError::json(
            "mmc-pack.json",
            serde_json::from_str::<serde_json::Value>("{oops}").unwrap_err(),
        );
        assert!(error.to_string().contains("mmc-pack.json"));
        assert!(!error.is_not_found());
    }

    #[test]
    fn invalid_config_message_is_complete() {
        let error = CoreError::invalid_config("instance.cfg", "最小内存大于最大内存");
        let message = error.to_string();
        assert!(message.contains("instance.cfg"));
        assert!(message.contains("最小内存大于最大内存"));
    }
}
