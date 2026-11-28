//! nmcl 应用层：事件总线、账号服务、启动编排与运行时状态。
//!
//! UI 只订阅 AppEvent 并渲染，不在渲染线程执行阻塞 IO；
//! 启动流程在独立的 tokio 运行时中执行，日志与进度经事件总线回到界面。

pub mod error;
pub mod events;
pub mod installer;
pub mod launch;
pub mod service;

pub use error::{AppError, Result};
pub use events::{AppEvent, EventBus, ModUpdate};
pub use launch::{
    classify_log_line, instance_key, terminate_process, InstanceState, JavaOption, LaunchStage,
    LogLevel, VersionOption,
};
pub use launcher_core::GlobalSettings;
pub use service::AppService;
