//! 网络层错误类型。

use std::path::{Path, PathBuf};

use thiserror::Error;

/// 网络层统一 Result。
pub type Result<T, E = NetError> = std::result::Result<T, E>;

#[derive(Debug, Error)]
pub enum NetError {
    #[error("网络请求失败（{url}）：{message}")]
    Request { url: String, message: String },

    #[error("HTTP 状态码异常（{url}）：{status}")]
    Status { url: String, status: u16 },

    #[error("I/O 错误（{path}）：{source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("JSON 解析失败（{context}）：{source}")]
    Json {
        context: String,
        #[source]
        source: serde_json::Error,
    },

    #[error("响应数据无效：{0}")]
    InvalidResponse(String),

    #[error("未找到版本：{0}")]
    VersionNotFound(String),
}

impl NetError {
    pub fn request(url: impl Into<String>, error: impl std::fmt::Display) -> Self {
        Self::Request {
            url: url.into(),
            message: error.to_string(),
        }
    }

    pub fn status(url: impl Into<String>, status: u16) -> Self {
        Self::Status {
            url: url.into(),
            status,
        }
    }

    pub fn io(path: impl AsRef<Path>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.as_ref().to_path_buf(),
            source,
        }
    }

    pub fn json(context: impl Into<String>, source: serde_json::Error) -> Self {
        Self::Json {
            context: context.into(),
            source,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_error_keeps_url() {
        let error = NetError::request("https://example.invalid/a", "timeout");
        assert!(error.to_string().contains("https://example.invalid/a"));
        assert!(error.to_string().contains("timeout"));
    }

    #[test]
    fn status_error_formats_code() {
        let error = NetError::status("https://example.invalid/a", 404);
        assert!(error.to_string().contains("404"));
    }

    #[test]
    fn io_error_keeps_path() {
        let error = NetError::io("C:/tmp/file", std::io::Error::other("boom"));
        assert!(error.to_string().contains("C:/tmp/file"));
    }
}
