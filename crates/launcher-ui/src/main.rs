#![allow(unused_crate_dependencies)]
#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

mod icons;
mod theme;

use gpui::prelude::*;
use gpui::{
    div, img, px, rgb, rgba, size, uniform_list, Animation, AnimationExt, AnyElement, App, Bounds,
    Context, Div, FocusHandle, IntoElement, KeyDownEvent, MouseButton, PathPromptOptions, Render,
    SharedString, TitlebarOptions, UniformListScrollHandle, Window, WindowBounds, WindowOptions,
};
use gpui_platform::application;
use icons::Icon;
use launcher_app::{
    instance_key, AppEvent, AppService, InstanceState, JavaOption, LogLevel, ModUpdate,
    VersionOption,
};
use launcher_auth::{offline_uuid, Account};
use launcher_core::instance::split_shell_like;
use launcher_core::{
    remove_pack, scan_packs, toggle_pack, AfterLaunch, CorePaths, DownloadSource, GlobalSettings,
    Instance, InstanceStore, LocalMod, LocalPack, ModLoaderKind, PackKind, ThemeMode,
};
use launcher_net::{LoaderVersion, Mirror, ModpackHit, ModrinthSearchHit, ModrinthVersion};
use theme::*;
use tokio::sync::broadcast;

fn apply_theme(mode: ThemeMode) {
    theme::set_mode(mode);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Instances,
    Accounts,
    Logs,
    Settings,
    Detail,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DetailTab {
    Overview,
    Version,
    Mods,
    Shaders,
    Packs,
}

impl DetailTab {
    fn label(self) -> &'static str {
        match self {
            Self::Overview => "概览与设置",
            Self::Version => "版本与加载器",
            Self::Mods => "模组",
            Self::Shaders => "光影",
            Self::Packs => "资源包",
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Overview => 0,
            Self::Version => 1,
            Self::Mods => 2,
            Self::Shaders => 3,
            Self::Packs => 4,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ButtonTone {
    Primary,
    Secondary,
    Danger,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextField {
    Username,
    AddName,
    AddGroup,
    AddSearch,
    EditName,
    EditGroup,
    EditMin,
    EditMax,
    EditJvm,
    ModQuery,
    PackQuery,
    SettingsJvm,
    ContentQuery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoaderChoice {
    Vanilla,
    Fabric,
    Quilt,
    Forge,
    NeoForge,
}

impl LoaderChoice {
    fn label(self) -> &'static str {
        match self {
            Self::Vanilla => "原版 (None)",
            Self::Fabric => "Fabric",
            Self::Quilt => "Quilt",
            Self::Forge => "Forge",
            Self::NeoForge => "NeoForge",
        }
    }

    fn kind(self) -> Option<ModLoaderKind> {
        match self {
            Self::Vanilla => None,
            Self::Fabric => Some(ModLoaderKind::Fabric),
            Self::Quilt => Some(ModLoaderKind::Quilt),
            Self::Forge => Some(ModLoaderKind::Forge),
            Self::NeoForge => Some(ModLoaderKind::NeoForge),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditTab {
    Settings,
    Mods,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum GroupFilter {
    All,
    Named(String),
    Ungrouped,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum VersionsState {
    #[default]
    Idle,
    Loading,
    Loaded,
    Failed(String),
}

#[derive(Debug, Clone)]
struct LogLine {
    instance_id: String,
    level: LogLevel,
    text: String,
}

#[derive(Debug, Clone)]
struct ProgressView {
    completed: usize,
    total: usize,
}

struct NmclApp {
    service: AppService,
    instances: Vec<Instance>,
    selected_id: Option<String>,
    states: HashMap<String, InstanceState>,
    accounts: Vec<Account>,
    active_id: Option<String>,
    status: String,
    progress: Option<ProgressView>,

    show_accounts: bool,
    show_add_account: bool,
    username_input: String,

    show_add_instance: bool,
    add_name: String,
    add_group: String,
    add_search: String,
    add_release_only: bool,
    add_versions: Vec<VersionOption>,
    versions_state: VersionsState,
    add_selected_version: Option<String>,
    add_loader: LoaderChoice,
    add_loader_versions: Vec<LoaderVersion>,
    add_loader_state: VersionsState,
    add_loader_selected: Option<String>,
    add_loader_stable_only: bool,

    group_filter: GroupFilter,

    show_edit: bool,
    edit_root: Option<PathBuf>,
    edit_name: String,
    edit_group: String,
    edit_min: String,
    edit_max: String,
    edit_jvm: String,
    edit_java_path: Option<PathBuf>,
    java_options: Vec<JavaOption>,
    java_loading: bool,
    edit_tab: EditTab,
    local_mods: Vec<LocalMod>,
    mod_search_query: String,
    mod_search_results: Vec<ModrinthSearchHit>,
    mod_search_loading: bool,
    mod_install_status: Option<String>,
    mod_updates: Vec<ModUpdate>,
    mod_update_status: Option<String>,

    page: Page,
    detail_tab: DetailTab,
    local_shaders: Vec<LocalPack>,
    local_packs: Vec<LocalPack>,
    content_query: String,
    content_results: Vec<ModpackHit>,
    content_loading: bool,
    content_status: Option<String>,

    show_packs: bool,
    modal_closing: bool,
    hover_key: Option<String>,
    leaving_key: Option<String>,
    show_content_add: Option<PackKind>,
    show_content_menu: Option<PackKind>,
    show_mod_menu: bool,
    show_mod_search: bool,
    pack_query: String,
    pack_results: Vec<ModpackHit>,
    pack_selected_project: Option<String>,
    pack_selected_version: Option<String>,
    pack_selected_title: String,
    pack_versions: Vec<ModrinthVersion>,
    pack_loading: bool,
    pack_versions_loading: bool,

    show_settings: bool,
    settings: GlobalSettings,
    settings_jvm: String,

    show_context: bool,
    context_root: Option<PathBuf>,
    show_delete_confirm: bool,
    startup_launch: Option<String>,

    show_logs: bool,
    auto_scroll: bool,
    logs: Rc<RefCell<Vec<LogLine>>>,
    log_scroll: UniformListScrollHandle,
    log_info: usize,
    log_warn: usize,
    log_error: usize,
    log_filter: Option<String>,
    show_log_filter: bool,

    active_field: Option<TextField>,
    text_focus: FocusHandle,
}

impl NmclApp {
    fn new(cx: &mut Context<Self>) -> Self {
        let paths = CorePaths::portable().unwrap_or_else(|_| CorePaths::new("data"));
        let mirror = Mirror::from_env();
        let service = AppService::new(paths, mirror).expect("初始化应用服务失败");
        let settings = service.settings();
        apply_theme(settings.theme);
        let settings_jvm = launcher_core::instance::join_shell_like(&settings.jvm_args);
        let startup_launch = std::env::args()
            .collect::<Vec<_>>()
            .windows(2)
            .find(|pair| pair[0] == "--launch")
            .map(|pair| pair[1].clone());
        let accounts = service.accounts();
        let active_id = service.active_account().map(|account| account.id.clone());
        let instances = InstanceStore::new(service.paths().instances_dir())
            .list()
            .unwrap_or_default();
        let selected_id = instances.first().map(instance_key);
        let status = if accounts.is_empty() {
            "还没有离线账号，点击右上角「添加账号」创建一个".to_string()
        } else {
            format!(
                "已加载 {} 个实例、{} 个离线账号",
                instances.len(),
                accounts.len()
            )
        };

        let mut receiver = service.subscribe();
        cx.spawn(async move |this, cx| loop {
            match receiver.recv().await {
                Ok(event) => {
                    let _ = this.update(cx, |view, cx| {
                        view.handle_event(event);
                        cx.notify();
                    });
                }
                Err(broadcast::error::RecvError::Lagged(count)) => {
                    let _ = this.update(cx, |view, cx| {
                        view.status = format!("事件过多，已丢弃 {count} 条旧日志");
                        cx.notify();
                    });
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        })
        .detach();

        Self {
            service,
            instances,
            selected_id,
            states: HashMap::new(),
            accounts,
            active_id,
            status,
            progress: None,
            show_accounts: false,
            show_add_account: false,
            username_input: String::new(),
            show_add_instance: false,
            add_name: String::new(),
            add_group: String::new(),
            add_search: String::new(),
            add_release_only: true,
            add_versions: Vec::new(),
            versions_state: VersionsState::Idle,
            add_selected_version: None,
            add_loader: LoaderChoice::Vanilla,
            add_loader_versions: Vec::new(),
            add_loader_state: VersionsState::Idle,
            add_loader_selected: None,
            add_loader_stable_only: true,
            group_filter: GroupFilter::All,
            show_edit: false,
            edit_root: None,
            edit_name: String::new(),
            edit_group: String::new(),
            edit_min: String::new(),
            edit_max: String::new(),
            edit_jvm: String::new(),
            edit_java_path: None,
            java_options: Vec::new(),
            java_loading: false,
            edit_tab: EditTab::Settings,
            local_mods: Vec::new(),
            mod_search_query: String::new(),
            mod_search_results: Vec::new(),
            mod_search_loading: false,
            mod_install_status: None,
            mod_updates: Vec::new(),
            mod_update_status: None,
            page: Page::Instances,
            detail_tab: DetailTab::Overview,
            local_shaders: Vec::new(),
            local_packs: Vec::new(),
            content_query: String::new(),
            content_results: Vec::new(),
            content_loading: false,
            content_status: None,
            show_packs: false,
            modal_closing: false,
            hover_key: None,
            leaving_key: None,
            show_content_add: None,
            show_content_menu: None,
            show_mod_menu: false,
            show_mod_search: false,
            pack_query: String::new(),
            pack_results: Vec::new(),
            pack_selected_project: None,
            pack_selected_version: None,
            pack_selected_title: String::new(),
            pack_versions: Vec::new(),
            pack_loading: false,
            pack_versions_loading: false,
            show_settings: false,
            settings: settings.clone(),
            settings_jvm,
            show_context: false,
            context_root: None,
            show_delete_confirm: false,
            startup_launch,
            show_logs: false,
            auto_scroll: true,
            logs: Rc::new(RefCell::new(Vec::new())),
            log_scroll: UniformListScrollHandle::default(),
            log_info: 0,
            log_warn: 0,
            log_error: 0,
            log_filter: None,
            show_log_filter: false,
            active_field: None,
            text_focus: cx.focus_handle(),
        }
    }

    fn handle_event(&mut self, event: AppEvent) {
        match event {
            AppEvent::InstanceStateChanged { instance_id, state } => {
                self.states.insert(instance_id.clone(), state);
                if state == InstanceState::Idle {
                    self.progress = None;
                }
                if self.selected_id.as_deref() == Some(instance_id.as_str()) {
                    self.status = format!("{}：{}", self.selected_name(), state.label());
                }
            }
            AppEvent::LaunchProgress {
                instance_id,
                message,
                current,
                completed,
                total,
                ..
            } => {
                if self.selected_id.as_deref() == Some(instance_id.as_str()) {
                    self.status = match &current {
                        Some(current) => format!("{message} · {current}"),
                        None => message.clone(),
                    };
                }
                self.progress = Some(ProgressView { completed, total });
            }
            AppEvent::Log {
                instance_id,
                level,
                line,
            } => {
                {
                    let mut logs = self.logs.borrow_mut();
                    logs.push(LogLine {
                        instance_id,
                        level,
                        text: line,
                    });
                    let overflow = logs.len().saturating_sub(5000);
                    if overflow > 0 {
                        logs.drain(0..overflow);
                    }
                }
                match level {
                    LogLevel::Info => self.log_info += 1,
                    LogLevel::Warn => self.log_warn += 1,
                    LogLevel::Error => self.log_error += 1,
                }
                if self.auto_scroll {
                    self.log_scroll.scroll_to_bottom();
                }
            }
            AppEvent::ProcessExited { code, .. } => {
                self.progress = None;
                self.status = format!(
                    "游戏已退出（退出码 {}）",
                    code.map_or("未知".to_string(), |code| code.to_string())
                );
            }
            AppEvent::AccountsChanged => self.refresh_accounts(),
            AppEvent::ActiveAccountChanged { id, username } => {
                self.active_id = id;
                if let Some(username) = username {
                    self.status = format!("当前账号：{username}");
                }
            }
            AppEvent::VersionsLoaded(versions) => {
                self.versions_state = VersionsState::Loaded;
                self.add_versions = versions;
                if self.show_add_instance {
                    self.status = format!("版本清单已加载：{} 个版本", self.add_versions.len());
                }
                if self.add_selected_version.is_none() {
                    if let Some(first) = self
                        .add_versions
                        .iter()
                        .find(|version| version.release)
                        .or_else(|| self.add_versions.first())
                    {
                        self.add_selected_version = Some(first.id.clone());
                        if self.add_name.is_empty() {
                            self.add_name = first.id.clone();
                        }
                    }
                }
            }
            AppEvent::VersionsFailed(message) => {
                self.versions_state = VersionsState::Failed(message.clone());
                self.status = format!("版本清单加载失败：{message}");
            }
            AppEvent::JavaDetected(options) => {
                self.java_loading = false;
                self.java_options = options;
            }
            AppEvent::LoaderVersionsLoaded {
                loader,
                game_version,
                versions,
            } => {
                let current_loader = match self.add_loader {
                    LoaderChoice::Fabric => "fabric",
                    LoaderChoice::Quilt => "quilt",
                    LoaderChoice::Forge => "forge",
                    LoaderChoice::NeoForge => "neoforge",
                    LoaderChoice::Vanilla => "",
                };
                let current_game = self.add_selected_version.clone().unwrap_or_default();
                if self.show_add_instance
                    && loader == current_loader
                    && game_version == current_game
                {
                    self.add_loader_state = VersionsState::Loaded;
                    self.status = format!(
                        "{} 已加载 {} 个加载器版本",
                        self.add_loader.label(),
                        versions.len()
                    );
                    self.add_loader_versions = versions;
                    if self.add_loader_selected.is_none() {
                        self.add_loader_selected = self
                            .add_loader_versions
                            .iter()
                            .find(|version| version.stable)
                            .or_else(|| self.add_loader_versions.first())
                            .map(|version| version.version.clone());
                    }
                }
            }
            AppEvent::LoaderInstallProgress {
                instance_id,
                message,
                completed,
                total,
            } => {
                if self.selected_id.as_deref() == Some(instance_id.as_str()) {
                    self.status = if total > 1 {
                        format!("{message}（{completed}/{total}）")
                    } else {
                        message
                    };
                }
            }
            AppEvent::LoaderVersionsFailed {
                loader,
                game_version,
                message,
            } => {
                let current_loader = match self.add_loader {
                    LoaderChoice::Fabric => "fabric",
                    LoaderChoice::Quilt => "quilt",
                    LoaderChoice::Forge => "forge",
                    LoaderChoice::NeoForge => "neoforge",
                    LoaderChoice::Vanilla => "",
                };
                if self.show_add_instance
                    && loader == current_loader
                    && game_version == self.add_selected_version.clone().unwrap_or_default()
                {
                    self.add_loader_state = VersionsState::Failed(message.clone());
                    self.status = format!("加载器版本加载失败：{message}");
                }
            }
            AppEvent::ModSearchLoaded { query, hits, .. } => {
                self.mod_search_loading = false;
                self.status = format!("Modrinth「{query}」找到 {} 个结果", hits.len());
                self.mod_search_results = hits;
            }
            AppEvent::ModSearchFailed { message, .. } => {
                self.mod_search_loading = false;
                self.status = format!("Modrinth 搜索失败：{message}");
            }
            AppEvent::ModInstallStatus {
                instance_id,
                message,
            } => {
                if self.edit_instance_key().as_deref() == Some(instance_id.as_str()) {
                    self.mod_install_status = Some(message.clone());
                }
                self.status = message;
            }
            AppEvent::ModInstallFinished {
                instance_id,
                installed,
                skipped,
                failed,
                message,
            } => {
                if self.edit_instance_key().as_deref() == Some(instance_id.as_str()) {
                    self.mod_install_status = Some(message.clone());
                    self.reload_local_mods();
                }
                self.status =
                    format!("{message}（新增 {installed}，跳过 {skipped}，失败 {failed}）");
            }
            AppEvent::ModsChanged { instance_id } => {
                if self.edit_instance_key().as_deref() == Some(instance_id.as_str()) {
                    self.reload_local_mods();
                }
            }
            AppEvent::ModUpdatesLoaded {
                instance_id,
                updates,
            } => {
                if self.edit_instance_key().as_deref() == Some(instance_id.as_str()) {
                    let count = updates.len();
                    self.mod_updates = updates;
                    self.mod_update_status = Some(if count == 0 {
                        "所有模组均为最新版本".to_string()
                    } else {
                        format!("发现 {count} 个可更新模组")
                    });
                }
            }
            AppEvent::ModUpdateFailed {
                instance_id,
                message,
            } => {
                if self.edit_instance_key().as_deref() == Some(instance_id.as_str()) {
                    self.mod_update_status = Some(message.clone());
                }
                self.status = message;
            }
            AppEvent::ModpackSearchLoaded { packs, query, .. } => {
                self.pack_loading = false;
                self.pack_results = packs;
                self.status = format!(
                    "Modrinth 整合包「{query}」：{} 个结果",
                    self.pack_results.len()
                );
            }
            AppEvent::ModpackVersionsLoaded {
                project_id,
                versions,
                ..
            } => {
                self.pack_versions_loading = false;
                if self.pack_selected_project.as_deref() == Some(project_id.as_str()) {
                    self.pack_versions = versions;
                    self.status = format!("已加载 {} 个整合包版本", self.pack_versions.len());
                }
            }
            AppEvent::ModpackStatus {
                message,
                completed,
                total,
            } => {
                self.pack_loading = true;
                self.status = if total > 1 {
                    format!("{message}（{completed}/{total}）")
                } else {
                    message
                };
            }
            AppEvent::ModpackInstalled { instance_id, name } => {
                self.pack_loading = false;
                self.show_packs = false;
                self.selected_id = Some(instance_id);
                self.reload_instances();
                self.status = format!("整合包实例已创建：{name}");
            }
            AppEvent::ModpackExportFinished { path } => {
                self.pack_loading = false;
                self.status = format!("实例已导出：{}", path.display());
            }
            AppEvent::ModpackFailed { message } => {
                self.pack_loading = false;
                self.pack_versions_loading = false;
                self.status = message;
            }
            AppEvent::SettingsChanged { settings } => {
                self.settings = settings;
                self.settings_jvm =
                    launcher_core::instance::join_shell_like(&self.settings.jvm_args);
            }
            AppEvent::ContentSearchLoaded {
                kind, query, hits, ..
            } => {
                if self.current_content_kind().as_deref() == Some(kind.as_str()) {
                    self.content_loading = false;
                    let count = hits.len();
                    self.content_results = hits;
                    let label = if kind == "shader" {
                        "光影"
                    } else {
                        "资源包"
                    };
                    self.content_status = Some(format!("{count} 个{label} · 点击安装写入当前实例"));
                    self.status = format!("Modrinth「{query}」：{count} 个{label}");
                }
            }
            AppEvent::ContentSearchFailed { kind, message } => {
                if self.current_content_kind().as_deref() == Some(kind.as_str()) {
                    self.content_loading = false;
                    self.content_status = Some("搜索失败，请检查网络后重试".to_string());
                }
                self.status = format!("内容搜索失败：{message}");
            }
            AppEvent::ContentInstallStatus {
                instance_id,
                kind,
                message,
            } => {
                if self.edit_instance_key().as_deref() == Some(instance_id.as_str()) {
                    self.content_status = Some(message.clone());
                    if path_of_kind(&kind) == self.detail_tab {
                        self.content_loading = false;
                    }
                }
                self.status = message;
            }
            AppEvent::ContentChanged { instance_id } => {
                if self.edit_instance_key().as_deref() == Some(instance_id.as_str()) {
                    self.refresh_content();
                }
            }
            AppEvent::InstancesChanged => self.reload_instances(),
            AppEvent::Status(message) => self.status = message,
        }
    }

    fn open_packs(&mut self, cx: &mut Context<Self>) {
        self.show_packs = true;
        self.show_add_instance = false;
        self.show_settings = false;
        self.pack_query.clear();
        self.pack_results.clear();
        self.pack_versions.clear();
        self.pack_selected_project = None;
        self.pack_selected_version = None;
        self.pack_selected_title.clear();
        self.pack_loading = true;
        self.service.search_modpacks(String::new());
        cx.notify();
    }

    fn run_pack_search(&mut self, cx: &mut Context<Self>) {
        self.pack_loading = true;
        self.pack_results.clear();
        self.pack_versions.clear();
        self.pack_selected_project = None;
        self.service.search_modpacks(self.pack_query.clone());
        cx.notify();
    }

    fn select_pack(&mut self, project_id: String, title: String, cx: &mut Context<Self>) {
        self.pack_selected_project = Some(project_id.clone());
        self.pack_selected_version = None;
        self.pack_selected_title = title;
        self.pack_versions.clear();
        self.pack_versions_loading = true;
        self.service.load_modpack_versions(project_id);
        cx.notify();
    }

    fn install_selected_pack_version(&mut self, version_id: String, cx: &mut Context<Self>) {
        self.pack_loading = true;
        let icon_url = self
            .pack_selected_project
            .as_ref()
            .and_then(|project_id| {
                self.pack_results
                    .iter()
                    .find(|pack| &pack.project_id == project_id)
            })
            .and_then(|pack| pack.icon_url.clone());
        self.service.install_modpack_version_with_icon(
            version_id,
            Some("Modpacks".to_string()),
            icon_url,
        );
        cx.notify();
    }

    fn import_mrpack_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择 Modrinth 整合包 (.mrpack)".into()),
        });
        let entity = cx.entity().downgrade();
        window
            .spawn(cx, async move |cx| {
                if let Ok(Ok(Some(paths))) = receiver.await {
                    if let Some(path) = paths.into_iter().next() {
                        entity.update(cx, |this, cx| {
                            this.pack_loading = true;
                            this.service
                                .import_modpack_file(path, Some("Modpacks".to_string()));
                            cx.notify();
                        })?;
                    }
                }
                Ok::<(), anyhow::Error>(())
            })
            .detach();
    }

    fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.settings = self.service.settings();
        self.settings_jvm = launcher_core::instance::join_shell_like(&self.settings.jvm_args);
        self.page = Page::Settings;
        self.show_settings = false;
        self.show_packs = false;
        self.show_add_instance = false;
        cx.notify();
    }

    fn adjust_setting(&mut self, id: &str, delta: i32) {
        match id {
            "settings-concurrent-dec" | "settings-concurrent-inc" => {
                let current = self.settings.max_concurrent as i32;
                self.settings.max_concurrent = (current + delta).clamp(4, 64) as usize;
            }
            "settings-timeout-dec" | "settings-timeout-inc" => {
                let current = self.settings.timeout_secs as i32;
                self.settings.timeout_secs = (current + delta * 10).clamp(10, 600) as u64;
            }
            "settings-retries-dec" | "settings-retries-inc" => {
                let current = self.settings.retries as i32;
                self.settings.retries = (current + delta).clamp(0, 10) as u32;
            }
            "settings-min-dec" | "settings-min-inc" => {
                let current = self.settings.min_mem_mb as i32;
                self.settings.min_mem_mb = (current + delta * 256).clamp(256, 65536) as u32;
                if self.settings.max_mem_mb < self.settings.min_mem_mb {
                    self.settings.max_mem_mb = self.settings.min_mem_mb;
                }
            }
            "settings-max-dec" | "settings-max-inc" => {
                let current = self.settings.max_mem_mb as i32;
                self.settings.max_mem_mb = (current + delta * 512).clamp(512, 131072) as u32;
                if self.settings.max_mem_mb < self.settings.min_mem_mb {
                    self.settings.max_mem_mb = self.settings.min_mem_mb;
                }
            }
            _ => {}
        }
    }

    fn save_settings_ui(&mut self, cx: &mut Context<Self>) {
        self.settings.jvm_args =
            launcher_core::instance::split_shell_like(self.settings_jvm.trim());
        apply_theme(self.settings.theme);
        match self.service.save_settings(self.settings.clone()) {
            Ok(()) => self.status = "全局设置已保存并立即生效".to_string(),
            Err(error) => self.status = format!("保存设置失败：{error}"),
        }
        self.show_settings = false;
        cx.notify();
    }

    fn open_context_menu(&mut self, instance: Instance, cx: &mut Context<Self>) {
        self.selected_id = Some(instance_key(&instance));
        self.context_root = Some(instance.root().to_path_buf());
        self.show_context = true;
        self.show_delete_confirm = false;
        cx.notify();
    }

    fn current_content_kind(&self) -> Option<String> {
        match self.detail_tab {
            DetailTab::Shaders => Some("shader".to_string()),
            DetailTab::Packs => Some("resourcepack".to_string()),
            _ => None,
        }
    }

    fn refresh_content(&mut self) {
        let Some(instance) = self.current_edit_instance() else {
            self.local_shaders.clear();
            self.local_packs.clear();
            return;
        };
        let game_dir = instance.minecraft_dir();
        self.local_shaders = scan_packs(&game_dir, PackKind::Shader).unwrap_or_default();
        self.local_packs = scan_packs(&game_dir, PackKind::ResourcePack).unwrap_or_default();
    }

    fn set_hover_key(&mut self, key: String, hovered: bool, cx: &mut Context<Self>) {
        if hovered {
            if self.hover_key.as_deref() != Some(key.as_str()) {
                self.hover_key = Some(key.clone());
            }
            if self.leaving_key.as_deref() == Some(key.as_str()) {
                self.leaving_key = None;
            }
            cx.notify();
            return;
        }
        if self.hover_key.as_deref() != Some(key.as_str()) {
            return;
        }
        self.hover_key = None;
        self.leaving_key = Some(key.clone());
        let entity = cx.entity().downgrade();
        cx.spawn(async move |_this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            entity
                .update(cx, |this, cx| {
                    if this.leaving_key.as_deref() == Some(key.as_str()) {
                        this.leaving_key = None;
                        cx.notify();
                    }
                })
                .ok();
        })
        .detach();
        cx.notify();
    }

    fn hide_all_modals(&mut self) {
        self.show_accounts = false;
        self.show_add_account = false;
        self.show_add_instance = false;
        self.show_edit = false;
        self.show_packs = false;
        self.show_settings = false;
        self.show_context = false;
        self.show_delete_confirm = false;
        self.show_content_add = None;
        self.show_content_menu = None;
        self.show_mod_menu = false;
        self.show_mod_search = false;
        self.active_field = None;
    }

    fn close_all_modals(&mut self, cx: &mut Context<Self>) {
        if self.modal_closing {
            return;
        }
        self.modal_closing = true;
        let entity = cx.entity().downgrade();
        cx.spawn(async move |_this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            entity
                .update(cx, |this, cx| {
                    this.hide_all_modals();
                    this.modal_closing = false;
                    cx.notify();
                })
                .ok();
        })
        .detach();
        cx.notify();
    }

    fn modal_shell(
        &mut self,
        width: f32,
        title: &str,
        subtitle: &str,
        body: Div,
        cx: &mut Context<Self>,
    ) -> Div {
        modal_overlay()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.close_all_modals(cx);
                }),
            )
            .child(
                modal_card(width)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .justify_between()
                            .gap(px(16.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.))
                                    .child(
                                        div()
                                            .text_lg()
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .child(title.to_string()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(theme_muted()))
                                            .child(subtitle.to_string()),
                                    ),
                            )
                            .child(
                                div()
                                    .id("modal-close")
                                    .size(px(28.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .hover(|style| {
                                        style
                                            .bg(rgb(theme_control_hover()))
                                            .text_color(rgb(theme_ink()))
                                    })
                                    .child(Icon::X.render(15., theme_muted()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_all_modals(cx);
                                    })),
                            ),
                    )
                    .child(body)
                    .with_animation(
                        "modal-enter",
                        Animation::new(Duration::from_millis(220)),
                        |el, delta| el.opacity(delta).mt(px((1.0 - delta) * 16.0)),
                    ),
            )
    }

    fn modal_header(&mut self, title: &str, subtitle: &str, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .items_start()
            .justify_between()
            .gap(px(16.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(title.to_string()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme_muted()))
                            .child(subtitle.to_string()),
                    ),
            )
            .child(
                div()
                    .id("modal-close")
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|style| {
                        style
                            .bg(rgb(theme_control_hover()))
                            .text_color(rgb(theme_ink()))
                    })
                    .child(Icon::X.render(15., theme_muted()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_all_modals(cx);
                    })),
            )
    }

    fn open_content_add(&mut self, kind: PackKind, window: &mut Window, cx: &mut Context<Self>) {
        self.show_content_add = Some(kind);
        self.content_query.clear();
        self.content_results.clear();
        self.content_status = None;
        self.active_field = Some(TextField::ContentQuery);
        window.focus(&self.text_focus, cx);
        if let Some(instance) = self.current_edit_instance() {
            if let Some(game) = instance.minecraft_version() {
                self.content_loading = true;
                self.service
                    .search_content(kind, game.to_string(), String::new());
            } else {
                self.content_status = Some("实例缺少 Minecraft 版本".to_string());
            }
        }
        cx.notify();
    }

    fn import_local_content(
        &mut self,
        kind: PackKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(instance) = self.current_edit_instance() else {
            self.status = "请先选择一个实例".to_string();
            cx.notify();
            return;
        };
        self.show_content_menu = None;
        let target = instance.minecraft_dir().join(kind.directory());
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: true,
            prompt: Some(format!("选择{}文件或文件夹", kind.label()).into()),
        });
        let entity = cx.entity().downgrade();
        window
            .spawn(cx, async move |cx| {
                if let Ok(Ok(Some(paths))) = receiver.await {
                    entity.update(cx, |this, cx| {
                        let (ok, failed) = copy_content_files(&paths, &target);
                        this.refresh_content();
                        this.status = if failed == 0 {
                            format!("已导入 {ok} 个{}", kind.label())
                        } else {
                            format!("已导入 {ok} 个{}，{failed} 个未能导入", kind.label())
                        };
                        cx.notify();
                    })?;
                }
                Ok::<(), anyhow::Error>(())
            })
            .detach();
        cx.notify();
    }

    fn import_local_mods(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(instance) = self.current_edit_instance() else {
            self.status = "请先选择一个实例".to_string();
            cx.notify();
            return;
        };
        self.show_mod_menu = false;
        let target = instance.minecraft_dir().join("mods");
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("选择模组 .jar 文件".into()),
        });
        let entity = cx.entity().downgrade();
        window
            .spawn(cx, async move |cx| {
                if let Ok(Ok(Some(paths))) = receiver.await {
                    entity.update(cx, |this, cx| {
                        let (ok, failed) = copy_mod_files(&paths, &target);
                        this.reload_local_mods();
                        this.status = if failed == 0 {
                            format!("已导入 {ok} 个模组")
                        } else {
                            format!("已导入 {ok} 个模组，{failed} 个未能导入")
                        };
                        cx.notify();
                    })?;
                }
                Ok::<(), anyhow::Error>(())
            })
            .detach();
        cx.notify();
    }

    fn content_add_menu(&mut self, kind: PackKind, cx: &mut Context<Self>) -> Div {
        div()
            .w(px(168.))
            .p(px(4.))
            .flex()
            .flex_col()
            .rounded_md()
            .bg(rgb(theme_surface()))
            .border_1()
            .border_color(rgb(theme_line()))
            .shadow_lg()
            .child(
                div()
                    .id(SharedString::from(format!(
                        "menu-download-{}",
                        kind.label()
                    )))
                    .h(px(32.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .rounded_sm()
                    .text_sm()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme_control_hover())))
                    .child(Icon::Download.render(14., theme_text_secondary()))
                    .child("下载新的")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.show_content_menu = None;
                        this.open_content_add(kind, window, cx);
                    })),
            )
            .child(
                div()
                    .id(SharedString::from(format!("menu-import-{}", kind.label())))
                    .h(px(32.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .rounded_sm()
                    .text_sm()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme_control_hover())))
                    .child(Icon::Folder.render(14., theme_text_secondary()))
                    .child("从本地导入")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.import_local_content(kind, window, cx);
                    })),
            )
    }

    fn mod_add_menu(&mut self, cx: &mut Context<Self>) -> Div {
        div()
            .w(px(168.))
            .p(px(4.))
            .flex()
            .flex_col()
            .rounded_md()
            .bg(rgb(theme_surface()))
            .border_1()
            .border_color(rgb(theme_line()))
            .shadow_lg()
            .child(
                div()
                    .id("menu-download-mod")
                    .h(px(32.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .rounded_sm()
                    .text_sm()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme_control_hover())))
                    .child(Icon::Download.render(14., theme_text_secondary()))
                    .child("下载新的")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.show_mod_menu = false;
                        this.show_mod_search = true;
                        this.active_field = Some(TextField::ModQuery);
                        window.focus(&this.text_focus, cx);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("menu-import-mod")
                    .h(px(32.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .rounded_sm()
                    .text_sm()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme_control_hover())))
                    .child(Icon::Folder.render(14., theme_text_secondary()))
                    .child("从本地导入")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.import_local_mods(window, cx);
                    })),
            )
    }

    fn run_content_search(&mut self, kind: PackKind, cx: &mut Context<Self>) {
        let Some(instance) = self.current_edit_instance() else {
            return;
        };
        let Some(game) = instance.minecraft_version() else {
            self.content_status = Some("实例缺少 Minecraft 版本".to_string());
            cx.notify();
            return;
        };
        self.content_loading = true;
        self.content_results.clear();
        self.content_status = Some(format!("正在按 MC {} 搜索{}…", game, kind.label()));
        self.service
            .search_content(kind, game.to_string(), self.content_query.clone());
        cx.notify();
    }

    fn open_detail_tab(&mut self, tab: DetailTab, cx: &mut Context<Self>) {
        self.page = Page::Detail;
        self.detail_tab = tab;
        self.content_results.clear();
        self.content_query.clear();
        self.content_status = None;
        if matches!(tab, DetailTab::Shaders | DetailTab::Packs) {
            self.refresh_content();
            let Some(instance) = self.current_edit_instance() else {
                return;
            };
            let game_version = instance.minecraft_version().unwrap_or_default().to_string();
            if game_version.is_empty() {
                self.content_status = Some("实例缺少 Minecraft 版本".to_string());
            } else {
                let kind = if tab == DetailTab::Shaders {
                    PackKind::Shader
                } else {
                    PackKind::ResourcePack
                };
                self.content_loading = true;
                self.service
                    .search_content(kind, game_version, String::new());
            }
        }
        cx.notify();
    }

    fn context_instance(&self) -> Option<Instance> {
        self.context_root
            .as_ref()
            .and_then(|root| Instance::open(root).ok())
    }

    fn export_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(instance) = self
            .context_instance()
            .or_else(|| self.selected_instance().cloned())
        else {
            self.status = "请先选择一个实例".to_string();
            return;
        };
        let suggested = format!("{}.mrpack", instance.name().replace(['/', '\\'], "-"));
        let receiver = cx.prompt_for_new_path(&PathBuf::from("."), Some(&suggested));
        let entity = cx.entity().downgrade();
        window
            .spawn(cx, async move |cx| {
                if let Ok(Ok(Some(path))) = receiver.await {
                    entity.update(cx, |this, cx| {
                        if let Some(instance) = this
                            .context_instance()
                            .or_else(|| this.selected_instance().cloned())
                        {
                            this.status = "正在导出实例…".to_string();
                            this.service.export_instance(instance, path);
                            cx.notify();
                        }
                    })?;
                }
                Ok::<(), anyhow::Error>(())
            })
            .detach();
    }

    fn confirm_delete(&mut self, cx: &mut Context<Self>) {
        let Some(instance) = self.context_instance() else {
            return;
        };
        match self.service.delete_instance(instance) {
            Ok(()) => {
                self.show_delete_confirm = false;
                self.show_context = false;
                self.context_root = None;
                self.reload_instances();
            }
            Err(error) => self.status = format!("删除失败：{error}"),
        }
        cx.notify();
    }

    fn clone_context_instance(&mut self, cx: &mut Context<Self>) {
        let Some(instance) = self.context_instance() else {
            return;
        };
        match self.service.clone_instance(instance) {
            Ok(clone) => {
                self.selected_id = Some(instance_key(&clone));
                self.show_context = false;
                self.reload_instances();
                self.status = format!("已复制实例：{}", clone.name());
            }
            Err(error) => self.status = format!("复制实例失败：{error}"),
        }
        cx.notify();
    }

    fn set_context_icon(&mut self, icon: String, cx: &mut Context<Self>) {
        let Some(instance) = self.context_instance() else {
            return;
        };
        match self.service.set_instance_icon(instance, icon) {
            Ok(()) => self.status = "实例图标已更新".to_string(),
            Err(error) => self.status = format!("更新图标失败：{error}"),
        }
        self.reload_instances();
        cx.notify();
    }

    fn maybe_startup_launch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.startup_launch.take() else {
            return;
        };
        let found = self
            .instances
            .iter()
            .find(|instance| instance_key(instance) == id || instance.name() == id)
            .cloned();
        if let Some(instance) = found {
            self.selected_id = Some(instance_key(&instance));
            self.launch_or_stop(window, cx);
        } else {
            self.status = format!("--launch 未找到实例：{id}");
        }
    }

    fn refresh_accounts(&mut self) {
        self.accounts = self.service.accounts();
        self.active_id = self
            .service
            .active_account()
            .map(|account| account.id.clone());
    }

    fn reload_instances(&mut self) {
        self.instances = InstanceStore::new(self.service.paths().instances_dir())
            .list()
            .unwrap_or_default();
        let exists = self
            .selected_id
            .as_deref()
            .map(|id| {
                self.instances
                    .iter()
                    .any(|instance| instance_key(instance) == id)
            })
            .unwrap_or(false);
        if !exists {
            self.selected_id = self.instances.first().map(instance_key);
        }
    }

    fn selected_instance(&self) -> Option<&Instance> {
        let selected = self.selected_id.as_deref()?;
        self.instances
            .iter()
            .find(|instance| instance_key(instance) == selected)
    }

    fn selected_name(&self) -> String {
        self.selected_instance()
            .map(|instance| instance.name().to_string())
            .unwrap_or_else(|| "未选择实例".to_string())
    }

    fn filtered_instances(&self) -> Vec<Instance> {
        self.instances.to_vec()
    }

    fn instance_groups(&self) -> Vec<(String, usize)> {
        let mut counts: HashMap<String, usize> = HashMap::new();
        for instance in &self.instances {
            let group = instance
                .config()
                .group
                .as_deref()
                .map(str::trim)
                .filter(|group| !group.is_empty())
                .unwrap_or("未分组")
                .to_string();
            *counts.entry(group).or_insert(0) += 1;
        }
        let mut groups: Vec<(String, usize)> = counts.into_iter().collect();
        groups.sort_by(|left, right| {
            (left.0 == "未分组")
                .cmp(&(right.0 == "未分组"))
                .then_with(|| left.0.cmp(&right.0))
        });
        groups
    }

    fn edit_instance_key(&self) -> Option<String> {
        let root = self.edit_root.as_ref()?;
        Instance::open(root)
            .ok()
            .map(|instance| instance_key(&instance))
    }

    fn current_edit_instance(&self) -> Option<Instance> {
        self.edit_root
            .as_ref()
            .and_then(|root| Instance::open(root).ok())
    }

    fn reload_local_mods(&mut self) {
        let Some(instance) = self.current_edit_instance() else {
            self.local_mods.clear();
            return;
        };
        match self.service.local_mods(&instance) {
            Ok(mods) => self.local_mods = mods,
            Err(error) => self.status = format!("读取本地模组失败：{error}"),
        }
    }

    fn active_name(&self) -> String {
        self.active_id
            .as_deref()
            .and_then(|id| self.accounts.iter().find(|account| account.id == id))
            .map(|account| account.username.clone())
            .unwrap_or_else(|| "未选择账号".to_string())
    }

    fn instance_label(&self, id: &str) -> String {
        self.instances
            .iter()
            .find(|instance| instance_key(instance) == id)
            .map(|instance| instance.name().to_string())
            .unwrap_or_else(|| id.to_string())
    }

    fn log_filter_label(&self) -> String {
        self.log_filter
            .as_deref()
            .map(|id| self.instance_label(id))
            .unwrap_or_else(|| "全部实例".to_string())
    }

    fn state_of(&self, instance: &Instance) -> InstanceState {
        self.states
            .get(&instance_key(instance))
            .copied()
            .unwrap_or_default()
    }

    fn selected_state(&self) -> InstanceState {
        self.selected_instance()
            .map(|instance| self.state_of(instance))
            .unwrap_or_default()
    }

    fn select_account(&mut self, id: &str, cx: &mut Context<Self>) {
        match self.service.set_active_account(id) {
            Ok(()) => {
                self.refresh_accounts();
                self.status = format!("已切换账号：{}", self.active_name());
            }
            Err(error) => self.status = format!("切换账号失败：{error}"),
        }
        self.show_accounts = false;
        cx.notify();
    }

    fn open_add_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_accounts = false;
        self.show_add_account = true;
        self.username_input.clear();
        self.active_field = Some(TextField::Username);
        window.focus(&self.text_focus, cx);
        cx.notify();
    }

    fn submit_account(&mut self, cx: &mut Context<Self>) {
        let username = self.username_input.trim().to_string();
        if username.is_empty() {
            self.status = "请输入角色名称".to_string();
            cx.notify();
            return;
        }
        match self.service.create_offline_account(&username) {
            Ok(account) => {
                self.refresh_accounts();
                self.status = format!("已添加离线角色 {}（{}）", account.username, account.uuid);
                self.show_add_account = false;
                self.username_input.clear();
                self.active_field = None;
            }
            Err(error) => self.status = format!("添加失败：{error}"),
        }
        cx.notify();
    }

    fn launch_or_stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(instance) = self.selected_instance().cloned() else {
            self.status = "请先选择一个实例".to_string();
            cx.notify();
            return;
        };
        let key = instance_key(&instance);
        let state = self.state_of(&instance);
        if state.is_busy() {
            if let Err(error) = self.service.stop_instance(&key) {
                self.status = format!("终止失败：{error}");
            }
            cx.notify();
            return;
        }

        let Some(account) = self.service.active_account() else {
            self.status = "请先添加或选择一个离线账号".to_string();
            self.open_add_account(window, cx);
            return;
        };

        match self.service.start_launch(instance, account) {
            Ok(()) => {
                match self.settings.after_launch {
                    AfterLaunch::ShowLogs => self.show_logs = true,
                    AfterLaunch::Minimize => window.minimize_window(),
                    AfterLaunch::Keep => {}
                }
                self.log_filter = Some(key);
                self.show_log_filter = false;
                self.log_scroll.scroll_to_bottom();
            }
            Err(error) => self.status = format!("无法启动：{error}"),
        }
        cx.notify();
    }

    fn open_folder(&mut self, game_dir: bool, cx: &mut Context<Self>) {
        let Some(instance) = self.selected_instance() else {
            self.status = "请先选择一个实例".to_string();
            cx.notify();
            return;
        };
        let path = if game_dir {
            instance.minecraft_dir()
        } else {
            instance.root().to_path_buf()
        };
        match open_path(&path) {
            Ok(()) => self.status = format!("已打开：{}", path.display()),
            Err(error) => self.status = format!("打开文件夹失败：{error}"),
        }
        cx.notify();
    }

    fn open_add_instance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_add_instance = true;
        self.show_accounts = false;
        self.add_name.clear();
        self.add_group.clear();
        self.add_search.clear();
        self.add_release_only = true;
        self.add_selected_version = None;
        self.add_loader = LoaderChoice::Vanilla;
        self.add_loader_versions.clear();
        self.add_loader_state = VersionsState::Idle;
        self.add_loader_selected = None;
        self.active_field = Some(TextField::AddName);
        if !matches!(
            self.versions_state,
            VersionsState::Loaded | VersionsState::Loading
        ) {
            self.reload_versions(cx);
        }
        window.focus(&self.text_focus, cx);
        cx.notify();
    }

    fn reload_versions(&mut self, cx: &mut Context<Self>) {
        self.versions_state = VersionsState::Loading;
        self.service.load_versions();
        self.status = "正在获取版本清单…".to_string();
        cx.notify();
    }

    fn filtered_versions(&self) -> Vec<VersionOption> {
        let query = self.add_search.trim().to_lowercase();
        self.add_versions
            .iter()
            .filter(|version| {
                (!self.add_release_only || version.release)
                    && (query.is_empty() || version.id.to_lowercase().contains(&query))
            })
            .cloned()
            .collect()
    }

    fn choose_version(&mut self, id: &str, cx: &mut Context<Self>) {
        self.add_selected_version = Some(id.to_string());
        if self.add_name.trim().is_empty() {
            self.add_name = id.to_string();
        }
        self.add_loader_versions.clear();
        self.add_loader_selected = None;
        if self.add_loader != LoaderChoice::Vanilla {
            self.reload_add_loader_versions(cx);
        }
        cx.notify();
    }

    fn choose_loader(&mut self, choice: LoaderChoice, cx: &mut Context<Self>) {
        if self.add_loader == choice {
            return;
        }
        self.add_loader = choice;
        self.add_loader_versions.clear();
        self.add_loader_selected = None;
        self.add_loader_state = VersionsState::Idle;
        if choice != LoaderChoice::Vanilla {
            self.reload_add_loader_versions(cx);
        }
        cx.notify();
    }

    fn reload_add_loader_versions(&mut self, cx: &mut Context<Self>) {
        let Some(kind) = self.add_loader.kind() else {
            return;
        };
        let Some(game) = self.add_selected_version.clone() else {
            return;
        };
        self.add_loader_state = VersionsState::Loading;
        self.add_loader_selected = None;
        self.service.load_loader_versions(kind, &game);
        self.status = format!("正在获取 {} 加载器版本…", self.add_loader.label());
        cx.notify();
    }

    fn filtered_loader_versions(&self) -> Vec<LoaderVersion> {
        self.add_loader_versions
            .iter()
            .filter(|version| !self.add_loader_stable_only || version.stable)
            .cloned()
            .collect()
    }

    fn run_mod_search(&mut self, cx: &mut Context<Self>) {
        let Some(instance) = self.current_edit_instance() else {
            return;
        };
        let query = self.mod_search_query.trim().to_string();
        if query.is_empty() {
            self.status = "请输入 Modrinth 搜索关键词".to_string();
            cx.notify();
            return;
        }
        self.mod_search_loading = true;
        self.mod_search_results.clear();
        self.mod_install_status = None;
        self.service.search_mods(instance, query.clone());
        self.status = format!("正在搜索 Modrinth：{query}");
        cx.notify();
    }

    fn install_mod(&mut self, project_id: &str, cx: &mut Context<Self>) {
        let Some(instance) = self.current_edit_instance() else {
            return;
        };
        self.mod_install_status = Some("正在安装（含必需依赖）…".to_string());
        self.service.install_mod(instance, project_id.to_string());
        self.status = "正在安装 Modrinth 模组…".to_string();
        cx.notify();
    }

    fn toggle_local_mod(&mut self, path: &Path, enabled: bool, cx: &mut Context<Self>) {
        let Some(instance) = self.current_edit_instance() else {
            return;
        };
        match self.service.set_local_mod_enabled(&instance, path, enabled) {
            Ok(new_path) => {
                self.status = format!(
                    "已{}：{}",
                    if enabled { "启用" } else { "禁用" },
                    new_path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default()
                );
                self.reload_local_mods();
            }
            Err(error) => self.status = format!("模组操作失败：{error}"),
        }
        cx.notify();
    }

    fn delete_local_mod(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(instance) = self.current_edit_instance() else {
            return;
        };
        match self.service.delete_local_mod(&instance, path) {
            Ok(()) => {
                self.status = "已删除模组".to_string();
                self.reload_local_mods();
            }
            Err(error) => self.status = format!("删除模组失败：{error}"),
        }
        cx.notify();
    }

    fn create_instance(&mut self, cx: &mut Context<Self>) {
        let name = self.add_name.trim().to_string();
        let Some(version) = self.add_selected_version.clone() else {
            self.status = "请选择一个 Minecraft 版本".to_string();
            cx.notify();
            return;
        };
        if name.is_empty() {
            self.status = "请输入实例名称".to_string();
            self.active_field = Some(TextField::AddName);
            cx.notify();
            return;
        }
        let created = if self.add_loader == LoaderChoice::Vanilla {
            self.service.create_instance(&name, &version, None)
        } else {
            let Some(loader_version) = self.add_loader_selected.clone() else {
                self.status = format!("请选择 {} 加载器版本", self.add_loader.label());
                cx.notify();
                return;
            };
            self.service.create_modded_instance(
                &name,
                &version,
                None,
                self.add_loader.kind().expect("非原版加载器"),
                &loader_version,
            )
        };
        match created {
            Ok(instance) => {
                self.reload_instances();
                self.selected_id = Some(instance_key(&instance));
                let loader_label = match self.add_loader {
                    LoaderChoice::Vanilla => "原版".to_string(),
                    choice => format!(
                        "{} {}",
                        choice.label(),
                        self.add_loader_selected.clone().unwrap_or_default()
                    ),
                };
                self.status = format!("已创建实例「{name}」（{version} · {loader_label}）");
                self.page = Page::Instances;
                self.show_add_instance = false;
                self.active_field = None;
            }
            Err(error) => self.status = format!("创建实例失败：{error}"),
        }
        cx.notify();
    }

    fn open_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(instance) = self.selected_instance().cloned() else {
            self.status = "请先选择一个实例".to_string();
            cx.notify();
            return;
        };
        let config = instance.config();
        self.edit_root = Some(instance.root().to_path_buf());
        self.edit_name = instance.name().to_string();
        self.edit_group = config.group.clone().unwrap_or_default();
        self.edit_min = config.min_mem_alloc_mb.to_string();
        self.edit_max = config.max_mem_alloc_mb.to_string();
        self.edit_jvm = launcher_core::instance::join_shell_like(&config.jvm_args);
        self.edit_java_path = config.java_path.clone();
        self.page = Page::Detail;
        self.detail_tab = DetailTab::Overview;
        self.show_edit = false;
        self.show_accounts = false;
        self.edit_tab = EditTab::Settings;
        self.mod_search_query.clear();
        self.mod_search_results.clear();
        self.mod_install_status = None;
        self.reload_local_mods();
        self.refresh_content();
        self.active_field = Some(TextField::EditName);
        if self.java_options.is_empty() && !self.java_loading {
            self.java_loading = true;
            self.service.detect_java();
        }
        window.focus(&self.text_focus, cx);
        cx.notify();
    }

    fn save_edit(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.edit_root.clone() else {
            return;
        };
        let name = self.edit_name.trim().to_string();
        if name.is_empty() {
            self.status = "实例名称不能为空".to_string();
            cx.notify();
            return;
        }
        let min: u32 = match self.edit_min.trim().parse() {
            Ok(value) => value,
            Err(_) => {
                self.status = "最小内存必须是正整数（MB）".to_string();
                cx.notify();
                return;
            }
        };
        let max: u32 = match self.edit_max.trim().parse() {
            Ok(value) => value,
            Err(_) => {
                self.status = "最大内存必须是正整数（MB）".to_string();
                cx.notify();
                return;
            }
        };
        let mut instance = match Instance::open(&root) {
            Ok(instance) => instance,
            Err(error) => {
                self.status = format!("读取实例失败：{error}");
                cx.notify();
                return;
            }
        };
        let jvm_args = split_shell_like(self.edit_jvm.trim());
        let java_path = self.edit_java_path.clone();
        {
            let config = instance.config_mut();
            config.name = name.clone();
            if let Err(error) = config.set_memory(min, max) {
                self.status = format!("保存内存设置失败：{error}");
                cx.notify();
                return;
            }
            config.override_java_args = !jvm_args.is_empty();
            config.jvm_args = jvm_args;
            config.java_path = java_path;
        }
        match self.service.save_instance(&instance) {
            Ok(()) => {
                self.reload_instances();
                self.status = format!("已保存实例「{name}」");
                self.show_edit = false;
                self.active_field = None;
            }
            Err(error) => self.status = format!("保存实例失败：{error}"),
        }
        cx.notify();
    }

    fn choose_java(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        self.edit_java_path = path;
        cx.notify();
    }

    fn modal_key(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        match key {
            "escape" => {
                self.close_all_modals(cx);
                return;
            }
            "backspace" => {
                if let Some(field) = self.active_field {
                    if let Some(text) = self.field_mut(field) {
                        text.pop();
                    }
                }
            }
            "enter" => {
                if self.show_add_account {
                    self.submit_account(cx);
                } else if self.show_add_instance {
                    self.create_instance(cx);
                } else if self.show_edit {
                    if self.edit_tab == EditTab::Mods
                        && self.active_field == Some(TextField::ModQuery)
                    {
                        self.run_mod_search(cx);
                    } else {
                        self.save_edit(cx);
                    }
                }
                return;
            }
            "space" => {
                self.push_char(' ');
            }
            _ => {
                if let Some(character) = event.keystroke.key_char.as_ref() {
                    for character in character.chars() {
                        if !character.is_control() {
                            self.push_char(character);
                        }
                    }
                }
            }
        }
        cx.notify();
    }

    fn field_mut(&mut self, field: TextField) -> Option<&mut String> {
        match field {
            TextField::Username => Some(&mut self.username_input),
            TextField::AddName => Some(&mut self.add_name),
            TextField::AddGroup => Some(&mut self.add_group),
            TextField::AddSearch => Some(&mut self.add_search),
            TextField::EditName => Some(&mut self.edit_name),
            TextField::EditGroup => Some(&mut self.edit_group),
            TextField::EditMin => Some(&mut self.edit_min),
            TextField::EditMax => Some(&mut self.edit_max),
            TextField::EditJvm => Some(&mut self.edit_jvm),
            TextField::ModQuery => Some(&mut self.mod_search_query),
            TextField::PackQuery => Some(&mut self.pack_query),
            TextField::SettingsJvm => Some(&mut self.settings_jvm),
            TextField::ContentQuery => Some(&mut self.content_query),
        }
    }

    fn push_char(&mut self, character: char) {
        let Some(field) = self.active_field else {
            return;
        };
        let memory = matches!(field, TextField::EditMin | TextField::EditMax);
        if memory && !character.is_ascii_digit() {
            return;
        }
        let max = match field {
            TextField::Username => 32,
            TextField::EditJvm => 800,
            TextField::EditMin | TextField::EditMax => 6,
            _ => 64,
        };
        if let Some(text) = self.field_mut(field) {
            if text.chars().count() < max {
                text.push(character);
            }
        }
    }

    fn text_field(
        &mut self,
        label: &str,
        field: TextField,
        placeholder: &str,
        value: &str,
        cx: &mut Context<Self>,
    ) -> Div {
        let active = self.active_field == Some(field);
        let muted = value.is_empty();
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme_muted()))
                    .child(label.to_string()),
            )
            .child(
                div()
                    .id(SharedString::from(format!("field-{field:?}")))
                    .h(px(34.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .rounded_md()
                    .bg(rgb(theme_surface()))
                    .border_1()
                    .border_color(if active {
                        rgb(theme_accent())
                    } else {
                        rgb(theme_line())
                    })
                    .text_sm()
                    .text_color(if muted {
                        rgb(theme_muted())
                    } else {
                        rgb(theme_ink())
                    })
                    .cursor_text()
                    .child(if muted {
                        placeholder.to_string()
                    } else {
                        value.to_string()
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.active_field = Some(field);
                        window.focus(&this.text_focus, cx);
                        cx.notify();
                    })),
            )
    }

    fn toolbar_button(
        label: impl Into<SharedString>,
        tone: ButtonTone,
        cx: &mut Context<Self>,
        handler: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> impl IntoElement {
        let label = label.into();
        let id = SharedString::from(format!("toolbar-{label}"));
        let base = div()
            .id(id)
            .h(px(32.))
            .px(px(14.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .text_sm()
            .cursor_pointer()
            .child(label.clone());

        let styled = match tone {
            ButtonTone::Primary => base
                .bg(rgb(theme_accent()))
                .text_color(rgb(theme_on_accent()))
                .hover(|style| style.bg(rgb(theme_accent_dark()))),
            ButtonTone::Danger => base
                .bg(rgb(theme_danger()))
                .text_color(rgb(theme_on_accent()))
                .hover(|style| style.bg(rgb(theme_danger_dark()))),
            ButtonTone::Secondary => base
                .bg(rgb(theme_surface()))
                .text_color(rgb(theme_ink()))
                .border_1()
                .border_color(rgb(theme_line()))
                .hover(|style| style.bg(rgb(theme_control_hover()))),
        };

        styled.on_click(cx.listener(move |this, _, window, cx| {
            handler(this, window, cx);
            cx.notify();
        }))
    }

    fn toolbar(&mut self, cx: &mut Context<Self>) -> Div {
        let account_label = format!("{}  ▾", self.active_name());
        let state = self.selected_state();
        let (launch_label, launch_tone) = if state.is_busy() {
            ("终止", ButtonTone::Danger)
        } else {
            ("启动", ButtonTone::Primary)
        };
        let log_count = self.log_info + self.log_warn + self.log_error;

        div()
            .h(px(58.))
            .px(px(18.))
            .flex()
            .items_center()
            .justify_between()
            .bg(rgb(theme_surface()))
            .border_b_1()
            .border_color(rgb(theme_line()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .size(px(30.))
                            .rounded_md()
                            .bg(rgb(theme_accent_dark()))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(rgb(theme_on_accent()))
                            .text_sm()
                            .child("nm"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .child("nmcl"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme_muted()))
                                    .child("Minecraft 启动器"),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(Self::toolbar_button(
                        launch_label,
                        launch_tone,
                        cx,
                        |this, window, cx| this.launch_or_stop(window, cx),
                    ))
                    .child(Self::toolbar_button(
                        "编辑",
                        ButtonTone::Secondary,
                        cx,
                        |this, window, cx| this.open_edit(window, cx),
                    ))
                    .child(Self::toolbar_button(
                        "文件夹",
                        ButtonTone::Secondary,
                        cx,
                        |this, _, cx| this.open_folder(false, cx),
                    ))
                    .child(Self::toolbar_button(
                        "导出",
                        ButtonTone::Secondary,
                        cx,
                        |this, window, cx| this.export_selected(window, cx),
                    ))
                    .child(Self::toolbar_button(
                        "整合包",
                        ButtonTone::Secondary,
                        cx,
                        |this, _, cx| this.open_packs(cx),
                    ))
                    .child(Self::toolbar_button(
                        "添加实例",
                        ButtonTone::Secondary,
                        cx,
                        |this, window, cx| this.open_add_instance(window, cx),
                    ))
                    .child(Self::toolbar_button(
                        format!("日志 {log_count}"),
                        ButtonTone::Secondary,
                        cx,
                        |this, _, cx| {
                            this.show_logs = !this.show_logs;
                            if this.show_logs {
                                this.log_scroll.scroll_to_bottom();
                            }
                            cx.notify();
                        },
                    ))
                    .child(Self::toolbar_button(
                        account_label,
                        ButtonTone::Secondary,
                        cx,
                        |this, _, cx| {
                            this.show_accounts = !this.show_accounts;
                            this.show_add_account = false;
                            cx.notify();
                        },
                    ))
                    .child(Self::toolbar_button(
                        "设置",
                        ButtonTone::Secondary,
                        cx,
                        |this, _, cx| this.open_settings(cx),
                    )),
            )
    }

    fn sidebar(&mut self, cx: &mut Context<Self>) -> Div {
        let item = |label: &str, selected: bool, count: usize| {
            let base = div()
                .id(SharedString::from(format!("side-{label}")))
                .h(px(32.))
                .px(px(10.))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .rounded_md()
                .text_sm()
                .cursor_pointer()
                .child(div().truncate().child(label.to_string()))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme_muted()))
                        .child(count.to_string()),
                );
            if selected {
                base.bg(rgb(theme_selected()))
                    .text_color(rgb(theme_selected_text()))
            } else {
                base.text_color(rgb(theme_text_secondary()))
                    .hover(|style| style.bg(rgb(theme_control_hover())))
            }
        };

        let groups = self.instance_groups();
        let mut sidebar = div()
            .w(px(196.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .p(px(12.))
            .bg(rgb(theme_sidebar()))
            .border_r_1()
            .border_color(rgb(theme_line()))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme_muted()))
                    .px(px(10.))
                    .pt(px(6.))
                    .child("实例"),
            )
            .child(
                item(
                    "全部实例",
                    self.group_filter == GroupFilter::All,
                    self.instances.len(),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.group_filter = GroupFilter::All;
                    this.selected_id = this.filtered_instances().first().map(instance_key);
                    this.status = format!("共 {} 个实例", this.instances.len());
                    cx.notify();
                })),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme_muted()))
                    .px(px(10.))
                    .pt(px(14.))
                    .child("分组"),
            );

        if groups.is_empty() {
            sidebar = sidebar.child(
                div()
                    .px(px(10.))
                    .py(px(6.))
                    .text_xs()
                    .text_color(rgb(theme_muted()))
                    .child("暂无分组"),
            );
        }

        for (group, count) in groups {
            let filter = if group == "未分组" {
                GroupFilter::Ungrouped
            } else {
                GroupFilter::Named(group.clone())
            };
            let selected = self.group_filter == filter;
            let label_for_status = group.clone();
            sidebar = sidebar.child(item(&group, selected, count).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.group_filter = filter.clone();
                    this.selected_id = this.filtered_instances().first().map(instance_key);
                    this.status = format!("分组「{label_for_status}」：{count} 个实例");
                    cx.notify();
                },
            )));
        }

        sidebar.child(div().flex_1()).child(
            div()
                .px(px(10.))
                .py(px(8.))
                .rounded_md()
                .bg(rgb(theme_surface()))
                .border_1()
                .border_color(rgb(theme_line()))
                .text_xs()
                .text_color(rgb(theme_muted()))
                .child(format!("离线模式 · {}", self.service.mirror().label())),
        )
    }

    fn instance_grid(&mut self, cx: &mut Context<Self>) -> Div {
        let filtered = self.filtered_instances();
        if self.instances.is_empty() {
            return div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .text_color(rgb(theme_muted()))
                .child(
                    div()
                        .text_xl()
                        .text_color(rgb(theme_ink()))
                        .child("还没有实例"),
                )
                .child(
                    div()
                        .text_sm()
                        .child("点击本页右上角「新建实例」从官方版本清单创建一个"),
                );
        }
        if filtered.is_empty() {
            return div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .text_color(rgb(theme_muted()))
                .child(
                    div()
                        .text_xl()
                        .text_color(rgb(theme_ink()))
                        .child("该分组暂无实例"),
                )
                .child(div().text_sm().child("切换左侧「全部实例」查看全部"));
        }

        let mut grid = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .w_full()
            .max_w(px(900.))
            .mx_auto();
        let instances = filtered;
        for (index, instance) in instances.iter().enumerate() {
            let key = instance_key(instance);
            let selected = self.selected_id.as_deref() == Some(key.as_str());
            let state = self.state_of(instance);
            let name = instance.name().to_string();
            let version = instance
                .minecraft_version()
                .unwrap_or("未知版本")
                .to_string();
            let loader = match instance.loader_version() {
                Some(version) if instance.loader().is_modded() => {
                    format!("{} {}", instance.loader().display_name(), version)
                }
                _ => instance.loader().display_name().to_string(),
            };
            let icon_key = match instance.config().icon_key.as_str() {
                "" | "default" => match instance.loader() {
                    ModLoaderKind::Fabric | ModLoaderKind::Quilt => "fabric",
                    ModLoaderKind::Forge => "forge",
                    ModLoaderKind::NeoForge => "neoforge",
                    _ => "grass",
                }
                .to_string(),
                key => key.to_string(),
            };
            let busy = state.is_busy();
            let hover_key = format!("instance-{key}");
            let hovered = self.hover_key.as_deref() == Some(hover_key.as_str());
            let leaving = self.leaving_key.as_deref() == Some(hover_key.as_str());

            let launch_label = if busy { "终止" } else { "启动" };
            let launch_style = if busy {
                ButtonTone::Danger
            } else {
                ButtonTone::Primary
            };

            let card = div()
                .id(SharedString::from(format!("instance-{index}")))
                .w_full()
                .px(px(16.))
                .py(px(12.))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(14.))
                .rounded(px(10.))
                .bg(rgb(theme_surface()))
                .border_1()
                .border_color(if selected {
                    rgb(theme_accent())
                } else {
                    rgb(theme_line())
                })
                .shadow_sm()
                .hover(|style| style.shadow_md().border_color(rgb(theme_accent())))
                .cursor_pointer()
                .relative()
                .when(hovered || leaving, |el| {
                    el.child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(px(10.))
                            .bg(rgb(theme_selected()))
                            .with_animation(
                                SharedString::from(format!("instance-hover-{hover_key}-{hovered}")),
                                Animation::new(Duration::from_millis(150)),
                                move |el, delta| {
                                    el.opacity(if hovered { delta } else { 1.0 - delta })
                                },
                            ),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex()
                                .flex_1()
                                .min_w_0()
                                .items_center()
                                .gap(px(8.))
                                .child(instance_icon_badge(&icon_key, instance.root()))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_base()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .child(name.clone()),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .px(px(6.))
                                .py(px(2.))
                                .rounded_sm()
                                .bg(if selected {
                                    rgb(theme_selected())
                                } else {
                                    rgb(theme_control())
                                })
                                .text_xs()
                                .text_color(if selected {
                                    rgb(theme_accent_dark())
                                } else {
                                    rgb(theme_muted())
                                })
                                .child(version.clone()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_xs()
                        .text_color(rgb(theme_muted()))
                        .child(loader.clone())
                        .child("·")
                        .child(state.label()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(card_button(
                            launch_label,
                            launch_style,
                            SharedString::from(format!("launch-{index}")),
                            cx,
                            {
                                let instance = instance.clone();
                                move |this, window, cx| {
                                    this.selected_id = Some(instance_key(&instance));
                                    this.launch_or_stop(window, cx);
                                }
                            },
                        ))
                        .child(card_button(
                            "编辑",
                            ButtonTone::Secondary,
                            SharedString::from(format!("edit-{index}")),
                            cx,
                            {
                                let instance = instance.clone();
                                move |this, window, cx| {
                                    this.selected_id = Some(instance_key(&instance));
                                    let _ = window;
                                    this.open_edit(window, cx);
                                }
                            },
                        )),
                );

            let context_instance = instance.clone();
            let click_instance = instance.clone();
            let hover_entity = cx.entity().downgrade();
            let hover_name = hover_key.clone();
            grid = grid.child(
                card.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _, _, cx| {
                        this.open_context_menu(context_instance.clone(), cx);
                    }),
                )
                .on_hover(move |hovered, _window, app| {
                    let _ = hover_entity.update(app, |this, cx| {
                        this.set_hover_key(hover_name.clone(), *hovered, cx);
                    });
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.selected_id = Some(instance_key(&click_instance));
                    cx.notify();
                })),
            );
        }
        grid
    }

    fn nav_sidebar(&mut self, cx: &mut Context<Self>) -> Div {
        let instances = self.instances.len();
        let logs = self.logs.borrow().len();
        let accounts = self.accounts.len();
        let active = self.active_name();
        let initial = active
            .chars()
            .next()
            .map(|ch| ch.to_string())
            .unwrap_or_else(|| "?".to_string());
        let mut nav = div().flex().flex_col().gap(px(2.));
        let items = [
            (
                Page::Instances,
                "游戏实例",
                Icon::Gamepad,
                instances,
                Page::Instances,
            ),
            (
                Page::Accounts,
                "账号管理",
                Icon::User,
                accounts,
                Page::Accounts,
            ),
            (Page::Logs, "运行日志", Icon::Terminal, logs, Page::Logs),
            (Page::Settings, "全局设置", Icon::Sliders, 0, Page::Settings),
        ];
        for (page, label, icon, count, active_page) in items {
            let selected = self.page == active_page
                || (matches!(page, Page::Instances) && self.page == Page::Detail);
            let id = format!("nav-{label}");
            let mut row = div()
                .id(SharedString::from(id))
                .h(px(38.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded_md()
                .text_sm()
                .cursor_pointer()
                .text_color(if selected {
                    rgb(theme_ink())
                } else {
                    rgb(theme_text_secondary())
                })
                .hover(|style| style.bg(rgb(theme_control_hover())))
                .active(|style| style.opacity(0.85))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.page = page;
                    this.show_add_instance = false;
                    this.show_settings = false;
                    this.show_edit = false;
                    this.active_field = None;
                    cx.notify();
                }));
            if selected {
                row = row
                    .bg(rgb(theme_selected()))
                    .child(
                        div()
                            .w(px(3.))
                            .h(px(18.))
                            .rounded_full()
                            .bg(rgb(theme_accent()))
                            .with_animation(
                                SharedString::from(format!("nav-pill-{}", page as u8)),
                                Animation::new(Duration::from_millis(200)),
                                |el, delta| el.opacity(delta).h(px(18. * delta)),
                            ),
                    )
                    .child(icon.render(16., theme_accent_dark()))
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .text_color(rgb(theme_accent_dark()))
                            .child(label),
                    )
                    .when(count > 0, |row| {
                        row.child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme_muted()))
                                .child(count.to_string()),
                        )
                    });
            } else {
                row = row
                    .child(div().w(px(3.)).h(px(18.)))
                    .child(icon.render(16., theme_text_secondary()))
                    .child(div().flex_1().text_sm().child(label))
                    .when(count > 0, |row| {
                        row.child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme_muted()))
                                .child(count.to_string()),
                        )
                    });
            }
            nav = nav.child(row);
        }

        div()
            .w(px(248.))
            .h_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(14.))
            .bg(rgb(theme_sidebar()))
            .border_r_1()
            .border_color(rgb(theme_line()))
            .child(
                div()
                    .p(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .rounded_lg()
                    .bg(rgb(theme_surface()))
                    .border_1()
                    .border_color(rgb(theme_line()))
                    .child(
                        div()
                            .size(px(34.))
                            .rounded_full()
                            .bg(rgb(theme_accent()))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_sm()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(theme_on_accent()))
                            .child(initial),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(active),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme_muted()))
                                    .child("离线账号"),
                            ),
                    )
                    .child(
                        div()
                            .px(px(6.))
                            .py(px(2.))
                            .rounded_sm()
                            .bg(rgb(theme_selected()))
                            .text_color(rgb(theme_selected_text()))
                            .text_xs()
                            .child("离线"),
                    ),
            )
            .child(nav)
            .child(div().flex_1())
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme_muted()))
                    .child(format!(
                        "{} · {}",
                        self.service.mirror().label(),
                        if theme::kind() == ThemeKind::Dark {
                            "深色"
                        } else if theme::kind() == ThemeKind::HighContrast {
                            "高对比度"
                        } else {
                            "浅色"
                        }
                    )),
            )
    }

    fn crumb_label(&self) -> String {
        match self.page {
            Page::Instances => "游戏实例".to_string(),
            Page::Accounts => "账号管理".to_string(),
            Page::Logs => "运行日志".to_string(),
            Page::Settings => "全局设置".to_string(),
            Page::Detail => {
                let name = self
                    .current_edit_instance()
                    .map(|instance| instance.name().to_string())
                    .unwrap_or_else(|| self.selected_name());
                format!("游戏实例 / {name}")
            }
        }
    }

    fn titlebar(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Div {
        let crumb = self.crumb_label();
        let drag = |el: Div| {
            el.on_mouse_down(MouseButton::Left, |_, window, _| {
                window.start_window_move();
            })
        };

        let control = |id: &'static str, icon: Icon, danger: bool| {
            let mut button = div()
                .id(id)
                .w(px(42.))
                .h(px(42.))
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(theme_text_secondary()))
                .cursor_pointer()
                .active(|style| style.opacity(0.7))
                .child(icon.render(14., theme_text_secondary()));
            button = if danger {
                button
                    .hover(|style| style.bg(rgb(theme_danger())).text_color(rgb(0xffffff)))
                    .on_click(|_, window, _| window.remove_window())
            } else {
                button.hover(|style| style.bg(rgb(theme_control_hover())))
            };
            button
        };

        div()
            .h(px(42.))
            .w_full()
            .flex()
            .items_center()
            .bg(rgb(theme_bg()))
            .border_b_1()
            .border_color(rgb(theme_line_soft()))
            .child(drag(
                div()
                    .w(px(248.))
                    .h_full()
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .bg(rgb(theme_sidebar()))
                    .border_r_1()
                    .border_color(rgb(theme_line_soft()))
                    .child(
                        div()
                            .size(px(24.))
                            .rounded_md()
                            .bg(rgb(theme_accent_dark()))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(Icon::Box.render(15., theme_on_accent())),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::BOLD)
                            .child("NMCL"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme_muted()))
                            .child("Minecraft Launcher"),
                    ),
            ))
            .child(drag(
                div()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .px(px(18.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(Icon::Layers.render(14., theme_muted()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme_muted()))
                            .truncate()
                            .child(crumb),
                    ),
            ))
            .child(
                div()
                    .h_full()
                    .flex()
                    .items_center()
                    .child(
                        control("win-minimize", Icon::Minus, false).on_click(cx.listener(
                            |_this, _, window, _cx| {
                                window.minimize_window();
                            },
                        )),
                    )
                    .child(
                        control("win-maximize", Icon::Square, false).on_click(cx.listener(
                            |_this, _, window, _cx| {
                                window.zoom_window();
                            },
                        )),
                    )
                    .child(control("win-close", Icon::X, true)),
            )
    }

    fn topbar(&mut self, cx: &mut Context<Self>) -> Div {
        let (crumb, title) = match self.page {
            Page::Instances => ("游戏实例".to_string(), "游戏实例".to_string()),
            Page::Accounts => ("账号管理".to_string(), "账号管理".to_string()),
            Page::Logs => ("运行日志".to_string(), "运行日志".to_string()),
            Page::Settings => ("全局设置".to_string(), "全局设置".to_string()),
            Page::Detail => {
                let name = self
                    .current_edit_instance()
                    .map(|instance| instance.name().to_string())
                    .unwrap_or_else(|| self.selected_name());
                (format!("游戏实例 > {name}"), name)
            }
        };
        let hint = if self.page == Page::Detail {
            title
        } else {
            format!("Phase 6A · {}", self.service.mirror().label())
        };
        div()
            .h(px(52.))
            .px(px(20.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .bg(rgb(theme_surface()))
            .border_b_1()
            .border_color(rgb(theme_line()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(self.page == Page::Detail, |row| {
                        row.child(
                            div()
                                .id("breadcrumb-back")
                                .px(px(9.))
                                .h(px(26.))
                                .flex()
                                .items_center()
                                .rounded_md()
                                .bg(rgb(theme_control()))
                                .text_sm()
                                .cursor_pointer()
                                .hover(|style| style.bg(rgb(theme_control_hover())))
                                .child("←")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.page = Page::Instances;
                                    cx.notify();
                                })),
                        )
                    })
                    .child(div().text_sm().text_color(rgb(theme_muted())).child(crumb)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().text_xs().text_color(rgb(theme_muted())).child(hint))
                    .when(self.page == Page::Detail, |row| {
                        row.child(
                            div()
                                .id("detail-launch")
                                .px(px(14.))
                                .h(px(30.))
                                .flex()
                                .items_center()
                                .rounded_md()
                                .bg(rgb(theme_accent()))
                                .text_color(rgb(theme_on_accent()))
                                .text_sm()
                                .cursor_pointer()
                                .hover(|style| style.opacity(0.9))
                                .active(|style| style.opacity(0.8))
                                .child("启动")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.launch_or_stop(window, cx);
                                })),
                        )
                    }),
            )
    }

    fn page_content(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let body = match self.page {
            Page::Instances => self.instances_page(cx),
            Page::Accounts => self.accounts_page(cx),
            Page::Logs => self.logs_page(cx),
            Page::Settings => self.settings_page(cx),
            Page::Detail => self.detail_page(cx),
        };
        let key = match self.page {
            Page::Detail => 100 + self.detail_tab.index() as u8,
            other => other as u8,
        };
        let max_width = match self.page {
            Page::Instances => 1400.,
            Page::Logs => 900.,
            Page::Detail | Page::Accounts | Page::Settings => 760.,
        };
        div()
            .id("page-scroll")
            .flex_1()
            .overflow_y_scroll()
            .child(
                div()
                    .max_w(px(max_width))
                    .w_full()
                    .mx_auto()
                    .p(px(20.))
                    .child(body.with_animation(
                        SharedString::from(format!("page-{key}")),
                        Animation::new(Duration::from_millis(240)),
                        |el, delta| el.opacity(delta).mt(px((1.0 - delta) * 14.0)),
                    )),
            )
            .into_any_element()
    }

    fn page_header(&self, title: &str, subtitle: String) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(3.))
            .child(
                div()
                    .text_2xl()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(title.to_string()),
            )
            .when(!subtitle.is_empty(), |header| {
                header.child(
                    div()
                        .text_sm()
                        .text_color(rgb(theme_muted()))
                        .child(subtitle),
                )
            })
    }

    fn instances_page(&mut self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .justify_between()
                    .gap(px(12.))
                    .child(self.page_header("游戏实例", String::new()))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .id("instances-create")
                                    .px(px(14.))
                                    .h(px(32.))
                                    .flex()
                                    .items_center()
                                    .rounded_md()
                                    .bg(rgb(theme_accent()))
                                    .text_color(rgb(theme_on_accent()))
                                    .text_sm()
                                    .cursor_pointer()
                                    .hover(|style| style.opacity(0.9))
                                    .active(|style| style.opacity(0.8))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(Icon::Plus.render(15., theme_on_accent()))
                                            .child("新建实例"),
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_add_instance(window, cx);
                                    })),
                            )
                            .child(self.secondary_action(
                                "导出",
                                "instances-export",
                                cx.listener(|this, _, window, cx| this.export_selected(window, cx)),
                            ))
                            .child(self.secondary_action(
                                "文件夹",
                                "instances-folder",
                                cx.listener(|this, _, _, cx| this.open_folder(false, cx)),
                            )),
                    ),
            )
            .child(self.instance_grid(cx))
    }

    fn secondary_action(
        &self,
        label: &'static str,
        id: &'static str,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        div()
            .id(id)
            .px(px(12.))
            .h(px(32.))
            .flex()
            .items_center()
            .rounded_md()
            .bg(rgb(theme_control()))
            .border_1()
            .border_color(rgb(theme_line()))
            .text_sm()
            .text_color(rgb(theme_text_secondary()))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme_control_hover())))
            .active(|style| style.opacity(0.85))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .children(
                        label_icon(label).map(|icon| icon.render(14., theme_text_secondary())),
                    )
                    .child(label),
            )
            .on_click(on_click)
            .into_any_element()
    }

    fn accounts_page(&mut self, cx: &mut Context<Self>) -> Div {
        let accounts = self.accounts.clone();
        let mut list = div().flex().flex_col().gap(px(8.));
        for account in accounts {
            let id = account.id.clone();
            let active = self.active_id.as_deref() == Some(account.id.as_str());
            let username = account.username.clone();
            let uuid = account.uuid.clone();
            let initial = username
                .chars()
                .next()
                .map(|ch| ch.to_string())
                .unwrap_or_else(|| "?".to_string());
            list = list.child(
                div()
                    .id(SharedString::from(format!("account-page-{}", account.id)))
                    .p(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .rounded_lg()
                    .bg(rgb(theme_surface()))
                    .border_1()
                    .border_color(if active {
                        rgb(theme_accent())
                    } else {
                        rgb(theme_line())
                    })
                    .hover(|style| style.bg(rgb(theme_surface_alt())))
                    .cursor_pointer()
                    .child(
                        div()
                            .size(px(40.))
                            .rounded_full()
                            .bg(if active {
                                rgb(theme_accent())
                            } else {
                                rgb(theme_control())
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_sm()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(if active {
                                rgb(theme_on_accent())
                            } else {
                                rgb(theme_ink())
                            })
                            .child(initial),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(username),
                            )
                            .child(div().text_xs().text_color(rgb(theme_muted())).child(uuid)),
                    )
                    .child(
                        div()
                            .px(px(8.))
                            .py(px(3.))
                            .rounded_sm()
                            .bg(rgb(theme_selected()))
                            .text_color(rgb(theme_selected_text()))
                            .text_xs()
                            .child(if active { "当前 · 离线" } else { "离线" }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_account(&id, cx);
                    })),
            );
        }
        let username = self.username_input.clone();
        let field = self.text_field(
            "角色名称",
            TextField::Username,
            "输入离线角色名…",
            &username,
            cx,
        );
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(self.page_header(
                "账号管理",
                format!(
                    "{} 个离线账号 · UUID 由角色名确定性生成",
                    self.accounts.len()
                ),
            ))
            .child(
                div()
                    .w_full()
                    .max_w(px(760.))
                    .p(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .rounded_lg()
                    .bg(rgb(theme_surface()))
                    .border_1()
                    .border_color(rgb(theme_line()))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("已有账号"),
                    )
                    .child(list),
            )
            .child(
                div()
                    .w_full()
                    .max_w(px(760.))
                    .p(px(14.))
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .gap(px(10.))
                    .rounded_lg()
                    .bg(rgb(theme_surface()))
                    .border_1()
                    .border_color(rgb(theme_line()))
                    .child(div().min_w(px(260.)).flex_1().child(field))
                    .child(
                        div()
                            .id("account-create")
                            .px(px(16.))
                            .h(px(34.))
                            .flex()
                            .items_center()
                            .rounded_md()
                            .bg(rgb(theme_accent()))
                            .text_color(rgb(theme_on_accent()))
                            .text_sm()
                            .cursor_pointer()
                            .hover(|style| style.opacity(0.9))
                            .active(|style| style.opacity(0.8))
                            .child("添加离线角色")
                            .on_click(cx.listener(|this, _, _, cx| this.submit_account(cx))),
                    ),
            )
    }

    fn logs_page(&mut self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(self.page_header(
                "运行日志",
                format!("{} 行 · 支持按实例过滤", self.logs.borrow().len()),
            ))
            .child(self.logs_panel(cx))
    }

    fn create_page(&mut self, cx: &mut Context<Self>) -> Div {
        let name = self.add_name.clone();
        let search = self.add_search.clone();
        let name_field = self.text_field(
            "实例名称",
            TextField::AddName,
            "例如 1.21.4 生存",
            &name,
            cx,
        );
        let search_field = self.text_field(
            "搜索版本",
            TextField::AddSearch,
            "输入版本号过滤…",
            &search,
            cx,
        );
        let release_only = self.add_release_only;
        let versions_state = self.versions_state.clone();
        let filtered = Rc::new(self.filtered_versions());
        let count = filtered.len();
        let selected_version = self.add_selected_version.clone();
        let entity = cx.entity().downgrade();
        let version_list = if count == 0 {
            div()
                .h(px(180.))
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(rgb(theme_muted()))
                .child(match &versions_state {
                    VersionsState::Loading => "正在获取版本清单…".to_string(),
                    VersionsState::Failed(message) => format!("加载失败：{message}"),
                    _ => "没有匹配的版本".to_string(),
                })
        } else {
            let rows = filtered.clone();
            let entity = entity.clone();
            let selected = selected_version.clone();
            div().h(px(180.)).child(
                uniform_list("create-version-list", count, move |range, _window, _app| {
                    let versions = rows.clone();
                    let entity = entity.clone();
                    let selected = selected.clone();
                    range
                        .map(|index| {
                            let option = versions[index].clone();
                            let id = option.id.clone();
                            let is_selected = selected.as_deref() == Some(id.as_str());
                            let entity = entity.clone();
                            div()
                                .id(SharedString::from(format!("create-version-{id}")))
                                .w_full()
                                .h(px(30.))
                                .px(px(10.))
                                .flex()
                                .items_center()
                                .justify_between()
                                .rounded_md()
                                .text_sm()
                                .when(is_selected, |row| {
                                    row.bg(rgb(theme_selected()))
                                        .text_color(rgb(theme_selected_text()))
                                })
                                .hover(|style| style.bg(rgb(theme_control_hover())))
                                .cursor_pointer()
                                .child(id.clone())
                                .child(div().text_xs().text_color(rgb(theme_muted())).child(
                                    format!(
                                            "{} · {}",
                                            option.version_type,
                                            option
                                                .release_time
                                                .get(..10)
                                                .unwrap_or(&option.release_time)
                                        ),
                                ))
                                .on_click(move |_, _, app| {
                                    let _ = entity.update(app, |this, cx| {
                                        this.choose_version(&id, cx);
                                    });
                                })
                        })
                        .collect::<Vec<_>>()
                })
                .h(px(180.)),
            )
        };

        let mut loader_chips = div().flex().flex_wrap().items_center().gap(px(6.));
        for (choice, label) in [
            (LoaderChoice::Vanilla, "原版"),
            (LoaderChoice::Fabric, "Fabric"),
            (LoaderChoice::Quilt, "Quilt"),
            (LoaderChoice::Forge, "Forge"),
            (LoaderChoice::NeoForge, "NeoForge"),
        ] {
            let selected = self.add_loader == choice;
            loader_chips = loader_chips.child(
                div()
                    .id(SharedString::from(format!("create-loader-{}", label)))
                    .px(px(12.))
                    .h(px(30.))
                    .flex()
                    .items_center()
                    .rounded_md()
                    .border_1()
                    .border_color(if selected {
                        rgb(theme_accent())
                    } else {
                        rgb(theme_line())
                    })
                    .bg(if selected {
                        rgb(theme_selected())
                    } else {
                        rgb(theme_control())
                    })
                    .text_sm()
                    .text_color(if selected {
                        rgb(theme_selected_text())
                    } else {
                        rgb(theme_text_secondary())
                    })
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme_control_hover())))
                    .active(|style| style.opacity(0.85))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.choose_loader(choice, cx);
                    })),
            );
        }

        let loader_versions = Rc::new(self.filtered_loader_versions());
        let loader_count = loader_versions.len();
        let loader_selected = self.add_loader_selected.clone();
        let loader_state = self.add_loader_state.clone();
        let entity = cx.entity().downgrade();
        let loader_list = if self.add_loader == LoaderChoice::Vanilla {
            div().into_any_element()
        } else if loader_count == 0 {
            div()
                .h(px(54.))
                .flex()
                .items_center()
                .text_xs()
                .text_color(rgb(theme_muted()))
                .child(match &loader_state {
                    VersionsState::Loading => "正在获取加载器版本…".to_string(),
                    VersionsState::Failed(message) => format!("加载失败：{message}"),
                    _ => "没有匹配的加载器版本".to_string(),
                })
                .into_any_element()
        } else {
            let rows = loader_versions.clone();
            let selected = loader_selected.clone();
            let entity = entity.clone();
            div()
                .h(px(108.))
                .child(
                    uniform_list(
                        "create-loader-list",
                        loader_count,
                        move |range, _window, _app| {
                            let versions = rows.clone();
                            let selected = selected.clone();
                            let entity = entity.clone();
                            range
                                .map(|index| {
                                    let version = versions[index].version.clone();
                                    let is_selected = selected.as_deref() == Some(version.as_str());
                                    let stable = versions[index].stable;
                                    let id = version.clone();
                                    let entity = entity.clone();
                                    div()
                                        .id(SharedString::from(format!(
                                            "create-loader-version-{version}"
                                        )))
                                        .w_full()
                                        .h(px(26.))
                                        .px(px(10.))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .rounded_md()
                                        .text_sm()
                                        .when(is_selected, |row| {
                                            row.bg(rgb(theme_selected()))
                                                .text_color(rgb(theme_selected_text()))
                                        })
                                        .hover(|style| style.bg(rgb(theme_control_hover())))
                                        .cursor_pointer()
                                        .child(version)
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(theme_muted()))
                                                .child(if stable { "稳定" } else { "测试" }),
                                        )
                                        .on_click(move |_, _, app| {
                                            let _ = entity.update(app, |this, cx| {
                                                this.add_loader_selected = Some(id.clone());
                                                cx.notify();
                                            });
                                        })
                                })
                                .collect::<Vec<_>>()
                        },
                    )
                    .h(px(108.)),
                )
                .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(self.page_header(
                        "创建实例",
                        "选择版本与加载器，目录和 mmc-pack.json 会自动生成".to_string(),
                    ))
                    .child(
                        div()
                            .id("create-pack-tab")
                            .px(px(12.))
                            .h(px(30.))
                            .flex()
                            .items_center()
                            .rounded_md()
                            .bg(rgb(theme_control()))
                            .text_sm()
                            .cursor_pointer()
                            .hover(|style| style.bg(rgb(theme_control_hover())))
                            .child("从 Modrinth 整合包创建")
                            .on_click(cx.listener(|this, _, _, cx| this.open_packs(cx))),
                    ),
            )
            .child(
                div()
                    .p(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .rounded_lg()
                    .bg(rgb(theme_surface()))
                    .border_1()
                    .border_color(rgb(theme_line()))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_end()
                            .gap(px(10.))
                            .child(div().min_w(px(260.)).flex_1().child(name_field)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme_muted()))
                                    .child("加载器"),
                            )
                            .child(loader_chips),
                    )
                    .child(loader_list)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(10.))
                            .child(div().min_w(px(240.)).flex_1().child(search_field))
                            .child(
                                div()
                                    .id("create-release-only")
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .text_sm()
                                    .cursor_pointer()
                                    .child(
                                        div()
                                            .size(px(16.))
                                            .rounded_sm()
                                            .border_1()
                                            .border_color(if release_only {
                                                rgb(theme_accent())
                                            } else {
                                                rgb(theme_line())
                                            })
                                            .bg(if release_only {
                                                rgb(theme_accent())
                                            } else {
                                                rgb(theme_surface())
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_color(rgb(theme_on_accent()))
                                            .text_xs()
                                            .when(release_only, |el| {
                                                el.child(Icon::Check.render(13., theme_on_accent()))
                                            }),
                                    )
                                    .child("仅正式版")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.add_release_only = !this.add_release_only;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("create-reload")
                                    .px(px(12.))
                                    .h(px(30.))
                                    .flex()
                                    .items_center()
                                    .rounded_md()
                                    .bg(rgb(theme_control()))
                                    .text_sm()
                                    .cursor_pointer()
                                    .child("刷新版本")
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.reload_versions(cx)),
                                    ),
                            ),
                    )
                    .child(version_list),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme_muted()))
                            .child("创建后可在实例详情页继续配置内存、Java 与模组"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .id("create-cancel")
                                    .px(px(14.))
                                    .h(px(34.))
                                    .flex()
                                    .items_center()
                                    .rounded_md()
                                    .bg(rgb(theme_control()))
                                    .text_sm()
                                    .cursor_pointer()
                                    .child("返回实例")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.page = Page::Instances;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("create-submit")
                                    .px(px(18.))
                                    .h(px(34.))
                                    .flex()
                                    .items_center()
                                    .rounded_md()
                                    .bg(rgb(theme_accent()))
                                    .text_color(rgb(theme_on_accent()))
                                    .text_sm()
                                    .cursor_pointer()
                                    .hover(|style| style.opacity(0.9))
                                    .active(|style| style.opacity(0.8))
                                    .child("创建实例")
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.create_instance(cx)),
                                    ),
                            ),
                    ),
            )
    }

    fn context_separator() -> Div {
        div().h(px(1.)).w_full().my(px(4.)).bg(rgb(theme_line()))
    }

    fn settings_separator() -> Div {
        div().h(px(1.)).w_full().bg(rgb(theme_line())).opacity(0.75)
    }

    fn settings_number_row(
        &mut self,
        label: &str,
        value: String,
        dec: &'static str,
        inc: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .child(div().text_sm().child(label.to_string()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .id(dec)
                            .size(px(28.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .bg(rgb(theme_control()))
                            .cursor_pointer()
                            .hover(|style| style.bg(rgb(theme_control_hover())))
                            .active(|style| style.opacity(0.8))
                            .child(Icon::Minus.render(13., theme_ink()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.adjust_setting(dec, -1);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .w(px(56.))
                            .flex()
                            .justify_center()
                            .font_family(SharedString::from("Consolas"))
                            .text_sm()
                            .child(value),
                    )
                    .child(
                        div()
                            .id(inc)
                            .size(px(28.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .bg(rgb(theme_control()))
                            .cursor_pointer()
                            .hover(|style| style.bg(rgb(theme_control_hover())))
                            .active(|style| style.opacity(0.8))
                            .child(Icon::Plus.render(13., theme_ink()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.adjust_setting(inc, 1);
                                cx.notify();
                            })),
                    ),
            )
    }

    fn settings_page(&mut self, cx: &mut Context<Self>) -> Div {
        let settings = self.settings.clone();
        let jvm = self.settings_jvm.clone();
        let jvm_field = self.text_field(
            "全局 JVM 参数",
            TextField::SettingsJvm,
            "-XX:+UseG1GC …",
            &jvm,
            cx,
        );
        let java_label = settings
            .java_path
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "自动选择（按版本需求）".to_string());
        let mut theme_tabs = div().flex().items_center().gap(px(4.));
        for (mode, label, icon) in [
            (ThemeMode::Light, "浅色", Icon::Sun),
            (ThemeMode::Dark, "深色", Icon::Moon),
            (ThemeMode::HighContrast, "高对比度", Icon::Contrast),
        ] {
            let active = settings.theme == mode;
            theme_tabs = theme_tabs.child(
                div()
                    .id(SharedString::from(format!("theme-{}", label)))
                    .px(px(10.))
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .rounded_md()
                    .bg(if active {
                        rgb(theme_accent())
                    } else {
                        rgb(theme_control())
                    })
                    .text_color(if active {
                        rgb(theme_on_accent())
                    } else {
                        rgb(theme_text_secondary())
                    })
                    .text_xs()
                    .cursor_pointer()
                    .hover(|style| style.opacity(0.9))
                    .active(|style| style.opacity(0.8))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .child(icon.render(
                                13.,
                                if active {
                                    theme_on_accent()
                                } else {
                                    theme_text_secondary()
                                },
                            ))
                            .child(label),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.settings.theme = mode;
                        apply_theme(mode);
                        this.status = match this.service.save_settings(this.settings.clone()) {
                            Ok(()) => format!("主题已切换为{}并保存", label),
                            Err(error) => format!("主题已切换，但保存失败：{error}"),
                        };
                        cx.notify();
                    })),
            );
        }
        let mut source_tabs = div().flex().items_center().gap(px(4.));
        for (source, label) in [
            (DownloadSource::Bmclapi, "BMCLAPI 镜像优先"),
            (DownloadSource::Official, "官方源"),
        ] {
            let active = settings.download_source == source;
            source_tabs = source_tabs.child(
                div()
                    .id(SharedString::from(format!("source-{}", label)))
                    .px(px(10.))
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .rounded_md()
                    .bg(if active {
                        rgb(theme_accent())
                    } else {
                        rgb(theme_control())
                    })
                    .text_color(if active {
                        rgb(theme_on_accent())
                    } else {
                        rgb(theme_text_secondary())
                    })
                    .text_xs()
                    .cursor_pointer()
                    .hover(|style| style.opacity(0.9))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.settings.download_source = source;
                        cx.notify();
                    })),
            );
        }
        let mut after_tabs = div().flex().flex_wrap().items_center().gap(px(4.));
        for (after, label) in [
            (AfterLaunch::Keep, "保持显示"),
            (AfterLaunch::ShowLogs, "展开日志"),
            (AfterLaunch::Minimize, "最小化"),
        ] {
            let active = settings.after_launch == after;
            after_tabs = after_tabs.child(
                div()
                    .id(SharedString::from(format!("after-{label}")))
                    .px(px(10.))
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .rounded_md()
                    .bg(if active {
                        rgb(theme_accent())
                    } else {
                        rgb(theme_control())
                    })
                    .text_color(if active {
                        rgb(theme_on_accent())
                    } else {
                        rgb(theme_text_secondary())
                    })
                    .text_xs()
                    .cursor_pointer()
                    .hover(|style| style.opacity(0.9))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.settings.after_launch = after;
                        cx.notify();
                    })),
            );
        }
        let card = |title: &str, content: Div| {
            div()
                .p(px(16.))
                .flex()
                .flex_col()
                .gap(px(12.))
                .rounded_lg()
                .bg(rgb(theme_surface()))
                .border_1()
                .border_color(rgb(theme_line()))
                .child(
                    div()
                        .text_sm()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(title.to_string()),
                )
                .child(content)
        };
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(self.page_header(
                "全局设置",
                "保存到数据根目录 launcher.json · 修改立即生效".to_string(),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(
                        div().w_full().max_w(px(760.)).child(card(
                            "下载与网络",
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(12.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(div().text_sm().child("默认下载源"))
                                        .child(source_tabs),
                                )
                                .child(Self::settings_separator())
                                .child(self.settings_number_row("最大并发下载", settings.max_concurrent.to_string(), "settings-concurrent-dec", "settings-concurrent-inc", cx))
                                .child(Self::settings_separator())
                                .child(self.settings_number_row("下载超时（秒）", settings.timeout_secs.to_string(), "settings-timeout-dec", "settings-timeout-inc", cx))
                                .child(Self::settings_separator())
                                .child(self.settings_number_row("失败重试次数", settings.retries.to_string(), "settings-retries-dec", "settings-retries-inc", cx)),
                        )),
                    )
                    .child(
                        div().w_full().max_w(px(760.)).child(card(
                            "Java 与内存",
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(10.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.))
                                        .child(div().text_sm().child("默认 Java"))
                                        .child(div().text_xs().text_color(rgb(theme_muted())).truncate().child(java_label)),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap(px(8.))
                                        .child(
                                            div()
                                                .id("settings-browse-java")
                                                .px(px(10.))
                                                .h(px(28.))
                                                .flex()
                                                .items_center()
                                                .rounded_md()
                                                .bg(rgb(theme_control()))
                                                .text_xs()
                                                .cursor_pointer()
                                                .hover(|style| style.bg(rgb(theme_control_hover())))
                                                .child("浏览 Java…")
                                                .on_click(cx.listener(|_this, _, window, cx| {
                                                    let receiver = cx.prompt_for_paths(PathPromptOptions {
                                                        files: true,
                                                        directories: true,
                                                        multiple: false,
                                                        prompt: Some("选择 Java 可执行文件或 Home".into()),
                                                    });
                                                    let entity = cx.entity().downgrade();
                                                    window
                                                        .spawn(cx, async move |cx| {
                                                            if let Ok(Ok(Some(paths))) = receiver.await {
                                                                if let Some(path) = paths.into_iter().next() {
                                                                    entity.update(cx, |this, cx| {
                                                                        this.settings.java_path = Some(if path.is_file() {
                                                                            path.parent().map(Path::to_path_buf).unwrap_or(path)
                                                                        } else {
                                                                            path
                                                                        });
                                                                        cx.notify();
                                                                    })?;
                                                                }
                                                            }
                                                            Ok::<(), anyhow::Error>(())
                                                        })
                                                        .detach();
                                                })),
                                        )
                                        .child(
                                            div()
                                                .id("settings-rescan-java")
                                                .px(px(10.))
                                                .h(px(28.))
                                                .flex()
                                                .items_center()
                                                .rounded_md()
                                                .bg(rgb(theme_control()))
                                                .text_xs()
                                                .cursor_pointer()
                                                .hover(|style| style.bg(rgb(theme_control_hover())))
                                                .child("重新扫描")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.service.detect_java();
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            div()
                                                .id("settings-use-java")
                                                .px(px(10.))
                                                .h(px(28.))
                                                .flex()
                                                .items_center()
                                                .rounded_md()
                                                .bg(rgb(theme_control()))
                                                .text_xs()
                                                .cursor_pointer()
                                                .hover(|style| style.bg(rgb(theme_control_hover())))
                                                .child("使用扫描结果")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if let Some(option) = this.java_options.first() {
                                                        this.settings.java_path = Some(option.home.clone());
                                                    }
                                                    cx.notify();
                                                })),
                                        ),
                                )
                                .child(Self::settings_separator())
                                .child(self.settings_number_row("新实例最小内存（MB）", settings.min_mem_mb.to_string(), "settings-min-dec", "settings-min-inc", cx))
                                .child(Self::settings_separator())
                                .child(self.settings_number_row("新实例最大内存（MB）", settings.max_mem_mb.to_string(), "settings-max-dec", "settings-max-inc", cx))
                                .child(Self::settings_separator())
                                .child(jvm_field),
                        )),
                    )
                    .child(
                        div().w_full().max_w(px(760.)).child(card(
                            "外观与行为",
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(12.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(div().text_sm().child("主题"))
                                        .child(theme_tabs),
                                )
                                .child(Self::settings_separator())
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(div().text_sm().child("启动游戏后"))
                                        .child(after_tabs),
                                )
                                .child(Self::settings_separator())
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(theme_muted()))
                                        .child("深色模式采用 Win11 Mica 层次：底色 #1C1C1C、卡片 #272727、悬浮 #323232。"),
                                ),
                        )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        div()
                            .id("settings-save")
                            .px(px(18.))
                            .h(px(34.))
                            .flex()
                            .items_center()
                            .rounded_md()
                            .bg(rgb(theme_accent()))
                            .text_color(rgb(theme_on_accent()))
                            .text_sm()
                            .cursor_pointer()
                            .hover(|style| style.opacity(0.9))
                            .active(|style| style.opacity(0.8))
                            .child("保存设置")
                            .on_click(cx.listener(|this, _, _, cx| this.save_settings_ui(cx))),
                    ),
            )
    }

    fn detail_page(&mut self, cx: &mut Context<Self>) -> Div {
        let Some(instance) = self.current_edit_instance() else {
            return div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(self.page_header("实例详情", "未找到实例".to_string()));
        };
        let name = instance.name().to_string();
        let mut tabs = div().flex().items_center().gap(px(4.));
        for tab in [
            DetailTab::Overview,
            DetailTab::Version,
            DetailTab::Mods,
            DetailTab::Shaders,
            DetailTab::Packs,
        ] {
            let active = self.detail_tab == tab;
            tabs = tabs.child(
                div()
                    .id(SharedString::from(format!("detail-tab-{}", tab as u8)))
                    .relative()
                    .px(px(12.))
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .rounded_md()
                    .bg(if active {
                        rgb(theme_selected())
                    } else {
                        rgb(theme_control())
                    })
                    .text_color(if active {
                        rgb(theme_selected_text())
                    } else {
                        rgb(theme_text_secondary())
                    })
                    .text_sm()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme_control_hover())))
                    .active(|style| style.opacity(0.85))
                    .child(tab.label())
                    .when(active, |el| {
                        el.child(
                            div()
                                .absolute()
                                .left(px(12.))
                                .right(px(12.))
                                .bottom(px(3.))
                                .h(px(2.))
                                .rounded_full()
                                .bg(rgb(theme_accent()))
                                .with_animation(
                                    SharedString::from(format!("tab-bar-{}", tab.index())),
                                    Animation::new(Duration::from_millis(240)),
                                    |el, delta| el.opacity(delta).mt(px((1.0 - delta) * 3.0)),
                                ),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_detail_tab(tab, cx);
                    })),
            );
        }
        let content: Div = match self.detail_tab {
            DetailTab::Overview => self.detail_overview(&instance, cx),
            DetailTab::Version => self.detail_version(&instance, cx),
            DetailTab::Mods => self.mods_panel(cx),
            DetailTab::Shaders | DetailTab::Packs => self.content_tab(cx),
        };
        let tab_key = self.detail_tab.index();
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .justify_between()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(
                                div()
                                    .text_2xl()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .child(name),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(rgb(theme_muted()))
                                    .child(format!(
                                        "{} · {} · {}",
                                        instance.minecraft_version().unwrap_or("未知版本"),
                                        instance.loader().display_name(),
                                        instance.loader_version().unwrap_or("")
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(self.secondary_action(
                                "打开文件夹",
                                "detail-folder",
                                cx.listener(|this, _, _, cx| this.open_folder(false, cx)),
                            ))
                            .child(self.secondary_action(
                                "复制",
                                "detail-clone",
                                cx.listener(|this, _, _, cx| this.clone_context_instance(cx)),
                            ))
                            .child(self.secondary_action(
                                "删除",
                                "detail-delete",
                                cx.listener(|this, _, _, cx| {
                                    this.context_root = this.edit_root.clone();
                                    this.show_delete_confirm = true;
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .child(tabs)
            .child(content.with_animation(
                SharedString::from(format!("detail-tab-content-{tab_key}")),
                Animation::new(Duration::from_millis(170)),
                |el, delta| el.opacity(delta).mt(px((1.0 - delta) * 6.0)),
            ))
    }

    fn detail_overview(&mut self, instance: &Instance, cx: &mut Context<Self>) -> Div {
        let _ = instance;
        let name = self.edit_name.clone();
        let min = self.edit_min.clone();
        let max = self.edit_max.clone();
        let jvm = self.edit_jvm.clone();
        let name_field = self.text_field("实例名称", TextField::EditName, "实例名称", &name, cx);
        let min_field = self.text_field("最小内存（MB）", TextField::EditMin, "512", &min, cx);
        let max_field = self.text_field("最大内存（MB）", TextField::EditMax, "4096", &max, cx);
        let jvm_field = self.text_field(
            "自定义 JVM 参数",
            TextField::EditJvm,
            "-XX:+UseG1GC …",
            &jvm,
            cx,
        );
        let java = self
            .edit_java_path
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "自动匹配（按版本需求）".to_string());
        let card = div()
            .w_full()
            .max_w(px(760.))
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .rounded_lg()
            .bg(rgb(theme_surface()))
            .border_1()
            .border_color(rgb(theme_line()));
        card.child(div().w_full().child(name_field))
            .child(div().w_full().child(min_field))
            .child(div().w_full().child(max_field))
            .child(jvm_field)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(div().text_sm().child("Java 运行时"))
                            .child(div().text_xs().text_color(rgb(theme_muted())).child(java)),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(
                                div()
                                    .id("detail-java-auto")
                                    .px(px(10.))
                                    .h(px(28.))
                                    .flex()
                                    .items_center()
                                    .rounded_md()
                                    .bg(rgb(theme_control()))
                                    .text_xs()
                                    .cursor_pointer()
                                    .child("自动匹配")
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.choose_java(None, cx)),
                                    ),
                            )
                            .child(
                                div()
                                    .id("detail-java-global")
                                    .px(px(10.))
                                    .h(px(28.))
                                    .flex()
                                    .items_center()
                                    .rounded_md()
                                    .bg(rgb(theme_control()))
                                    .text_xs()
                                    .cursor_pointer()
                                    .child("使用全局设置")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.edit_java_path = this.settings.java_path.clone();
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                div().flex().justify_end().child(
                    div()
                        .id("detail-save")
                        .px(px(18.))
                        .h(px(32.))
                        .flex()
                        .items_center()
                        .rounded_md()
                        .bg(rgb(theme_accent()))
                        .text_color(rgb(theme_on_accent()))
                        .text_sm()
                        .cursor_pointer()
                        .hover(|style| style.opacity(0.9))
                        .active(|style| style.opacity(0.8))
                        .child("保存实例设置")
                        .on_click(cx.listener(|this, _, _, cx| this.save_edit(cx))),
                ),
            )
    }

    fn detail_version(&mut self, instance: &Instance, cx: &mut Context<Self>) -> Div {
        let metric = |label: &str, value: String| {
            div()
                .w_full()
                .max_w(px(760.))
                .p(px(14.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .rounded_lg()
                .bg(rgb(theme_surface()))
                .border_1()
                .border_color(rgb(theme_line()))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme_muted()))
                        .child(label.to_string()),
                )
                .child(
                    div()
                        .text_lg()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(value),
                )
        };
        let pack = instance.pack_path();
        let loader = instance.loader();
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(metric("Minecraft", instance.minecraft_version().unwrap_or("未知").to_string()))
                    .child(metric("加载器", loader.display_name().to_string()))
                    .child(metric("加载器版本", instance.loader_version().unwrap_or("—").to_string()))
                    .child(metric("实例类型", format!("{:?}", instance.config().instance_type))),
            )
            .child(
                div()
                    .p(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .rounded_lg()
                    .bg(rgb(theme_surface()))
                    .border_1()
                    .border_color(rgb(theme_line()))
                    .child(div().text_sm().font_weight(gpui::FontWeight::SEMIBOLD).child("mmc-pack.json"))
                    .child(div().text_xs().text_color(rgb(theme_muted())).child(pack.display().to_string()))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(
                                div()
                                    .id("detail-open-pack")
                                    .px(px(10.))
                                    .h(px(28.))
                                    .flex()
                                    .items_center()
                                    .rounded_md()
                                    .bg(rgb(theme_control()))
                                    .text_xs()
                                    .cursor_pointer()
                                    .child("打开 mmc-pack.json")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        match open_path(&pack) {
                                            Ok(()) => this.status = format!("已打开 {}", pack.display()),
                                            Err(error) => this.status = format!("打开失败：{error}"),
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("detail-open-game")
                                    .px(px(10.))
                                    .h(px(28.))
                                    .flex()
                                    .items_center()
                                    .rounded_md()
                                    .bg(rgb(theme_control()))
                                    .text_xs()
                                    .cursor_pointer()
                                    .child("打开 .minecraft")
                                    .on_click(cx.listener(|this, _, _, cx| this.open_folder(true, cx))),
                            ),
                    ),
            )
            .child(
                div()
                    .p(px(14.))
                    .text_xs()
                    .text_color(rgb(theme_muted()))
                    .rounded_lg()
                    .bg(rgb(theme_surface_alt()))
                    .child("切换加载器会重建启动链路；当前版本仍可直接从顶部启动。后续阶段可在本页选择新加载器版本。"),
            )
    }

    fn content_add_modal(&mut self, kind: PackKind, cx: &mut Context<Self>) -> Div {
        let query = self.content_query.clone();
        let search_field = self.text_field(
            &format!("搜索{}", kind.label()),
            TextField::ContentQuery,
            "输入 Modrinth 关键词…",
            &query,
            cx,
        );
        let results = self.content_results.clone();
        let instance = self.current_edit_instance();
        let mut result_rows = div().flex().flex_col().gap(px(6.));
        for hit in results.iter().take(12) {
            let title = hit.title.clone();
            let author = hit.author.clone();
            let downloads = hit.downloads;
            let project_id = hit.project_id.clone();
            let entity = cx.entity().downgrade();
            let install_instance = instance.clone();
            result_rows = result_rows.child(
                div()
                    .p(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded_lg()
                    .bg(rgb(theme_surface_alt()))
                    .border_1()
                    .border_color(rgb(theme_line_soft()))
                    .child(
                        div()
                            .size(px(34.))
                            .rounded_md()
                            .bg(rgb(theme_selected()))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(Icon::Box.render(17., theme_selected_text())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme_muted()))
                                    .truncate()
                                    .child(format!("{author} · {downloads} 次下载")),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("add-content-{project_id}")))
                            .h(px(30.))
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .rounded_md()
                            .bg(rgb(theme_accent()))
                            .text_color(rgb(theme_on_accent()))
                            .text_xs()
                            .cursor_pointer()
                            .hover(|style| style.opacity(0.9))
                            .child(Icon::Download.render(13., theme_on_accent()))
                            .child("安装")
                            .on_click(move |_, _, app| {
                                if let Some(instance) = install_instance.clone() {
                                    let _ = entity.update(app, |this, cx| {
                                        this.content_loading = true;
                                        this.content_status = Some("正在读取版本…".to_string());
                                        this.service.install_content(
                                            instance,
                                            kind,
                                            project_id.clone(),
                                        );
                                        cx.notify();
                                    });
                                }
                            }),
                    ),
            );
        }
        if results.is_empty() && !self.content_loading {
            result_rows = result_rows.child(
                div()
                    .h(px(92.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(rgb(theme_muted()))
                    .child("输入关键词开始搜索，安装文件会落到当前实例目录"),
            );
        }

        let body = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(8.))
                    .child(div().flex_1().child(search_field))
                    .child(
                        div()
                            .id("add-content-search")
                            .h(px(34.))
                            .px(px(14.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .rounded_md()
                            .bg(rgb(theme_accent()))
                            .text_color(rgb(theme_on_accent()))
                            .text_sm()
                            .cursor_pointer()
                            .hover(|style| style.opacity(0.9))
                            .child(Icon::Search.render(15., theme_on_accent()))
                            .child(if self.content_loading {
                                "搜索中…"
                            } else {
                                "搜索"
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.run_content_search(kind, cx);
                            })),
                    ),
            )
            .child(div().text_xs().text_color(rgb(theme_muted())).child(
                self.content_status.clone().unwrap_or_else(|| {
                    format!("按当前实例 MC 版本筛选 {}，结果来自 Modrinth", kind.label())
                }),
            ))
            .child(
                div()
                    .id("add-content-results")
                    .max_h(px(330.))
                    .overflow_y_scroll()
                    .child(result_rows),
            );

        self.modal_shell(
            760.,
            &format!("添加{}", kind.label()),
            &format!(
                "搜索 Modrinth {} 并安装到当前实例的 {} 目录",
                kind.label(),
                kind.directory()
            ),
            body,
            cx,
        )
    }

    fn content_tab(&mut self, cx: &mut Context<Self>) -> Div {
        let kind = if self.detail_tab == DetailTab::Shaders {
            PackKind::Shader
        } else {
            PackKind::ResourcePack
        };
        let local = if kind == PackKind::Shader {
            self.local_shaders.clone()
        } else {
            self.local_packs.clone()
        };
        let entity = cx.entity().downgrade();
        let menu = if self.show_content_menu == Some(kind) {
            Some(self.content_add_menu(kind, cx))
        } else {
            None
        };
        let mut rows = div().flex().flex_col().gap(px(6.));
        for pack in &local {
            let path = pack.path.clone();
            let toggle_path = path.clone();
            let delete_path = path.clone();
            let folder_path = path.parent().map(Path::to_path_buf);
            let icon: AnyElement = if let Some(icon) = &pack.icon {
                img(icon.clone())
                    .size(px(38.))
                    .rounded_md()
                    .into_any_element()
            } else {
                div()
                    .size(px(38.))
                    .rounded_md()
                    .bg(rgb(theme_control()))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(rgb(theme_muted()))
                    .child(
                        pack.name
                            .chars()
                            .next()
                            .map(|ch| ch.to_string())
                            .unwrap_or_else(|| "?".to_string()),
                    )
                    .into_any_element()
            };
            let entity_toggle = entity.clone();
            let entity_delete = entity.clone();
            rows = rows.child(
                div()
                    .p(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded_lg()
                    .bg(rgb(theme_surface()))
                    .border_1()
                    .border_color(if pack.enabled {
                        rgb(theme_line())
                    } else {
                        rgb(theme_line_soft())
                    })
                    .child(icon)
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .overflow_hidden()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .min_w_0()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_sm()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .child(pack.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .px(px(6.))
                                            .py(px(1.))
                                            .rounded_sm()
                                            .bg(if pack.enabled {
                                                rgb(theme_selected())
                                            } else {
                                                rgb(theme_control())
                                            })
                                            .text_color(if pack.enabled {
                                                rgb(theme_selected_text())
                                            } else {
                                                rgb(theme_muted())
                                            })
                                            .text_xs()
                                            .child(if pack.enabled {
                                                "已启用"
                                            } else {
                                                "已禁用"
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme_muted()))
                                    .truncate()
                                    .child(pack.description.clone().unwrap_or_else(|| {
                                        if pack.is_dir {
                                            "文件夹包".to_string()
                                        } else {
                                            "压缩包".to_string()
                                        }
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .id(SharedString::from(format!("pack-toggle-{}", pack.name)))
                                    .px(px(8.))
                                    .h(px(26.))
                                    .flex()
                                    .items_center()
                                    .rounded_md()
                                    .bg(rgb(theme_control()))
                                    .text_xs()
                                    .cursor_pointer()
                                    .hover(|style| style.bg(rgb(theme_control_hover())))
                                    .child(if pack.enabled { "禁用" } else { "启用" })
                                    .on_click(move |_, _, app| match toggle_pack(&toggle_path) {
                                        Ok(_) => {
                                            let _ = entity_toggle.update(app, |this, cx| {
                                                this.refresh_content();
                                                cx.notify();
                                            });
                                        }
                                        Err(error) => {
                                            let _ = entity_toggle.update(app, |this, cx| {
                                                this.status = format!("切换失败：{error}");
                                                cx.notify();
                                            });
                                        }
                                    }),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("pack-open-{}", pack.name)))
                                    .px(px(8.))
                                    .h(px(26.))
                                    .flex()
                                    .items_center()
                                    .rounded_md()
                                    .bg(rgb(theme_control()))
                                    .text_xs()
                                    .cursor_pointer()
                                    .child("打开")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(path) = &folder_path {
                                            match open_path(path) {
                                                Ok(()) => {
                                                    this.status =
                                                        format!("已打开 {}", path.display())
                                                }
                                                Err(error) => {
                                                    this.status = format!("打开失败：{error}")
                                                }
                                            }
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("pack-delete-{}", pack.name)))
                                    .px(px(8.))
                                    .h(px(26.))
                                    .flex()
                                    .items_center()
                                    .rounded_md()
                                    .bg(rgb(theme_control()))
                                    .text_xs()
                                    .cursor_pointer()
                                    .child("删除")
                                    .on_click(move |_, _, app| match remove_pack(&delete_path) {
                                        Ok(()) => {
                                            let _ = entity_delete.update(app, |this, cx| {
                                                this.refresh_content();
                                                this.status = "内容包已删除".to_string();
                                                cx.notify();
                                            });
                                        }
                                        Err(error) => {
                                            let _ = entity_delete.update(app, |this, cx| {
                                                this.status = format!("删除失败：{error}");
                                                cx.notify();
                                            });
                                        }
                                    }),
                            ),
                    )
                    .with_animation(
                        SharedString::from(format!("pack-row-{}", pack.name)),
                        Animation::new(Duration::from_millis(220)),
                        |el, delta| el.opacity(delta).mt(px((1.0 - delta) * 6.0)),
                    ),
            );
        }
        if local.is_empty() {
            rows = rows.child(
                div()
                    .h(px(82.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(rgb(theme_muted()))
                    .child(format!(
                        "{} 目录为空，点击「添加{}」下载或从本地导入",
                        kind.directory(),
                        kind.label()
                    )),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(format!("本地{}", kind.label())),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme_muted()))
                                    .child(format!("{} 个 · {}", local.len(), kind.directory())),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(
                                div()
                                    .relative()
                                    .child(
                                        div()
                                            .id("content-add")
                                            .h(px(28.))
                                            .px(px(10.))
                                            .flex()
                                            .items_center()
                                            .gap(px(5.))
                                            .rounded_md()
                                            .bg(rgb(theme_accent()))
                                            .text_color(rgb(theme_on_accent()))
                                            .text_xs()
                                            .cursor_pointer()
                                            .hover(|style| style.opacity(0.9))
                                            .child(Icon::Plus.render(13., theme_on_accent()))
                                            .child(format!("添加{}", kind.label()))
                                            .child(Icon::ChevronDown.render(11., theme_on_accent()))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.show_content_menu =
                                                    if this.show_content_menu == Some(kind) {
                                                        None
                                                    } else {
                                                        Some(kind)
                                                    };
                                                cx.notify();
                                            })),
                                    )
                                    .children(menu.map(|menu| {
                                        div()
                                            .absolute()
                                            .top(px(34.))
                                            .right(px(0.))
                                            .w(px(168.))
                                            .child(menu)
                                            .with_animation(
                                                SharedString::from(format!(
                                                    "content-menu-{}",
                                                    kind.label()
                                                )),
                                                Animation::new(Duration::from_millis(120)),
                                                |el, delta| {
                                                    el.opacity(delta).mt(px((1.0 - delta) * -4.0))
                                                },
                                            )
                                    })),
                            )
                            .child(
                                div()
                                    .id("content-refresh")
                                    .px(px(10.))
                                    .h(px(28.))
                                    .flex()
                                    .items_center()
                                    .rounded_md()
                                    .bg(rgb(theme_control()))
                                    .text_xs()
                                    .cursor_pointer()
                                    .child("刷新")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_content();
                                        cx.notify();
                                    })),
                            )
                            .child(self.secondary_action(
                                "打开目录",
                                "content-folder",
                                cx.listener(move |this, _, _, cx| {
                                    if let Some(instance) = this.current_edit_instance() {
                                        let path = instance.minecraft_dir().join(kind.directory());
                                        match open_path(&path) {
                                            Ok(()) => {
                                                this.status = format!("已打开 {}", path.display())
                                            }
                                            Err(error) => {
                                                this.status = format!("打开失败：{error}")
                                            }
                                        }
                                    }
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .child(
                div()
                    .id("local-content-scroll")
                    .max_h(px(280.))
                    .overflow_y_scroll()
                    .child(rows),
            )
    }

    fn content(&mut self, cx: &mut Context<Self>) -> Div {
        div()
            .flex_1()
            .flex()
            .flex_col()
            .p(px(20.))
            .gap(px(14.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_xl()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .child("实例"),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(rgb(theme_muted()))
                                    .child(format!(
                                        "{} 个实例 · 共 {} 个 · 离线账号模式",
                                        self.filtered_instances().len(),
                                        self.instances.len()
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme_muted()))
                            .child(format!(
                                "数据目录：{}",
                                self.service.paths().root().display()
                            )),
                    ),
            )
            .child(self.instance_grid(cx))
    }

    fn status_bar(&mut self) -> Div {
        let progress = self
            .progress
            .as_ref()
            .filter(|progress| progress.total > 0)
            .map(|progress| {
                let ratio = (progress.completed as f32 / progress.total as f32).clamp(0.0, 1.0);
                (progress.completed, progress.total, ratio)
            });

        div()
            .h(px(30.))
            .px(px(16.))
            .flex()
            .items_center()
            .gap(px(12.))
            .bg(rgb(theme_surface()))
            .border_t_1()
            .border_color(rgb(theme_line()))
            .text_xs()
            .text_color(rgb(theme_muted()))
            .child(
                div()
                    .flex_1()
                    .child(format!("已安装 {} 个实例", self.instances.len())),
            )
            .child(
                div()
                    .w(px(220.))
                    .children(progress.map(|(completed, total, ratio)| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .w(px(150.))
                                    .h(px(6.))
                                    .rounded_full()
                                    .bg(rgb(theme_track()))
                                    .child(
                                        div()
                                            .h(px(6.))
                                            .w(px(150. * ratio))
                                            .rounded_full()
                                            .bg(rgb(theme_accent()))
                                            .with_animation(
                                                SharedString::from(format!(
                                                    "progress-{completed}-{total}"
                                                )),
                                                Animation::new(Duration::from_millis(180)),
                                                move |el, delta| el.w(px(150. * ratio * delta)),
                                            ),
                                    ),
                            )
                            .child(format!("{completed}/{total}"))
                    })),
            )
            .child(format!("Phase 6B · {}", self.service.mirror().label()))
    }

    fn accounts_popup(&mut self, cx: &mut Context<Self>) -> Div {
        let mut rows = div().flex().flex_col().gap(px(2.));
        let accounts = self.accounts.clone();
        for account in accounts {
            let id = account.id.clone();
            let is_active = self.active_id.as_deref() == Some(account.id.as_str());
            let name = account.username.clone();
            let uuid = account.uuid.clone();

            rows = rows.child(
                div()
                    .id(SharedString::from(format!("account-row-{}", account.id)))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded_md()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .cursor_pointer()
                    .when(is_active, |row| row.bg(rgb(theme_selected())))
                    .hover(|style| style.bg(rgb(theme_control_hover())))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(name),
                            )
                            .child(div().text_xs().text_color(rgb(theme_muted())).child(uuid)),
                    )
                    .child(if is_active {
                        div()
                            .text_sm()
                            .text_color(rgb(theme_accent_dark()))
                            .child(Icon::Check.render(15., theme_accent_dark()))
                    } else {
                        div()
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_account(&id, cx);
                    })),
            );
        }

        div()
            .absolute()
            .top(px(54.))
            .right(px(18.))
            .w(px(300.))
            .p(px(8.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .rounded(px(10.))
            .bg(rgb(theme_surface()))
            .border_1()
            .border_color(rgb(theme_line()))
            .shadow_lg()
            .child(
                div()
                    .px(px(10.))
                    .py(px(4.))
                    .text_xs()
                    .text_color(rgb(theme_muted()))
                    .child("离线账号"),
            )
            .child(rows)
            .child(div().h(px(1.)).bg(rgb(theme_line())).my(px(2.)))
            .child(
                div()
                    .id("account-popup-add")
                    .px(px(10.))
                    .py(px(8.))
                    .rounded_md()
                    .text_sm()
                    .text_color(rgb(theme_accent_dark()))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme_control_hover())))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(Icon::Plus.render(14., theme_accent_dark()))
                            .child("添加离线角色"),
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_add_account(window, cx);
                    })),
            )
    }

    fn add_account_modal(&mut self, cx: &mut Context<Self>) -> Div {
        let preview = if self.username_input.trim().is_empty() {
            "输入名称后实时生成 Offline UUID".to_string()
        } else {
            offline_uuid(self.username_input.trim())
        };
        let username = self.username_input.clone();
        let field = self.text_field(
            "角色名称",
            TextField::Username,
            "输入角色名称…",
            &username,
            cx,
        );

        modal_overlay()
            .track_focus(&self.text_focus)
            .on_key_down(cx.listener(|this, event, window, cx| this.modal_key(event, window, cx)))
            .child(
                modal_card(440.).child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(14.))
                        .child(div().text_lg().font_weight(gpui::FontWeight::BOLD).child("添加离线角色"))
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme_muted()))
                                .child("离线模式：UUID 由 OfflinePlayer:<name> 的 MD5 确定性生成，局域网与白名单保持一致。"),
                        )
                        .child(field)
                        .child(
                            div()
                                .px(px(10.))
                                .py(px(8.))
                                .rounded_md()
                                .bg(rgb(theme_surface_alt()))
                                .text_xs()
                                .text_color(rgb(theme_muted()))
                                .child(format!("Offline UUID：{preview}")),
                        )
                        .child(modal_actions(
                            cx,
                            "cancel-add-account",
                            |window| {
                                let _ = window;
                            },
                            |this, _, cx| {
                                this.show_add_account = false;
                                this.username_input.clear();
                                this.active_field = None;
                                cx.notify();
                            },
                            "添加角色",
                            |this, _, cx| this.submit_account(cx),
                        )),
                ),
            )
    }

    fn pack_modal(&mut self, cx: &mut Context<Self>) -> Div {
        let query = self.pack_query.clone();
        let search_field = self.text_field(
            "搜索整合包",
            TextField::PackQuery,
            "例如 Fabulously Optimized",
            &query,
            cx,
        );
        let packs = Rc::new(self.pack_results.clone());
        let entity = cx.entity().downgrade();
        let mut pack_rows = div().flex().flex_col().gap(px(4.));
        for pack in packs.iter() {
            let project_id = pack.project_id.clone();
            let title = pack.title.clone();
            let active = self.pack_selected_project.as_deref() == Some(project_id.as_str());
            let versions = pack
                .versions
                .iter()
                .take(6)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            let entity = entity.clone();
            pack_rows =
                pack_rows.child(
                    div()
                        .id(SharedString::from(format!("pack-{}", pack.project_id)))
                        .w_full()
                        .px(px(10.))
                        .py(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .rounded_md()
                        .border_1()
                        .border_color(if active {
                            rgb(theme_accent())
                        } else {
                            rgb(theme_line())
                        })
                        .bg(if active {
                            rgb(theme_selected())
                        } else {
                            rgb(theme_surface())
                        })
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(theme_control_hover())))
                        .child(
                            div()
                                .size(px(34.))
                                .rounded_md()
                                .bg(rgb(theme_selected()))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_sm()
                                .text_color(rgb(theme_accent_dark()))
                                .child(
                                    pack.title
                                        .chars()
                                        .next()
                                        .map(|ch| ch.to_string())
                                        .unwrap_or_else(|| "M".to_string()),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .child(pack.title.clone()),
                                )
                                .child(div().text_xs().text_color(rgb(theme_muted())).child(
                                    format!(
                                        "{} · {} 次下载 · {}",
                                        pack.author, pack.downloads, versions
                                    ),
                                )),
                        )
                        .on_click(move |_, _, app| {
                            let _ = entity.update(app, |this, cx| {
                                this.select_pack(project_id.clone(), title.clone(), cx);
                            });
                        }),
                );
        }
        let versions = Rc::new(self.pack_versions.clone());
        let entity_versions = cx.entity().downgrade();
        let mut version_rows = div().flex().flex_col().gap(px(3.));
        for version in versions.iter().take(12) {
            let id = version.id.clone();
            let number = version.version_number.clone();
            let selected = self.pack_selected_version.as_deref() == Some(version.id.as_str());
            let entity = entity_versions.clone();
            version_rows = version_rows.child(
                div()
                    .id(SharedString::from(format!("pack-version-{}", version.id)))
                    .w_full()
                    .h(px(34.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .rounded_md()
                    .border_1()
                    .border_color(if selected {
                        rgb(theme_accent())
                    } else {
                        rgb(theme_line())
                    })
                    .bg(if selected {
                        rgb(theme_selected())
                    } else {
                        rgb(theme_surface_alt())
                    })
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme_control_hover())))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(number.clone()),
                    )
                    .when(selected, |row| {
                        row.child(Icon::Check.render(15., theme_accent_dark()))
                    })
                    .on_click(move |_, _, app| {
                        let _ = entity.update(app, |this, cx| {
                            this.pack_selected_version = Some(id.clone());
                            cx.notify();
                        });
                    }),
            );
        }
        let selected = if self.pack_selected_title.is_empty() {
            "选择一个整合包查看版本".to_string()
        } else {
            format!("{} · 可选版本", self.pack_selected_title)
        };
        let selected_summary = self
            .pack_selected_version
            .as_ref()
            .and_then(|id| self.pack_versions.iter().find(|version| &version.id == id))
            .map(|version| {
                let games = version
                    .game_versions
                    .iter()
                    .take(3)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("已选择 {} · MC {games}", version.version_number)
            })
            .unwrap_or_else(|| "尚未选择版本".to_string());
        let can_import = self.pack_selected_version.is_some();
        modal_overlay()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.close_all_modals(cx);
                }),
            )
            .track_focus(&self.text_focus)
            .child(
                modal_card(820.)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(self.modal_header(
                        "导入整合包",
                        "搜索 Modrinth 整合包，或从本地 .mrpack 导入",
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .child(div().text_xs().text_color(rgb(theme_muted())).child(
                                "自动推导 MC 版本、加载器与 overrides；版本列表在选中整合包后出现",
                            ))
                            .child(
                                div()
                                    .flex()
                                    .items_end()
                                    .gap(px(8.))
                                    .child(div().flex_1().child(search_field))
                                    .child(
                                        div()
                                            .id("search-packs")
                                            .px(px(14.))
                                            .h(px(34.))
                                            .flex()
                                            .items_center()
                                            .rounded_md()
                                            .bg(rgb(theme_accent()))
                                            .text_color(rgb(theme_on_accent()))
                                            .text_sm()
                                            .cursor_pointer()
                                            .child(if self.pack_loading {
                                                "搜索中…"
                                            } else {
                                                "搜索"
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.run_pack_search(cx);
                                            })),
                                    )
                                    .child(
                                        div()
                                            .id("import-mrpack")
                                            .px(px(12.))
                                            .h(px(34.))
                                            .flex()
                                            .items_center()
                                            .rounded_md()
                                            .bg(rgb(theme_control()))
                                            .border_1()
                                            .border_color(rgb(theme_line()))
                                            .text_sm()
                                            .cursor_pointer()
                                            .child("本地导入…")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.import_mrpack_dialog(window, cx);
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .id("pack-list-scroll")
                                    .min_h_0()
                                    .max_h(px(230.))
                                    .overflow_y_scroll()
                                    .child(pack_rows),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme_muted()))
                                    .child(selected),
                            )
                            .child(
                                div()
                                    .id("pack-version-scroll")
                                    .min_h_0()
                                    .max_h(px(210.))
                                    .overflow_y_scroll()
                                    .child(version_rows),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.))
                                    .pt(px(4.))
                                    .border_t_1()
                                    .border_color(rgb(theme_line()))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(if can_import {
                                                theme_accent_dark()
                                            } else {
                                                theme_muted()
                                            }))
                                            .child(selected_summary),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .child(
                                                div()
                                                    .id("close-packs")
                                                    .h(px(32.))
                                                    .px(px(14.))
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .rounded_md()
                                                    .bg(rgb(theme_control()))
                                                    .border_1()
                                                    .border_color(rgb(theme_line()))
                                                    .text_sm()
                                                    .cursor_pointer()
                                                    .hover(|style| {
                                                        style.bg(rgb(theme_control_hover()))
                                                    })
                                                    .child(
                                                        Icon::X.render(14., theme_text_secondary()),
                                                    )
                                                    .child("取消")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.close_all_modals(cx);
                                                    })),
                                            )
                                            .child(
                                                div()
                                                    .id("import-pack")
                                                    .h(px(32.))
                                                    .px(px(16.))
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .rounded_md()
                                                    .bg(rgb(if can_import {
                                                        theme_accent()
                                                    } else {
                                                        theme_control()
                                                    }))
                                                    .text_color(rgb(if can_import {
                                                        theme_on_accent()
                                                    } else {
                                                        theme_muted()
                                                    }))
                                                    .text_sm()
                                                    .cursor_pointer()
                                                    .child(Icon::Download.render(
                                                        14.,
                                                        if can_import {
                                                            theme_on_accent()
                                                        } else {
                                                            theme_muted()
                                                        },
                                                    ))
                                                    .child("导入")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if let Some(version_id) =
                                                            this.pack_selected_version.clone()
                                                        {
                                                            this.install_selected_pack_version(
                                                                version_id, cx,
                                                            );
                                                        }
                                                    })),
                                            ),
                                    ),
                            ),
                    ),
            )
    }

    fn settings_modal(&mut self, cx: &mut Context<Self>) -> Div {
        let settings = self.settings.clone();
        let jvm = self.settings_jvm.clone();
        let jvm_field = self.text_field(
            "全局 JVM 参数",
            TextField::SettingsJvm,
            "-XX:+UseG1GC …",
            &jvm,
            cx,
        );
        let number_row = |label: &str,
                          value: String,
                          dec_id: &'static str,
                          inc_id: &'static str,
                          cx: &mut Context<Self>| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(div().text_sm().child(label.to_string()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .id(dec_id)
                                .size(px(26.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_sm()
                                .bg(rgb(theme_control()))
                                .cursor_pointer()
                                .child(Icon::Minus.render(13., theme_ink()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.adjust_setting(dec_id, -1);
                                    cx.notify();
                                })),
                        )
                        .child(div().text_sm().child(value))
                        .child(
                            div()
                                .id(inc_id)
                                .size(px(26.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_sm()
                                .bg(rgb(theme_control()))
                                .cursor_pointer()
                                .child("+")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.adjust_setting(inc_id, 1);
                                    cx.notify();
                                })),
                        ),
                )
        };
        let source = settings.download_source;
        let theme = settings.theme;
        let after = settings.after_launch;
        let java_label = settings
            .java_path
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "自动选择（按版本需求）".to_string());
        let actions = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .id("settings-source")
                    .px(px(10.))
                    .h(px(30.))
                    .flex()
                    .items_center()
                    .rounded_md()
                    .bg(rgb(theme_control()))
                    .text_sm()
                    .cursor_pointer()
                    .child(match source {
                        DownloadSource::Bmclapi => "下载源：BMCLAPI 优先",
                        DownloadSource::Official => "下载源：官方源",
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings.download_source = match this.settings.download_source {
                            DownloadSource::Bmclapi => DownloadSource::Official,
                            DownloadSource::Official => DownloadSource::Bmclapi,
                        };
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("settings-theme")
                    .px(px(10.))
                    .h(px(30.))
                    .flex()
                    .items_center()
                    .rounded_md()
                    .bg(rgb(theme_control()))
                    .text_sm()
                    .cursor_pointer()
                    .child(match theme {
                        ThemeMode::Light => "主题：浅色",
                        ThemeMode::Dark => "主题：深色",
                        ThemeMode::HighContrast => "主题：高对比度",
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings.theme = match this.settings.theme {
                            ThemeMode::Light => ThemeMode::Dark,
                            ThemeMode::Dark => ThemeMode::HighContrast,
                            ThemeMode::HighContrast => ThemeMode::Light,
                        };
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("settings-after")
                    .px(px(10.))
                    .h(px(30.))
                    .flex()
                    .items_center()
                    .rounded_md()
                    .bg(rgb(theme_control()))
                    .text_sm()
                    .cursor_pointer()
                    .child(match after {
                        AfterLaunch::Keep => "启动后：保持显示",
                        AfterLaunch::ShowLogs => "启动后：展开日志",
                        AfterLaunch::Minimize => "启动后：最小化",
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings.after_launch = match this.settings.after_launch {
                            AfterLaunch::Keep => AfterLaunch::ShowLogs,
                            AfterLaunch::ShowLogs => AfterLaunch::Minimize,
                            AfterLaunch::Minimize => AfterLaunch::Keep,
                        };
                        cx.notify();
                    })),
            );
        modal_overlay().track_focus(&self.text_focus).child(
            modal_card(700.).child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::BOLD)
                            .child("全局设置"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme_muted()))
                            .child("保存到数据根目录 launcher.json；下载设置保存后立即生效"),
                    )
                    .child(actions)
                    .child(number_row(
                        "最大并发下载",
                        settings.max_concurrent.to_string(),
                        "settings-concurrent-dec",
                        "settings-concurrent-inc",
                        cx,
                    ))
                    .child(number_row(
                        "下载超时（秒）",
                        settings.timeout_secs.to_string(),
                        "settings-timeout-dec",
                        "settings-timeout-inc",
                        cx,
                    ))
                    .child(number_row(
                        "失败重试次数",
                        settings.retries.to_string(),
                        "settings-retries-dec",
                        "settings-retries-inc",
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_sm().child("默认 Java"))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme_muted()))
                                    .child(java_label),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .id("browse-global-java")
                                    .px(px(10.))
                                    .h(px(28.))
                                    .flex()
                                    .items_center()
                                    .rounded_md()
                                    .bg(rgb(theme_control()))
                                    .text_xs()
                                    .cursor_pointer()
                                    .child("浏览 Java…")
                                    .on_click(cx.listener(|_this, _, window, cx| {
                                        let receiver = cx.prompt_for_paths(PathPromptOptions {
                                            files: true,
                                            directories: true,
                                            multiple: false,
                                            prompt: Some("选择 Java 可执行文件或 Home".into()),
                                        });
                                        let entity = cx.entity().downgrade();
                                        window
                                            .spawn(cx, async move |cx| {
                                                if let Ok(Ok(Some(paths))) = receiver.await {
                                                    if let Some(path) = paths.into_iter().next() {
                                                        entity.update(cx, |this, cx| {
                                                            this.settings.java_path =
                                                                Some(if path.is_file() {
                                                                    path.parent()
                                                                        .map(Path::to_path_buf)
                                                                        .unwrap_or(path)
                                                                } else {
                                                                    path
                                                                });
                                                            cx.notify();
                                                        })?;
                                                    }
                                                }
                                                Ok::<(), anyhow::Error>(())
                                            })
                                            .detach();
                                    })),
                            )
                            .child(
                                div()
                                    .id("rescan-global-java")
                                    .px(px(10.))
                                    .h(px(28.))
                                    .flex()
                                    .items_center()
                                    .rounded_md()
                                    .bg(rgb(theme_control()))
                                    .text_xs()
                                    .cursor_pointer()
                                    .child("重新扫描")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.service.detect_java();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("use-scanned-java")
                                    .px(px(10.))
                                    .h(px(28.))
                                    .flex()
                                    .items_center()
                                    .rounded_md()
                                    .bg(rgb(theme_control()))
                                    .text_xs()
                                    .cursor_pointer()
                                    .child("使用扫描结果")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(option) = this.java_options.first() {
                                            this.settings.java_path = Some(option.home.clone());
                                        }
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(number_row(
                        "新实例最小内存（MB）",
                        settings.min_mem_mb.to_string(),
                        "settings-min-dec",
                        "settings-min-inc",
                        cx,
                    ))
                    .child(number_row(
                        "新实例最大内存（MB）",
                        settings.max_mem_mb.to_string(),
                        "settings-max-dec",
                        "settings-max-inc",
                        cx,
                    ))
                    .child(jvm_field)
                    .child(modal_actions(
                        cx,
                        "cancel-settings",
                        |_window| {},
                        |this, _, cx| {
                            this.show_settings = false;
                            cx.notify();
                        },
                        "保存设置",
                        |this, _, cx| this.save_settings_ui(cx),
                    )),
            ),
        )
    }

    fn context_modal(&mut self, cx: &mut Context<Self>) -> Div {
        let instance = self.context_instance();
        let name = instance
            .as_ref()
            .map(|instance| instance.name().to_string())
            .unwrap_or_else(|| "实例".to_string());
        let action = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .w_full()
                .h(px(34.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded_md()
                .hover(|style| style.bg(rgb(theme_control())))
                .text_sm()
                .cursor_pointer()
                .child(label)
        };
        let icon_chip = |id: &'static str, label: &'static str, icon: &'static str| {
            div()
                .id(id)
                .h(px(28.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded_md()
                .bg(rgb(theme_control()))
                .text_xs()
                .cursor_pointer()
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_context_icon(icon.to_string(), cx);
                }))
        };
        modal_overlay().child(
            modal_card(520.).child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(name),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme_muted()))
                            .child("实例操作 · 右键菜单"),
                    )
                    .child(action("ctx-launch", "启动").on_click(cx.listener(
                        |this, _, window, cx| {
                            this.show_context = false;
                            this.launch_or_stop(window, cx);
                        },
                    )))
                    .child(action("ctx-edit", "编辑").on_click(cx.listener(
                        |this, _, window, cx| {
                            this.show_context = false;
                            this.open_edit(window, cx);
                        },
                    )))
                    .child(Self::context_separator())
                    .child(action("ctx-folder", "打开文件夹").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.show_context = false;
                            this.open_folder(false, cx);
                        },
                    )))
                    .child(action("ctx-export", "导出实例").on_click(cx.listener(
                        |this, _, window, cx| {
                            this.show_context = false;
                            this.export_selected(window, cx);
                        },
                    )))
                    .child(Self::context_separator())
                    .child(
                        action("ctx-clone", "复制实例（Clone）").on_click(cx.listener(
                            |this, _, _, cx| {
                                this.clone_context_instance(cx);
                            },
                        )),
                    )
                    .child(action("ctx-delete", "删除实例").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.show_context = false;
                            this.show_delete_confirm = true;
                            cx.notify();
                        },
                    )))
                    .child(Self::context_separator())
                    .child(
                        div()
                            .mt(px(2.))
                            .text_xs()
                            .text_color(rgb(theme_muted()))
                            .child("自定义图标"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(icon_chip("icon-grass", "草方块", "grass"))
                            .child(icon_chip("icon-chest", "箱子", "chest"))
                            .child(icon_chip("icon-diamond", "钻石", "diamond"))
                            .child(icon_chip("icon-fabric", "Fabric", "fabric"))
                            .child(icon_chip("icon-forge", "Forge", "forge"))
                            .child(
                                div()
                                    .id("icon-local")
                                    .h(px(28.))
                                    .px(px(10.))
                                    .flex()
                                    .items_center()
                                    .rounded_md()
                                    .bg(rgb(theme_control()))
                                    .text_xs()
                                    .cursor_pointer()
                                    .child("本地图片…")
                                    .on_click(cx.listener(|_this, _, window, cx| {
                                        let receiver = cx.prompt_for_paths(PathPromptOptions {
                                            files: true,
                                            directories: false,
                                            multiple: false,
                                            prompt: Some("选择实例图标".into()),
                                        });
                                        let entity = cx.entity().downgrade();
                                        window
                                            .spawn(cx, async move |cx| {
                                                if let Ok(Ok(Some(paths))) = receiver.await {
                                                    if let Some(path) = paths.into_iter().next() {
                                                        entity.update(cx, |this, cx| {
                                                            this.set_context_icon(
                                                                path.display().to_string(),
                                                                cx,
                                                            );
                                                        })?;
                                                    }
                                                }
                                                Ok::<(), anyhow::Error>(())
                                            })
                                            .detach();
                                    })),
                            ),
                    )
                    .child(
                        div().flex().justify_end().child(
                            div()
                                .id("close-context")
                                .px(px(12.))
                                .h(px(30.))
                                .flex()
                                .items_center()
                                .rounded_md()
                                .bg(rgb(theme_control()))
                                .text_sm()
                                .cursor_pointer()
                                .child("关闭")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_context = false;
                                    cx.notify();
                                })),
                        ),
                    ),
            ),
        )
    }

    fn delete_confirm_modal(&mut self, cx: &mut Context<Self>) -> Div {
        let name = self
            .context_instance()
            .map(|instance| instance.name().to_string())
            .unwrap_or_else(|| "实例".to_string());
        modal_overlay().child(
            modal_card(460.).child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::BOLD)
                            .child("删除实例？"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(theme_warning_text()))
                            .child(format!(
                                "将永久删除「{name}」及其 .minecraft 目录，无法撤销。"
                            )),
                    )
                    .child(modal_actions(
                        cx,
                        "cancel-delete",
                        |_window| {},
                        |this, _, cx| {
                            this.show_delete_confirm = false;
                            cx.notify();
                        },
                        "确认删除",
                        |this, _, cx| this.confirm_delete(cx),
                    )),
            ),
        )
    }

    fn add_instance_modal(&mut self, cx: &mut Context<Self>) -> Div {
        let name = self.add_name.clone();
        let search = self.add_search.clone();
        let name_field = self.text_field(
            "实例名称",
            TextField::AddName,
            "例如 1.21.4 生存",
            &name,
            cx,
        );
        let search_field = self.text_field(
            "搜索版本",
            TextField::AddSearch,
            "输入版本号过滤…",
            &search,
            cx,
        );

        let release_only = self.add_release_only;
        let versions_state = self.versions_state.clone();
        let filtered = Rc::new(self.filtered_versions());
        let count = filtered.len();
        let selected_version = self.add_selected_version.clone();
        let entity = cx.entity().downgrade();
        let version_list = if count == 0 {
            div()
                .h(px(150.))
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(rgb(theme_muted()))
                .child(match &versions_state {
                    VersionsState::Loading => "正在获取版本清单…".to_string(),
                    VersionsState::Failed(message) => format!("加载失败：{message}"),
                    _ => "没有匹配的版本".to_string(),
                })
        } else {
            let versions_for_rows = filtered.clone();
            let entity_for_rows = entity.clone();
            let selected_for_rows = selected_version.clone();
            div().h(px(150.)).child(
                uniform_list("add-version-list", count, move |range, _window, _app| {
                    let versions = versions_for_rows.clone();
                    let entity = entity_for_rows.clone();
                    let selected = selected_for_rows.clone();
                    range
                        .map(|index| {
                            let option = versions[index].clone();
                            let id = option.id.clone();
                            let is_selected = selected.as_deref() == Some(id.as_str());
                            let entity = entity.clone();
                            div()
                                .id(SharedString::from(format!("version-{id}")))
                                .w_full()
                                .h(px(28.))
                                .px(px(10.))
                                .flex()
                                .items_center()
                                .justify_between()
                                .rounded_md()
                                .text_sm()
                                .when(is_selected, |row| {
                                    row.bg(rgb(theme_selected()))
                                        .text_color(rgb(theme_accent_dark()))
                                })
                                .hover(|style| style.bg(rgb(theme_control_hover())))
                                .cursor_pointer()
                                .child(id.clone())
                                .child(div().text_xs().text_color(rgb(theme_muted())).child(
                                    format!(
                                                "{} · {}",
                                                option.version_type,
                                                option
                                                    .release_time
                                                    .get(..10)
                                                    .unwrap_or(option.release_time.as_str())
                                            ),
                                ))
                                .on_click(move |_, _window, app| {
                                    let _ = entity.update(app, |this, cx| {
                                        this.choose_version(&id, cx);
                                    });
                                })
                        })
                        .collect::<Vec<_>>()
                })
                .h(px(150.)),
            )
        };

        let modal_header = self.modal_header(
            "新建实例",
            "选择加载器和游戏版本，目录与 mmc-pack 将自动生成",
            cx,
        );

        let loader_chip =
            |label: &str, choice: LoaderChoice, enabled: bool, cx: &mut Context<Self>| {
                let selected = self.add_loader == choice && enabled;
                let mut chip = div()
                    .id(SharedString::from(format!("loader-{label}")))
                    .px(px(10.))
                    .h(px(28.))
                    .rounded_md()
                    .border_1()
                    .border_color(if selected {
                        rgb(theme_accent())
                    } else {
                        rgb(theme_line())
                    })
                    .bg(if selected {
                        rgb(theme_selected())
                    } else {
                        rgb(theme_surface())
                    })
                    .text_sm()
                    .text_color(if !enabled {
                        rgb(theme_disabled())
                    } else if selected {
                        rgb(theme_accent_dark())
                    } else {
                        rgb(theme_text_secondary())
                    })
                    .flex()
                    .items_center()
                    .child(label.to_string());
                if enabled {
                    chip = chip
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.choose_loader(choice, cx);
                        }));
                } else {
                    chip = chip.child(
                        div()
                            .ml(px(6.))
                            .text_xs()
                            .text_color(rgb(theme_disabled()))
                            .child("4B"),
                    );
                }
                chip
            };

        let loader_entity = cx.entity().downgrade();
        let loader_versions = Rc::new(self.filtered_loader_versions());
        let loader_count = loader_versions.len();
        let loader_selected = self.add_loader_selected.clone();
        let loader_state = self.add_loader_state.clone();
        let loader_stable_only = self.add_loader_stable_only;
        let loader_list = if self.add_loader == LoaderChoice::Vanilla {
            div().into_any_element()
        } else if loader_count == 0 {
            div()
                .h(px(88.))
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(rgb(theme_muted()))
                .child(match &loader_state {
                    VersionsState::Loading => "正在获取加载器版本…".to_string(),
                    VersionsState::Failed(message) => format!("加载失败：{message}"),
                    _ => "没有匹配的加载器版本".to_string(),
                })
                .into_any_element()
        } else {
            let rows = loader_versions.clone();
            let entity = loader_entity.clone();
            let selected = loader_selected.clone();
            div()
                .h(px(88.))
                .child(
                    uniform_list(
                        "add-loader-version-list",
                        loader_count,
                        move |range, _window, _app| {
                            let versions = rows.clone();
                            let entity = entity.clone();
                            let selected = selected.clone();
                            range
                                .map(|index| {
                                    let version = versions[index].version.clone();
                                    let is_selected = selected.as_deref() == Some(version.as_str());
                                    let stable = versions[index].stable;
                                    let entity = entity.clone();
                                    let id = version.clone();
                                    div()
                                        .id(SharedString::from(format!("loader-version-{version}")))
                                        .w_full()
                                        .h(px(26.))
                                        .px(px(10.))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .rounded_md()
                                        .text_sm()
                                        .when(is_selected, |row| {
                                            row.bg(rgb(theme_selected()))
                                                .text_color(rgb(theme_accent_dark()))
                                        })
                                        .hover(|style| style.bg(rgb(theme_control_hover())))
                                        .cursor_pointer()
                                        .child(version.clone())
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(theme_muted()))
                                                .child(if stable { "稳定" } else { "测试" }),
                                        )
                                        .on_click(move |_, _window, app| {
                                            let _ = entity.update(app, |this, cx| {
                                                this.add_loader_selected = Some(id.clone());
                                                cx.notify();
                                            });
                                        })
                                })
                                .collect::<Vec<_>>()
                        },
                    )
                    .h(px(88.)),
                )
                .into_any_element()
        };

        modal_overlay()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.close_all_modals(cx);
                }),
            )
            .track_focus(&self.text_focus)
            .on_key_down(cx.listener(|this, event, window, cx| this.modal_key(event, window, cx)))
            .child(
                modal_card(760.)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(modal_header)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(12.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .px(px(12.))
                                            .h(px(30.))
                                            .flex()
                                            .items_center()
                                            .rounded_md()
                                            .bg(rgb(theme_selected()))
                                            .text_color(rgb(theme_accent_dark()))
                                            .text_sm()
                                            .child("普通实例"),
                                    )
                                    .child(
                                        div()
                                            .id("tab-modpacks")
                                            .px(px(12.))
                                            .h(px(30.))
                                            .flex()
                                            .items_center()
                                            .rounded_md()
                                            .text_sm()
                                            .cursor_pointer()
                                            .hover(|style| style.bg(rgb(theme_control())))
                                            .child("Modrinth 整合包")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.open_packs(cx);
                                            })),
                                    ),
                            )
                            .child(name_field)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(theme_muted()))
                                            .child("加载器："),
                                    )
                                    .child(loader_chip(
                                        "原版 (None)",
                                        LoaderChoice::Vanilla,
                                        true,
                                        cx,
                                    ))
                                    .child(loader_chip("Fabric", LoaderChoice::Fabric, true, cx))
                                    .child(loader_chip("Quilt", LoaderChoice::Quilt, true, cx))
                                    .child(loader_chip("Forge", LoaderChoice::Forge, true, cx))
                                    .child(loader_chip(
                                        "NeoForge",
                                        LoaderChoice::NeoForge,
                                        true,
                                        cx,
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_end()
                                    .justify_between()
                                    .gap(px(10.))
                                    .child(div().flex_1().child(search_field))
                                    .child(
                                        div()
                                            .id("release-only")
                                            .h(px(34.))
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .text_sm()
                                            .cursor_pointer()
                                            .child(
                                                div()
                                                    .size(px(16.))
                                                    .rounded_sm()
                                                    .border_1()
                                                    .border_color(if release_only {
                                                        rgb(theme_accent())
                                                    } else {
                                                        rgb(theme_line())
                                                    })
                                                    .bg(if release_only {
                                                        rgb(theme_accent())
                                                    } else {
                                                        rgb(theme_surface())
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_color(rgb(theme_on_accent()))
                                                    .text_xs()
                                                    .when(release_only, |el| {
                                                        el.child(
                                                            Icon::Check
                                                                .render(13., theme_on_accent()),
                                                        )
                                                    }),
                                            )
                                            .child("仅正式版")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.add_release_only = !this.add_release_only;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        div()
                                            .id("reload-versions")
                                            .px(px(10.))
                                            .h(px(34.))
                                            .flex()
                                            .items_center()
                                            .rounded_md()
                                            .bg(rgb(theme_control()))
                                            .border_1()
                                            .border_color(rgb(theme_line()))
                                            .text_sm()
                                            .cursor_pointer()
                                            .child("刷新")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.reload_versions(cx);
                                            })),
                                    ),
                            )
                            .child(version_list)
                            .when(self.add_loader != LoaderChoice::Vanilla, |modal| {
                                modal
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(8.))
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(rgb(theme_muted()))
                                                            .child(format!(
                                                                "{} 加载器版本",
                                                                self.add_loader.label()
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(rgb(theme_accent_dark()))
                                                            .child(
                                                                self.add_loader_selected
                                                                    .clone()
                                                                    .unwrap_or_else(|| {
                                                                        "未选择".to_string()
                                                                    }),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id("loader-stable-only")
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .text_xs()
                                                    .text_color(rgb(theme_muted()))
                                                    .cursor_pointer()
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(4.))
                                                            .child(
                                                                if loader_stable_only {
                                                                    Icon::Check
                                                                } else {
                                                                    Icon::Square
                                                                }
                                                                .render(12., theme_muted()),
                                                            )
                                                            .child("仅稳定版"),
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.add_loader_stable_only =
                                                            !this.add_loader_stable_only;
                                                        this.add_loader_selected = this
                                                            .filtered_loader_versions()
                                                            .first()
                                                            .map(|version| version.version.clone());
                                                        cx.notify();
                                                    })),
                                            ),
                                    )
                                    .child(loader_list)
                            })
                            .child(modal_actions(
                                cx,
                                "cancel-add-instance",
                                |_window| {},
                                |this, _, cx| {
                                    this.close_all_modals(cx);
                                },
                                "创建实例",
                                |this, _, cx| this.create_instance(cx),
                            )),
                    ),
            )
    }

    fn edit_modal(&mut self, cx: &mut Context<Self>) -> Div {
        let name = self.edit_name.clone();
        let min = self.edit_min.clone();
        let max = self.edit_max.clone();
        let jvm = self.edit_jvm.clone();
        let name_field = self.text_field("实例名称", TextField::EditName, "实例名称", &name, cx);
        let min_field = self.text_field("最小内存（MB）", TextField::EditMin, "512", &min, cx);
        let max_field = self.text_field("最大内存（MB）", TextField::EditMax, "4096", &max, cx);
        let jvm_field = self.text_field(
            "自定义 JVM 参数",
            TextField::EditJvm,
            "-XX:+UseG1GC …",
            &jvm,
            cx,
        );

        let java_options = self.java_options.clone();
        let selected_java = self.edit_java_path.clone();
        let loading = self.java_loading;
        let mut java_rows = div().flex().flex_col().gap(px(3.));
        java_rows = java_rows.child(java_row(
            "自动匹配（按版本需求）",
            selected_java.is_none(),
            cx,
            |this, _, cx| this.choose_java(None, cx),
        ));
        for option in java_options {
            let path = option.home.clone();
            java_rows = java_rows.child(java_row(
                &option.label,
                selected_java.as_deref() == Some(path.as_path()),
                cx,
                move |this, _, cx| this.choose_java(Some(path.clone()), cx),
            ));
        }

        let edit_root = self.edit_root.clone();
        modal_overlay()
            .track_focus(&self.text_focus)
            .on_key_down(cx.listener(|this, event, window, cx| this.modal_key(event, window, cx)))
            .child(
                modal_card(600.).child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .child(
                            div()
                                .text_lg()
                                .font_weight(gpui::FontWeight::BOLD)
                                .child("编辑实例"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .id("edit-tab-settings")
                                        .px(px(12.))
                                        .h(px(28.))
                                        .flex()
                                        .items_center()
                                        .rounded_md()
                                        .text_sm()
                                        .cursor_pointer()
                                        .when(self.edit_tab == EditTab::Settings, |tab| {
                                            tab.bg(rgb(theme_selected()))
                                                .text_color(rgb(theme_accent_dark()))
                                        })
                                        .child("设置")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.edit_tab = EditTab::Settings;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    div()
                                        .id("edit-tab-mods")
                                        .px(px(12.))
                                        .h(px(28.))
                                        .flex()
                                        .items_center()
                                        .rounded_md()
                                        .text_sm()
                                        .cursor_pointer()
                                        .when(self.edit_tab == EditTab::Mods, |tab| {
                                            tab.bg(rgb(theme_selected()))
                                                .text_color(rgb(theme_accent_dark()))
                                        })
                                        .child(format!("模组 ({})", self.local_mods.len()))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.edit_tab = EditTab::Mods;
                                            this.reload_local_mods();
                                            cx.notify();
                                        })),
                                )
                                .child(div().flex_1())
                                .child(div().text_xs().text_color(rgb(theme_muted())).child(
                                    format!(
                                            "{} · {}",
                                            self.current_edit_instance()
                                                .map(|instance| format!(
                                                    "{} {}",
                                                    instance.loader().display_name(),
                                                    instance.loader_version().unwrap_or("")
                                                ))
                                                .unwrap_or_else(|| "未知实例".to_string()),
                                            "Modrinth 无需 API Key"
                                        ),
                                )),
                        )
                        .when(self.edit_tab == EditTab::Settings, |modal| {
                            modal
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(10.))
                                        .child(div().flex_1().child(name_field)),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(10.))
                                        .child(div().flex_1().child(min_field))
                                        .child(div().flex_1().child(max_field)),
                                )
                                .child(jvm_field)
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(rgb(theme_muted()))
                                                        .child("Java 路径"),
                                                )
                                                .child(
                                                    div()
                                                        .id("rescan-java")
                                                        .text_xs()
                                                        .text_color(rgb(theme_accent_dark()))
                                                        .cursor_pointer()
                                                        .child(if loading {
                                                            "扫描中…"
                                                        } else {
                                                            "重新扫描"
                                                        })
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.java_loading = true;
                                                            this.service.detect_java();
                                                            cx.notify();
                                                        })),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .h(px(120.))
                                                .overflow_hidden()
                                                .flex()
                                                .flex_col()
                                                .gap(px(3.))
                                                .child(java_rows),
                                        ),
                                )
                        })
                        .when(self.edit_tab == EditTab::Mods, |modal| {
                            modal.child(self.mods_panel(cx))
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .id("open-game-folder")
                                        .text_xs()
                                        .text_color(rgb(theme_accent_dark()))
                                        .cursor_pointer()
                                        .child("打开 .minecraft 目录")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(root) = &edit_root {
                                                let path = root.join(".minecraft");
                                                match open_path(&path) {
                                                    Ok(()) => {
                                                        this.status =
                                                            format!("已打开：{}", path.display())
                                                    }
                                                    Err(error) => {
                                                        this.status =
                                                            format!("打开文件夹失败：{error}")
                                                    }
                                                }
                                            }
                                            cx.notify();
                                        })),
                                )
                                .child(modal_actions(
                                    cx,
                                    "cancel-edit",
                                    |_window| {},
                                    |this, _, cx| {
                                        this.show_edit = false;
                                        this.active_field = None;
                                        cx.notify();
                                    },
                                    "保存",
                                    |this, _, cx| this.save_edit(cx),
                                )),
                        ),
                ),
            )
    }

    fn mod_search_modal(&mut self, cx: &mut Context<Self>) -> Div {
        let instance = self.current_edit_instance();
        let is_modded = instance
            .as_ref()
            .map(|instance| instance.loader().is_modded())
            .unwrap_or(false);
        let loader_label = instance
            .as_ref()
            .map(|instance| instance.loader().display_name().to_string())
            .unwrap_or_else(|| "未知".to_string());
        if !is_modded {
            return self.modal_shell(
                640.,
                "添加模组",
                "原版实例不能从 Modrinth 安装模组",
                div()
                    .p(px(12.))
                    .rounded_lg()
                    .bg(rgb(theme_warning_bg()))
                    .text_sm()
                    .text_color(rgb(theme_warning_text()))
                    .child("请先创建一个 Fabric、Quilt、Forge 或 NeoForge 实例，或使用「从本地导入」添加 jar。"),
                cx,
            );
        }
        let query = self.mod_search_query.clone();
        let search_field = self.text_field(
            "Modrinth 搜索",
            TextField::ModQuery,
            "例如 Sodium / Fabric API",
            &query,
            cx,
        );
        let results = self.mod_search_results.clone();
        let entity = cx.entity().downgrade();
        let mut list = div().flex().flex_col();
        if results.is_empty() {
            list = list.child(
                div()
                    .h(px(120.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(rgb(theme_muted()))
                    .child(if self.mod_search_loading {
                        "正在搜索 Modrinth…"
                    } else {
                        "输入关键词后搜索，结果会按当前实例版本与加载器过滤"
                    }),
            );
        }
        for hit in results {
            let project_id = hit.project_id.clone();
            let entity = entity.clone();
            let description = if hit.description.is_empty() {
                format!("下载 {}", hit.downloads)
            } else {
                hit.description.clone()
            };
            list = list.child(
                div()
                    .px(px(10.))
                    .py(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .border_b_1()
                    .border_color(rgb(theme_line_soft()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(hit.title.clone()),
                            )
                            .child(faded_description(description)),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "modal-install-mod-{}",
                                hit.project_id
                            )))
                            .px(px(10.))
                            .h(px(28.))
                            .flex()
                            .items_center()
                            .rounded_md()
                            .bg(rgb(theme_accent()))
                            .text_color(rgb(theme_on_accent()))
                            .text_xs()
                            .cursor_pointer()
                            .child("安装")
                            .on_click(move |_, _, app| {
                                let _ = entity.update(app, |this, cx| {
                                    this.install_mod(&project_id, cx);
                                });
                            }),
                    ),
            );
        }
        let body = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(8.))
                    .child(div().flex_1().child(search_field))
                    .child(
                        div()
                            .id("modal-mod-search")
                            .h(px(34.))
                            .px(px(14.))
                            .flex()
                            .items_center()
                            .rounded_md()
                            .bg(rgb(theme_accent()))
                            .text_color(rgb(theme_on_accent()))
                            .text_sm()
                            .cursor_pointer()
                            .child(if self.mod_search_loading {
                                "搜索中…"
                            } else {
                                "搜索"
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.run_mod_search(cx))),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme_muted()))
                    .child(format!("自动限定当前 MC 版本与 {} 加载器", loader_label)),
            )
            .child(
                div()
                    .id("mod-search-results")
                    .max_h(px(340.))
                    .overflow_y_scroll()
                    .child(list),
            )
            .child(
                div()
                    .min_h(px(18.))
                    .text_xs()
                    .text_color(rgb(theme_muted()))
                    .child(
                        self.mod_install_status
                            .clone()
                            .unwrap_or_else(|| "安装结果会显示在实例列表中".to_string()),
                    ),
            );
        self.modal_shell(
            700.,
            "添加模组",
            "从 Modrinth 搜索并安装，依赖会自动补齐",
            body,
            cx,
        )
    }

    fn mods_panel(&mut self, cx: &mut Context<Self>) -> Div {
        let instance = self.current_edit_instance();
        let _is_modded = instance
            .as_ref()
            .map(|instance| instance.loader().is_modded())
            .unwrap_or(false);
        let loader_label = instance
            .as_ref()
            .map(|instance| instance.loader().display_name().to_string())
            .unwrap_or_else(|| "未知".to_string());
        let menu = if self.show_mod_menu {
            Some(self.mod_add_menu(cx))
        } else {
            None
        };

        let local_mods = Rc::new(self.local_mods.clone());
        let local_count = local_mods.len();
        let updates = Rc::new(
            self.mod_updates
                .iter()
                .cloned()
                .map(|update| (update.path.clone(), update))
                .collect::<HashMap<_, _>>(),
        );
        let entity = cx.entity().downgrade();
        let local_list = if local_count == 0 {
            div()
                .h(px(116.))
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(rgb(theme_muted()))
                .child("mods 目录为空；点击「添加模组」下载或从本地导入")
                .into_any_element()
        } else {
            let rows = local_mods.clone();
            let entity = entity.clone();
            div()
                .h(px(116.))
                .child(
                    uniform_list(
                        "local-mod-list",
                        local_count,
                        move |range, _window, _app| {
                            let rows = rows.clone();
                            let entity = entity.clone();
                            range
                                .map(|index| {
                                    let item = rows[index].clone();
                                    let path = item.path.clone();
                                    let toggle_path = path.clone();
                                    let delete_path = path.clone();
                                    let enabled = item.enabled;
                                    let entity_toggle = entity.clone();
                                    let entity_delete = entity.clone();
                                    let entity_update = entity.clone();
                                    let update = updates.get(&item.path).cloned();
                                    let badge = update
                                        .as_ref()
                                        .map(|update| {
                                            div()
                                                .px(px(6.))
                                                .py(px(1.))
                                                .rounded_sm()
                                                .bg(rgb(theme_warning_bg()))
                                                .text_xs()
                                                .text_color(rgb(theme_warning_text()))
                                                .child(format!("可更新 {}", update.latest_version))
                                        })
                                        .unwrap_or_else(|| div());
                                    let update_button = update.as_ref().map(|update| {
                                        let update_for_click = update.clone();
                                        div()
                                            .id(SharedString::from(format!(
                                                "update-mod-{}",
                                                item.file_name
                                            )))
                                            .px(px(8.))
                                            .h(px(24.))
                                            .flex()
                                            .items_center()
                                            .rounded_sm()
                                            .bg(rgb(theme_warning_bg()))
                                            .text_xs()
                                            .text_color(rgb(theme_warning_text()))
                                            .cursor_pointer()
                                            .child("更新")
                                            .on_click(move |_, _, app| {
                                                let update = update_for_click.clone();
                                                let _ = entity_update.update(app, |this, cx| {
                                                    if let Some(instance) =
                                                        this.current_edit_instance()
                                                    {
                                                        this.mod_update_status = Some(format!(
                                                            "正在更新 {}…",
                                                            update.name
                                                        ));
                                                        this.service.update_mod(instance, update);
                                                        cx.notify();
                                                    }
                                                });
                                            })
                                    });
                                    div()
                                        .id(SharedString::from(format!(
                                            "local-mod-{}",
                                            item.file_name
                                        )))
                                        .w_full()
                                        .h(px(52.))
                                        .px(px(8.))
                                        .flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .border_b_1()
                                        .border_color(rgb(theme_line_soft()))
                                        .child(div().w(px(6.)).h(px(28.)).rounded_full().bg(
                                            if enabled {
                                                rgb(theme_accent())
                                            } else {
                                                rgb(theme_line())
                                            },
                                        ))
                                        .child(
                                            div()
                                                .flex_1()
                                                .flex()
                                                .flex_col()
                                                .gap(px(2.))
                                                .overflow_hidden()
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(6.))
                                                        .child(
                                                            div()
                                                                .text_sm()
                                                                .font_weight(
                                                                    gpui::FontWeight::SEMIBOLD,
                                                                )
                                                                .child(item.name.clone()),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(rgb(theme_muted()))
                                                                .child(item.version.clone()),
                                                        )
                                                        .child(badge),
                                                )
                                                .child(faded_description(
                                                    if item.description.is_empty() {
                                                        item.file_name.clone()
                                                    } else {
                                                        item.description.clone()
                                                    },
                                                )),
                                        )
                                        .children(update_button)
                                        .child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "toggle-mod-{}",
                                                    item.file_name
                                                )))
                                                .px(px(8.))
                                                .h(px(24.))
                                                .flex()
                                                .items_center()
                                                .rounded_sm()
                                                .bg(rgb(theme_control()))
                                                .text_xs()
                                                .cursor_pointer()
                                                .child(if enabled { "禁用" } else { "启用" })
                                                .on_click(move |_, _window, app| {
                                                    let _ =
                                                        entity_toggle.update(app, |this, cx| {
                                                            this.toggle_local_mod(
                                                                &toggle_path,
                                                                !enabled,
                                                                cx,
                                                            );
                                                        });
                                                }),
                                        )
                                        .child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "delete-mod-{}",
                                                    item.file_name
                                                )))
                                                .px(px(8.))
                                                .h(px(24.))
                                                .flex()
                                                .items_center()
                                                .rounded_sm()
                                                .text_xs()
                                                .text_color(rgb(theme_danger()))
                                                .cursor_pointer()
                                                .child("删除")
                                                .on_click(move |_, _window, app| {
                                                    let _ =
                                                        entity_delete.update(app, |this, cx| {
                                                            this.delete_local_mod(&delete_path, cx);
                                                        });
                                                }),
                                        )
                                })
                                .collect::<Vec<_>>()
                        },
                    )
                    .h(px(116.)),
                )
                .into_any_element()
        };

        let query = self.mod_search_query.clone();
        let _search_field = self.text_field(
            "Modrinth 搜索",
            TextField::ModQuery,
            "例如 Sodium / Fabric API",
            &query,
            cx,
        );
        let search_loading = self.mod_search_loading;
        let results = Rc::new(self.mod_search_results.clone());
        let result_count = results.len();
        let entity_results = cx.entity().downgrade();
        let _results_panel = if result_count == 0 {
            div()
                .h(px(150.))
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(rgb(theme_muted()))
                .child(if search_loading {
                    "正在搜索 Modrinth…"
                } else {
                    "输入关键词后搜索；结果会按当前实例版本与加载器过滤"
                })
                .into_any_element()
        } else {
            let rows = results.clone();
            let entity = entity_results.clone();
            div()
                .h(px(150.))
                .child(
                    uniform_list(
                        "modrinth-result-list",
                        result_count,
                        move |range, _window, _app| {
                            let rows = rows.clone();
                            let entity = entity.clone();
                            range
                                .map(|index| {
                                    let hit = rows[index].clone();
                                    let project_id = hit.project_id.clone();
                                    let entity = entity.clone();
                                    div()
                                        .id(SharedString::from(format!(
                                            "modrinth-result-{}",
                                            hit.project_id
                                        )))
                                        .w_full()
                                        .h(px(50.))
                                        .px(px(8.))
                                        .flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .border_b_1()
                                        .border_color(rgb(theme_line_soft()))
                                        .child(
                                            div()
                                                .flex_1()
                                                .flex()
                                                .flex_col()
                                                .gap(px(1.))
                                                .overflow_hidden()
                                                .child(
                                                    div()
                                                        .text_sm()
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .child(hit.title.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(rgb(theme_muted()))
                                                        .overflow_hidden()
                                                        .child(if hit.description.is_empty() {
                                                            format!("下载 {}", hit.downloads)
                                                        } else {
                                                            hit.description.clone()
                                                        }),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(theme_muted()))
                                                .child(format!("{} 下载", hit.downloads)),
                                        )
                                        .child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "install-mod-{}",
                                                    hit.project_id
                                                )))
                                                .px(px(10.))
                                                .h(px(26.))
                                                .flex()
                                                .items_center()
                                                .rounded_md()
                                                .bg(rgb(theme_accent()))
                                                .text_color(rgb(theme_on_accent()))
                                                .text_xs()
                                                .cursor_pointer()
                                                .child("安装")
                                                .on_click(move |_, _window, app| {
                                                    let _ = entity.update(app, |this, cx| {
                                                        this.install_mod(&project_id, cx);
                                                    });
                                                }),
                                        )
                                })
                                .collect::<Vec<_>>()
                        },
                    )
                    .h(px(150.)),
                )
                .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme_muted()))
                            .child(format!("本地模组 · {} 个 · {}", local_count, loader_label)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .relative()
                                    .child(
                                        div()
                                            .id("mod-add")
                                            .h(px(28.))
                                            .px(px(10.))
                                            .flex()
                                            .items_center()
                                            .gap(px(5.))
                                            .rounded_md()
                                            .bg(rgb(theme_accent()))
                                            .text_color(rgb(theme_on_accent()))
                                            .text_xs()
                                            .cursor_pointer()
                                            .hover(|style| style.opacity(0.9))
                                            .child(Icon::Plus.render(13., theme_on_accent()))
                                            .child("添加模组")
                                            .child(Icon::ChevronDown.render(11., theme_on_accent()))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.show_mod_menu = !this.show_mod_menu;
                                                cx.notify();
                                            })),
                                    )
                                    .children(menu.map(|menu| {
                                        div()
                                            .absolute()
                                            .top(px(34.))
                                            .right(px(0.))
                                            .w(px(168.))
                                            .child(menu)
                                            .with_animation(
                                                "mod-add-menu",
                                                Animation::new(Duration::from_millis(120)),
                                                |el, delta| {
                                                    el.opacity(delta).mt(px((1.0 - delta) * -4.0))
                                                },
                                            )
                                    })),
                            )
                            .child(
                                div()
                                    .id("check-mod-updates")
                                    .text_xs()
                                    .text_color(rgb(theme_warning_text()))
                                    .cursor_pointer()
                                    .child("检查更新")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.mod_update_status = Some("正在检查更新…".to_string());
                                        if let Some(instance) = this.current_edit_instance() {
                                            this.service.check_mod_updates(instance);
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("refresh-local-mods")
                                    .text_xs()
                                    .text_color(rgb(theme_accent_dark()))
                                    .cursor_pointer()
                                    .child("刷新列表")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.reload_local_mods();
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(local_list)
            .when_some(self.mod_update_status.clone(), |panel, message| {
                panel.child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme_warning_text()))
                        .child(message),
                )
            })
            .child(
                div()
                    .min_h(px(18.))
                    .text_xs()
                    .text_color(rgb(theme_muted()))
                    .child(self.mod_install_status.clone().unwrap_or_else(|| {
                        "CurseForge 暂不接入（不发送 x-api-key 请求）".to_string()
                    })),
            )
    }

    fn logs_panel(&mut self, cx: &mut Context<Self>) -> Div {
        let logs = self.logs.clone();
        let logs_for_list = logs.clone();
        let filter = self.log_filter.clone();
        let indices: Rc<Vec<usize>> = Rc::new(
            logs.borrow()
                .iter()
                .enumerate()
                .filter(|(_, line)| match &filter {
                    None => true,
                    Some(id) => line.instance_id == *id,
                })
                .map(|(index, _)| index)
                .collect(),
        );
        let count = indices.len();
        let mut info = 0usize;
        let mut warn = 0usize;
        let mut error = 0usize;
        {
            let logs = logs.borrow();
            for index in indices.iter() {
                match logs[*index].level {
                    LogLevel::Info => info += 1,
                    LogLevel::Warn => warn += 1,
                    LogLevel::Error => error += 1,
                }
            }
        }
        let auto_scroll = self.auto_scroll;
        let list_indices = indices.clone();
        let list = div().h(px(220.)).child(
            uniform_list("game-log-list", count, move |range, _window, _app| {
                let logs = logs_for_list.clone();
                let logs = logs.borrow();
                let indices = list_indices.clone();
                range
                    .map(|index| {
                        let line = &logs[indices[index]];
                        let color = match line.level {
                            LogLevel::Info => rgb(theme_text_secondary()),
                            LogLevel::Warn => rgb(theme_warning_text()),
                            LogLevel::Error => rgb(theme_danger()),
                        };
                        div()
                            .h(px(22.))
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .w(px(44.))
                                    .text_xs()
                                    .text_color(color)
                                    .child(line.level.label().to_string()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .overflow_hidden()
                                    .text_xs()
                                    .text_color(color)
                                    .child(line.text.clone()),
                            )
                    })
                    .collect::<Vec<_>>()
            })
            .h(px(220.))
            .track_scroll(&self.log_scroll),
        );

        let filter_options: Vec<(Option<String>, String, usize)> = {
            let logs_ref = logs.borrow();
            let mut options = vec![(None, "全部实例".to_string(), logs_ref.len())];
            for instance in &self.instances {
                let id = instance_key(instance);
                let log_count = logs_ref
                    .iter()
                    .filter(|line| line.instance_id == id)
                    .count();
                options.push((Some(id), instance.name().to_string(), log_count));
            }
            options
        };

        let mut panel = div()
            .relative()
            .h(px(246.))
            .flex()
            .flex_col()
            .bg(rgb(theme_surface_alt()))
            .border_t_1()
            .border_color(rgb(theme_line()))
            .child(
                div()
                    .h(px(26.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(rgb(theme_line()))
                    .text_xs()
                    .text_color(rgb(theme_muted()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child("游戏日志"),
                            )
                            .child(
                                div()
                                    .id("toggle-log-filter")
                                    .cursor_pointer()
                                    .rounded_sm()
                                    .px(px(6.))
                                    .bg(rgb(theme_selected()))
                                    .text_color(rgb(theme_selected_text()))
                                    .child(format!("实例：{}", self.log_filter_label()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_log_filter = !this.show_log_filter;
                                        cx.notify();
                                    })),
                            )
                            .child(format!("INFO {info}"))
                            .child(format!("WARN {warn}"))
                            .child(format!("ERROR {error}")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .child(
                                div()
                                    .id("toggle-auto-scroll")
                                    .cursor_pointer()
                                    .child(if auto_scroll {
                                        "自动滚动：开"
                                    } else {
                                        "自动滚动：关"
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.auto_scroll = !this.auto_scroll;
                                        if this.auto_scroll {
                                            this.log_scroll.scroll_to_bottom();
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("clear-logs")
                                    .cursor_pointer()
                                    .child("清空")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.logs.borrow_mut().clear();
                                        this.log_info = 0;
                                        this.log_warn = 0;
                                        this.log_error = 0;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("close-logs")
                                    .cursor_pointer()
                                    .child("收起")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_logs = false;
                                        this.show_log_filter = false;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(if count == 0 {
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(rgb(theme_muted()))
                    .child(if self.logs.borrow().is_empty() {
                        "启动游戏后，stdout / stderr 会实时显示在这里"
                    } else {
                        "当前实例暂无日志"
                    })
                    .into_any_element()
            } else {
                list.into_any_element()
            })
            .child(div().h(px(2.)));

        if self.show_log_filter {
            let mut popup = div()
                .occlude()
                .absolute()
                .top(px(26.))
                .left(px(84.))
                .w(px(210.))
                .max_h(px(180.))
                .rounded_md()
                .bg(rgb(theme_surface()))
                .border_1()
                .border_color(rgb(theme_line()))
                .p(px(4.))
                .flex()
                .flex_col()
                .gap(px(2.));
            for (id, label, log_count) in filter_options {
                let selected = self.log_filter == id;
                let id_for_click = id.clone();
                popup = popup.child(
                    div()
                        .id(SharedString::from(format!(
                            "log-filter-{}",
                            id.as_deref().unwrap_or("all")
                        )))
                        .h(px(28.))
                        .px(px(8.))
                        .rounded_sm()
                        .flex()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .text_xs()
                        .when(selected, |style| {
                            style
                                .bg(rgb(theme_selected()))
                                .text_color(rgb(theme_selected_text()))
                        })
                        .child(label)
                        .child(log_count.to_string())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.log_filter = id_for_click.clone();
                            this.show_log_filter = false;
                            this.log_scroll.scroll_to_bottom();
                            cx.notify();
                        })),
                );
            }
            panel = panel.child(popup);
        }

        panel
    }
}

impl Render for NmclApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(theme_bg()))
            .text_color(rgb(theme_ink()))
            .font_family(SharedString::from("Microsoft YaHei UI"))
            .child(self.titlebar(window, cx))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .min_h_0()
                    .child(self.nav_sidebar(cx))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(self.page_content(cx)),
                    ),
            )
            .child(self.status_bar());

        let closing = self.modal_closing;
        if self.show_add_instance {
            root = root.child(
                div()
                    .absolute()
                    .inset_0()
                    .child(self.add_instance_modal(cx))
                    .with_animation(
                        SharedString::from(format!("modal-add-{closing}")),
                        Animation::new(Duration::from_millis(180)),
                        move |el, delta| el.opacity(if closing { 1.0 - delta } else { delta }),
                    ),
            );
        }
        if self.show_add_account {
            root = root.child(
                div()
                    .absolute()
                    .inset_0()
                    .child(self.add_account_modal(cx))
                    .with_animation(
                        SharedString::from(format!("modal-account-{closing}")),
                        Animation::new(Duration::from_millis(180)),
                        move |el, delta| el.opacity(if closing { 1.0 - delta } else { delta }),
                    ),
            );
        }
        if self.show_packs {
            root = root.child(
                div()
                    .absolute()
                    .inset_0()
                    .child(self.pack_modal(cx))
                    .with_animation(
                        SharedString::from(format!("modal-pack-{closing}")),
                        Animation::new(Duration::from_millis(180)),
                        move |el, delta| el.opacity(if closing { 1.0 - delta } else { delta }),
                    ),
            );
        }
        if self.show_context {
            root = root.child(
                div()
                    .absolute()
                    .inset_0()
                    .child(self.context_modal(cx))
                    .with_animation(
                        SharedString::from(format!("modal-context-{closing}")),
                        Animation::new(Duration::from_millis(150)),
                        move |el, delta| el.opacity(if closing { 1.0 - delta } else { delta }),
                    ),
            );
        }
        if self.show_delete_confirm {
            root = root.child(
                div()
                    .absolute()
                    .inset_0()
                    .child(self.delete_confirm_modal(cx))
                    .with_animation(
                        SharedString::from(format!("modal-delete-{closing}")),
                        Animation::new(Duration::from_millis(150)),
                        move |el, delta| el.opacity(if closing { 1.0 - delta } else { delta }),
                    ),
            );
        }
        if let Some(kind) = self.show_content_add {
            root = root.child(
                div()
                    .absolute()
                    .inset_0()
                    .child(self.content_add_modal(kind, cx))
                    .with_animation(
                        SharedString::from(format!("modal-content-{closing}")),
                        Animation::new(Duration::from_millis(180)),
                        move |el, delta| el.opacity(if closing { 1.0 - delta } else { delta }),
                    ),
            );
        }
        if self.show_mod_search {
            root = root.child(
                div()
                    .absolute()
                    .inset_0()
                    .child(self.mod_search_modal(cx))
                    .with_animation(
                        SharedString::from(format!("modal-mod-{closing}")),
                        Animation::new(Duration::from_millis(180)),
                        move |el, delta| el.opacity(if closing { 1.0 - delta } else { delta }),
                    ),
            );
        }
        root
    }
}

