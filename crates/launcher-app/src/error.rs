//! 应用层错误。

use thiserror::Error;

pub type Result<T, E = AppError> = std::result::Result<T, E>;

#[derive(Debug, Error)]
pub enum AppError {
    #[error(transparent)]
    Auth(#[from] launcher_auth::AuthError),

    #[error(transparent)]
    Core(#[from] launcher_core::CoreError),

    #[error(transparent)]
    Net(#[from] launcher_net::NetError),

    #[error(transparent)]
    Java(#[from] launcher_java::JavaError),

    #[error("元数据序列化失败：{0}")]
    Json(#[from] serde_json::Error),

    #[error("运行时初始化失败：{0}")]
    Runtime(String),

    #[error("实例正在运行或准备中，不能重复启动")]
    Busy,

    #[error("实例当前没有运行中的进程")]
    NotRunning,

    #[error("启动失败：{0}")]
    Launch(String),

    #[error("进程终止失败：{0}")]
    Terminate(String),

    #[error("模组操作失败：{0}")]
    Mods(String),

    #[error("加载器安装失败：{0}")]
    Installer(String),
}
