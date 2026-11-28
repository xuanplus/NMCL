//! 账号层错误。

use std::path::{Path, PathBuf};

use thiserror::Error;

pub type Result<T, E = AuthError> = std::result::Result<T, E>;

#[derive(Debug, Error)]
pub enum AuthError {
    #[error("I/O 错误（{path}）：{source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("JSON 解析失败（{path}）：{source}")]
    Json {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },

    #[error("用户名不合法：{0}")]
    InvalidUsername(String),

    #[error("账号名已存在：{0}")]
    DuplicateAccount(String),

    #[error("账号不存在：{0}")]
    AccountNotFound(String),

    #[error("{label} 文件无效（{path}）：{reason}")]
    InvalidImage {
        label: &'static str,
        path: PathBuf,
        reason: String,
    },
}

impl AuthError {
    pub fn io(path: impl AsRef<Path>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.as_ref().to_path_buf(),
            source,
        }
    }

    pub fn json(path: impl AsRef<Path>, source: serde_json::Error) -> Self {
        Self::Json {
            path: path.as_ref().to_path_buf(),
            source,
        }
    }

    pub fn invalid_image(
        label: &'static str,
        path: impl AsRef<Path>,
        reason: impl Into<String>,
    ) -> Self {
        Self::InvalidImage {
            label,
            path: path.as_ref().to_path_buf(),
            reason: reason.into(),
        }
    }
}