fn path_of_kind(kind: &str) -> DetailTab {
    if kind == "shader" {
        DetailTab::Shaders
    } else {
        DetailTab::Packs
    }
}

fn instance_icon_badge(icon_key: &str, instance_root: &Path) -> AnyElement {
    let path = if Path::new(icon_key).is_absolute() {
        PathBuf::from(icon_key)
    } else {
        instance_root.join(icon_key)
    };
    if path.is_file() {
        return img(path)
            .size(px(30.))
            .rounded_md()
            .object_fit(gpui::ObjectFit::Contain)
            .into_any_element();
    }
    let (icon, color) = match icon_key {
        "chest" => (Icon::Chest, 0xb45309),
        "diamond" => (Icon::Diamond, 0x0891b2),
        "fabric" => (Icon::Fabric, 0x0f9d8f),
        "forge" => (Icon::Forge, 0x7c3aed),
        "neoforge" => (Icon::NeoForge, 0xc2410c),
        _ => (Icon::GrassBlock, 0x16a34a),
    };
    div()
        .size(px(30.))
        .rounded_md()
        .bg(rgb(color))
        .flex()
        .items_center()
        .justify_center()
        .text_color(rgb(theme_on_accent()))
        .child(icon.render(19., theme_on_accent()))
        .into_any_element()
}

