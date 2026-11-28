//! 应用事件总线。

use launcher_core::GlobalSettings;
use launcher_net::{LoaderVersion, ModpackHit, ModrinthSearchHit, ModrinthVersion};
use std::path::PathBuf;
use tokio::sync::broadcast;

use crate::launch::{InstanceState, JavaOption, LaunchStage, LogLevel, VersionOption};

/// 一个本地模组的可用更新。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModUpdate {
    pub path: PathBuf,
    pub name: String,
    pub current_version: String,
    pub latest_version: String,
    pub version_id: String,
    pub file_name: String,
    pub enabled: bool,
}

/// UI 可订阅的事件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppEvent {
    /// 实例运行时状态变化。
    InstanceStateChanged {
        instance_id: String,
        state: InstanceState,
    },
    /// 启动流水线进度；下载阶段会携带当前文件与计数。
    LaunchProgress {
        instance_id: String,
        stage: LaunchStage,
        message: String,
        current: Option<String>,
        completed: usize,
        total: usize,
        downloaded: u64,
        total_bytes: Option<u64>,
    },
    /// 游戏 stdout / stderr 的一行日志。
    Log {
        instance_id: String,
        level: LogLevel,
        line: String,
    },
    /// 游戏进程退出。
    ProcessExited {
        instance_id: String,
        code: Option<i32>,
    },
    /// 账号列表发生变化（新增/改名/删除）。
    AccountsChanged,
    /// 当前激活账号变化。
    ActiveAccountChanged {
        id: Option<String>,
        username: Option<String>,
    },
    /// 远端版本清单加载完成。
    VersionsLoaded(Vec<VersionOption>),
    /// 远端版本清单加载失败。
    VersionsFailed(String),
    /// Java 探测完成。
    JavaDetected(Vec<JavaOption>),
    /// 指定加载器的版本列表加载完成。
    LoaderVersionsLoaded {
        loader: String,
        game_version: String,
        versions: Vec<LoaderVersion>,
    },
    /// 加载器版本列表加载失败。
    LoaderVersionsFailed {
        loader: String,
        game_version: String,
        message: String,
    },
    /// Modrinth 搜索结果。
    ModSearchLoaded {
        request_id: u64,
        query: String,
        hits: Vec<ModrinthSearchHit>,
    },
    /// Modrinth 搜索失败。
    ModSearchFailed {
        request_id: u64,
        query: String,
        message: String,
    },
    /// 光影/资源包 Modrinth 搜索结果。
    ContentSearchLoaded {
        request_id: u64,
        kind: String,
        query: String,
        hits: Vec<ModpackHit>,
    },
    /// 光影/资源包搜索失败。
    ContentSearchFailed { kind: String, message: String },
    /// 光影/资源包安装状态。
    ContentInstallStatus {
        instance_id: String,
        kind: String,
        message: String,
    },
    /// 光影/资源包目录发生变化。
    ContentChanged { instance_id: String },
    /// 模组安装进度文案。
    ModInstallStatus {
        instance_id: String,
        message: String,
    },
    /// 一次 Modrinth 安装结束。
    ModInstallFinished {
        instance_id: String,
        installed: usize,
        skipped: usize,
        failed: usize,
        message: String,
    },
    /// 本地模组列表发生变化。
    ModsChanged { instance_id: String },
    /// 模组更新检查完成。
    ModUpdatesLoaded {
        instance_id: String,
        updates: Vec<ModUpdate>,
    },
    /// 模组更新检查或替换失败。
    ModUpdateFailed {
        instance_id: String,
        message: String,
    },
    /// Modrinth 整合包搜索完成。
    ModpackSearchLoaded {
        request_id: u64,
        query: String,
        packs: Vec<ModpackHit>,
    },
    /// 整合包版本列表加载完成。
    ModpackVersionsLoaded {
        request_id: u64,
        project_id: String,
        versions: Vec<ModrinthVersion>,
    },
    /// 整合包导入/导出进度。
    ModpackStatus {
        message: String,
        completed: usize,
        total: usize,
    },
    /// 整合包导入完成。
    ModpackInstalled { instance_id: String, name: String },
    /// 整合包导出完成。
    ModpackExportFinished { path: PathBuf },
    /// 整合包操作失败。
    ModpackFailed { message: String },
    /// 全局设置已保存。
    SettingsChanged { settings: GlobalSettings },
    /// Forge/NeoForge 安装器和 Processor 执行进度。
    LoaderInstallProgress {
        instance_id: String,
        message: String,
        completed: usize,
        total: usize,
    },
    /// 实例目录发生变化（新建/编辑）。
    InstancesChanged,
    /// 状态栏提示。
    Status(String),
}

/// 基于 tokio broadcast 的事件总线；无订阅者时发送会被忽略。
#[derive(Debug, Clone)]
pub struct EventBus {
    sender: broadcast::Sender<AppEvent>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new(8192)
    }
}

impl EventBus {
    pub fn new(capacity: usize) -> Self {
        let (sender, _) = broadcast::channel(capacity.max(1));
        Self { sender }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<AppEvent> {
        self.sender.subscribe()
    }

    /// 广播事件；失败表示当前没有订阅者，忽略即可。
    pub fn emit(&self, event: AppEvent) {
        let _ = self.sender.send(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delivers_events_to_subscribers() {
        let bus = EventBus::default();
        let mut receiver = bus.subscribe();
        bus.emit(AppEvent::Status("hello".to_string()));

        let event = receiver.try_recv().expect("应收到事件");
        assert_eq!(event, AppEvent::Status("hello".to_string()));
    }

    #[test]
    fn emit_without_subscriber_is_ignored() {
        let bus = EventBus::new(4);
        bus.emit(AppEvent::AccountsChanged);
    }
}
