//! Java 探测错误。

use std::path::{Path, PathBuf};

use thiserror::Error;

pub type Result<T, E = JavaError> = std::result::Result<T, E>;

#[derive(Debug, Error)]
pub enum JavaError {
    #[error("I/O 错误（{path}）：{source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("无法解析 {path} 的 java -version 输出：{output}")]
    UnrecognizedVersion { path: PathBuf, output: String },

    #[error("未找到满足 Java {required} 的运行时")]
    NoCompatibleRuntime { required: u32 },
}

impl JavaError {
    pub fn io(path: impl AsRef<Path>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.as_ref().to_path_buf(),
            source,
        }
    }
}