fn copy_content_files(paths: &[PathBuf], target: &Path) -> (usize, usize) {
    if std::fs::create_dir_all(target).is_err() {
        return (0, paths.len());
    }
    let mut ok = 0;
    let mut failed = 0;
    for path in paths {
        let Some(name) = path.file_name() else {
            failed += 1;
            continue;
        };
        let valid = if path.is_dir() {
            true
        } else {
            path.extension()
                .and_then(|ext| ext.to_str())
                .map(|ext| ext.eq_ignore_ascii_case("zip"))
                .unwrap_or(false)
        };
        let destination = target.join(name);
        if !valid || destination.exists() {
            failed += 1;
            continue;
        }
        let copied = if path.is_dir() {
            copy_dir_recursive(path, &destination).is_ok()
        } else {
            std::fs::copy(path, &destination).is_ok()
        };
        if copied {
            ok += 1;
        } else {
            failed += 1;
        }
    }
    (ok, failed)
}

fn copy_mod_files(paths: &[PathBuf], target: &Path) -> (usize, usize) {
    if std::fs::create_dir_all(target).is_err() {
        return (0, paths.len());
    }
    let mut ok = 0;
    let mut failed = 0;
    for path in paths {
        let valid = path.is_file()
            && path
                .extension()
                .and_then(|ext| ext.to_str())
                .map(|ext| ext.eq_ignore_ascii_case("jar"))
                .unwrap_or(false);
        let Some(name) = path.file_name() else {
            failed += 1;
            continue;
        };
        let destination = target.join(name);
        if !valid || destination.exists() || std::fs::copy(path, &destination).is_err() {
            failed += 1;
        } else {
            ok += 1;
        }
    }
    (ok, failed)
}

fn copy_dir_recursive(source: &Path, target: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(target)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let destination = target.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_recursive(&entry.path(), &destination)?;
        } else {
            std::fs::copy(entry.path(), destination)?;
        }
    }
    Ok(())
}

fn faded_description(text: String) -> Div {
    let long = text.chars().count() > 30;
    div()
        .relative()
        .w_full()
        .h(px(16.))
        .overflow_hidden()
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme_muted()))
                .truncate()
                .child(text),
        )
        .when(long, |line| {
            line.child(div().absolute().top_0().right_0().h(px(16.)).w(px(44.)).bg(
                gpui::linear_gradient(
                    90.,
                    gpui::linear_color_stop(rgb(theme_bg()).opacity(0.0), 0.0),
                    gpui::linear_color_stop(rgb(theme_bg()), 1.0),
                ),
            ))
        })
}

fn modal_overlay() -> Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgba(overlay()))
}

fn modal_card(width: f32) -> Div {
    div()
        .w(px(width))
        .p(px(22.))
        .flex()
        .flex_col()
        .gap(px(14.))
        .rounded(px(12.))
        .bg(rgb(theme_surface()))
        .border_1()
        .border_color(rgb(theme_line()))
        .shadow_lg()
}

fn modal_actions(
    cx: &mut Context<NmclApp>,
    cancel_id: &'static str,
    _cancel_hook: impl Fn(&mut Window) + 'static,
    cancel: impl Fn(&mut NmclApp, &mut Window, &mut Context<NmclApp>) + 'static,
    confirm_label: &'static str,
    confirm: impl Fn(&mut NmclApp, &mut Window, &mut Context<NmclApp>) + 'static,
) -> Div {
    div()
        .flex()
        .justify_end()
        .gap(px(8.))
        .child(
            div()
                .id(cancel_id)
                .h(px(32.))
                .px(px(14.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .bg(rgb(theme_control()))
                .border_1()
                .border_color(rgb(theme_line()))
                .text_sm()
                .cursor_pointer()
                .child("取消")
                .on_click(cx.listener(move |this, _, window, cx| {
                    cancel(this, window, cx);
                    cx.notify();
                })),
        )
        .child(
            div()
                .id(SharedString::from(format!("confirm-{cancel_id}")))
                .h(px(32.))
                .px(px(14.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .bg(rgb(theme_accent()))
                .text_color(rgb(theme_on_accent()))
                .text_sm()
                .cursor_pointer()
                .child(confirm_label.to_string())
                .on_click(cx.listener(move |this, _, window, cx| {
                    confirm(this, window, cx);
                    cx.notify();
                })),
        )
}

fn icon_color(tone: ButtonTone) -> u32 {
    match tone {
        ButtonTone::Primary | ButtonTone::Danger => theme_on_accent(),
        ButtonTone::Secondary => theme_ink(),
    }
}

fn label_icon(label: &str) -> Option<Icon> {
    match label {
        "启动" => Some(Icon::Play),
        "终止" | "启用" | "禁用" => Some(Icon::Power),
        "编辑" | "保存实例设置" => Some(Icon::Pencil),
        "删除" => Some(Icon::Trash),
        "打开" | "打开目录" | "文件夹" => Some(Icon::Folder),
        "整合包" => Some(Icon::Package),
        "新建实例" => Some(Icon::Plus),
        "更新" | "安装" | "导出" => Some(Icon::Download),
        "复制" => Some(Icon::Copy),
        "检查更新" | "刷新" => Some(Icon::Refresh),
        "保存" => Some(Icon::Check),
        "关闭" | "取消" => Some(Icon::X),
        _ => None,
    }
}

fn card_button(
    label: &'static str,
    tone: ButtonTone,
    id: SharedString,
    cx: &mut Context<NmclApp>,
    handler: impl Fn(&mut NmclApp, &mut Window, &mut Context<NmclApp>) + 'static,
) -> impl IntoElement {
    let base = div()
        .id(id)
        .h(px(26.))
        .px(px(10.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .text_xs()
        .cursor_pointer()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .children(label_icon(label).map(|icon| icon.render(13., icon_color(tone))))
                .child(label.to_string()),
        );
    let styled = match tone {
        ButtonTone::Primary => base
            .bg(rgb(theme_accent()))
            .text_color(rgb(theme_on_accent())),
        ButtonTone::Danger => base
            .bg(rgb(theme_danger()))
            .text_color(rgb(theme_on_accent())),
        ButtonTone::Secondary => base
            .bg(rgb(theme_control()))
            .border_1()
            .border_color(rgb(theme_line()))
            .text_color(rgb(theme_ink())),
    };
    styled.on_click(cx.listener(move |this, _, window, cx| {
        handler(this, window, cx);
        cx.notify();
    }))
}

fn java_row(
    label: &str,
    selected: bool,
    cx: &mut Context<NmclApp>,
    handler: impl Fn(&mut NmclApp, &mut Window, &mut Context<NmclApp>) + 'static,
) -> impl IntoElement {
    div()
        .id(SharedString::from(format!("java-{label}")))
        .px(px(8.))
        .py(px(4.))
        .rounded_md()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .text_xs()
        .cursor_pointer()
        .when(selected, |row| {
            row.bg(rgb(theme_selected()))
                .text_color(rgb(theme_accent_dark()))
        })
        .hover(|style| style.bg(rgb(theme_control_hover())))
        .child(label.to_string())
        .when(selected, |el| {
            el.child(Icon::Check.render(13., theme_accent_dark()))
        })
        .on_click(cx.listener(move |this, _, window, cx| {
            handler(this, window, cx);
            cx.notify();
        }))
}

fn open_path(path: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        std::process::Command::new("explorer")
            .arg(path)
            .spawn()
            .map(|_| ())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(path)
            .spawn()
            .map(|_| ())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map(|_| ())
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = path;
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "当前平台不支持打开文件夹",
        ))
    }
}

fn run() {
    application().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1180.), px(760.)), cx);
        let _ = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    is_movable: true,
                    titlebar: Some(TitlebarOptions {
                        title: Some(SharedString::from("nmcl — Minecraft 启动器")),
                        appears_transparent: true,
                        traffic_light_position: None,
                    }),
                    ..Default::default()
                },
                |_, cx| cx.new(NmclApp::new),
            )
            .expect("打开主窗口失败")
            .update(cx, |view, window, cx| {
                view.maybe_startup_launch(window, cx);
            });
        cx.activate(true);
    });
}

fn main() {
    run();
}

#[cfg(test)]
mod import_tests {
    use super::*;

    fn sample_root(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("nmcl-{name}-{}", std::process::id()))
    }

    #[test]
    fn imports_pack_zips_and_rejects_other_files() {
        let root = sample_root("pack-import");
        let source = root.join("source");
        let target = root.join("target");
        std::fs::create_dir_all(&source).unwrap();
        let zip = source.join("demo.zip");
        let text = source.join("readme.txt");
        std::fs::write(&zip, b"zip").unwrap();
        std::fs::write(&text, b"text").unwrap();
        let (ok, failed) = copy_content_files(&[zip, text], &target);
        assert_eq!((ok, failed), (1, 1));
        assert!(target.join("demo.zip").is_file());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn imports_mod_jars_and_skips_duplicates() {
        let root = sample_root("mod-import");
        let source = root.join("source");
        let target = root.join("target");
        std::fs::create_dir_all(&source).unwrap();
        let jar = source.join("demo.jar");
        std::fs::write(&jar, b"jar").unwrap();
        let (ok, failed) = copy_mod_files(std::slice::from_ref(&jar), &target);
        assert_eq!((ok, failed), (1, 0));
        let (ok, failed) = copy_mod_files(std::slice::from_ref(&jar), &target);
        assert_eq!((ok, failed), (0, 1));
        std::fs::remove_dir_all(root).ok();
    }
}
