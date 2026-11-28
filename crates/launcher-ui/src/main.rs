#![allow(unused_crate_dependencies)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    div, px, rgb, rgba, size, uniform_list, App, Bounds, Context, Div, FocusHandle, IntoElement,
    KeyDownEvent, Render, SharedString, TitlebarOptions, UniformListScrollHandle, Window,
    WindowBounds, WindowOptions,
};
use gpui_platform::application;
use launcher_app::{
    instance_key, AppEvent, AppService, InstanceState, JavaOption, LogLevel, VersionOption,
};
use launcher_auth::{offline_uuid, Account};
use launcher_core::instance::split_shell_like;
use launcher_core::{CorePaths, Instance, InstanceStore};
use launcher_net::Mirror;
use tokio::sync::broadcast;

const BG: u32 = 0xf4f6fb;
const SURFACE: u32 = 0xffffff;
const INK: u32 = 0x1f2937;
const MUTED: u32 = 0x64748b;
const LINE: u32 = 0xdde4f0;
const ACCENT: u32 = 0x0f9d8f;
const ACCENT_DARK: u32 = 0x0b7c72;
const DANGER: u32 = 0xdc2626;
const DANGER_DARK: u32 = 0xb91c1c;
const SIDEBAR: u32 = 0xeef3fb;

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

    show_logs: bool,
    auto_scroll: bool,
    logs: Rc<RefCell<Vec<LogLine>>>,
    log_scroll: UniformListScrollHandle,
    log_info: usize,
    log_warn: usize,
    log_error: usize,

    active_field: Option<TextField>,
    text_focus: FocusHandle,
}

impl NmclApp {
    fn new(cx: &mut Context<Self>) -> Self {
        let paths = CorePaths::portable().unwrap_or_else(|_| CorePaths::new("data"));
        let mirror = Mirror::from_env();
        let service = AppService::new(paths, mirror).expect("初始化应用服务失败");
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
            show_logs: false,
            auto_scroll: true,
            logs: Rc::new(RefCell::new(Vec::new())),
            log_scroll: UniformListScrollHandle::default(),
            log_info: 0,
            log_warn: 0,
            log_error: 0,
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
            AppEvent::Log { level, line, .. } => {
                {
                    let mut logs = self.logs.borrow_mut();
                    logs.push(LogLine { level, text: line });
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
            AppEvent::InstancesChanged => self.reload_instances(),
            AppEvent::Status(message) => self.status = message,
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

    fn active_name(&self) -> String {
        self.active_id
            .as_deref()
            .and_then(|id| self.accounts.iter().find(|account| account.id == id))
            .map(|account| account.username.clone())
            .unwrap_or_else(|| "未选择账号".to_string())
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
                self.show_logs = true;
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
        let group = self.add_group.trim();
        match self.service.create_instance(
            &name,
            &version,
            if group.is_empty() { None } else { Some(group) },
        ) {
            Ok(instance) => {
                self.reload_instances();
                self.selected_id = Some(instance_key(&instance));
                self.status = format!("已创建实例「{name}」（{version}）");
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
        self.show_edit = true;
        self.show_accounts = false;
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
        let group = self.edit_group.trim().to_string();
        let java_path = self.edit_java_path.clone();
        {
            let config = instance.config_mut();
            config.name = name.clone();
            config.group = if group.is_empty() { None } else { Some(group) };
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
                self.show_add_account = false;
                self.show_add_instance = false;
                self.show_edit = false;
                self.active_field = None;
                cx.notify();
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
                    self.save_edit(cx);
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
                    .text_color(rgb(MUTED))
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
                    .bg(rgb(0xf7f9fd))
                    .border_1()
                    .border_color(if active { rgb(ACCENT) } else { rgb(0xc9d5e8) })
                    .text_sm()
                    .text_color(if muted { rgb(MUTED) } else { rgb(INK) })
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
                .bg(rgb(ACCENT))
                .text_color(rgb(0xffffff))
                .hover(|style| style.bg(rgb(ACCENT_DARK))),
            ButtonTone::Danger => base
                .bg(rgb(DANGER))
                .text_color(rgb(0xffffff))
                .hover(|style| style.bg(rgb(DANGER_DARK))),
            ButtonTone::Secondary => base
                .bg(rgb(SURFACE))
                .text_color(rgb(INK))
                .border_1()
                .border_color(rgb(LINE))
                .hover(|style| style.bg(rgb(0xf2f6fc))),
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
            .bg(rgb(SURFACE))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .size(px(30.))
                            .rounded_md()
                            .bg(rgb(0x123a5c))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(rgb(0xffffff))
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
                                    .text_color(rgb(MUTED))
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
                        |this, _, cx| {
                            this.status = "设置面板将在后续阶段提供".to_string();
                            cx.notify();
                        },
                    )),
            )
    }

    fn sidebar(&mut self, cx: &mut Context<Self>) -> Div {
        let item = |label: &str, selected: bool| {
            let base = div()
                .id(SharedString::from(format!("side-{label}")))
                .h(px(32.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded_md()
                .text_sm()
                .cursor_pointer()
                .child(label.to_string());
            if selected {
                base.bg(rgb(0xdbe9ff)).text_color(rgb(0x1d4ed8))
            } else {
                base.text_color(rgb(0x3f4a5f))
                    .hover(|style| style.bg(rgb(0xe3ebf7)))
            }
        };

        div()
            .w(px(196.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .p(px(12.))
            .bg(rgb(SIDEBAR))
            .border_r_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .px(px(10.))
                    .pt(px(6.))
                    .child("实例"),
            )
            .child(
                item("全部实例", true).on_click(cx.listener(|this, _, _, cx| {
                    this.status = format!("共 {} 个实例", this.instances.len());
                    cx.notify();
                })),
            )
            .child(
                item("最近游玩", false).on_click(cx.listener(|this, _, _, cx| {
                    this.status = "最近游玩排序将在后续阶段接入".to_string();
                    cx.notify();
                })),
            )
            .child(
                item("收藏夹", false).on_click(cx.listener(|this, _, _, cx| {
                    this.status = "收藏功能将在后续阶段接入".to_string();
                    cx.notify();
                })),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .px(px(10.))
                    .pt(px(14.))
                    .child("分组"),
            )
            .child(
                item("Vanilla", false).on_click(cx.listener(|this, _, _, cx| {
                    this.status = "分组筛选将在后续阶段接入".to_string();
                    cx.notify();
                })),
            )
            .child(
                item("Modpacks", false).on_click(cx.listener(|this, _, _, cx| {
                    this.status = "分组筛选将在后续阶段接入".to_string();
                    cx.notify();
                })),
            )
            .child(div().flex_1())
            .child(
                div()
                    .px(px(10.))
                    .py(px(8.))
                    .rounded_md()
                    .bg(rgb(SURFACE))
                    .border_1()
                    .border_color(rgb(LINE))
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .child(format!("离线模式 · {}", self.service.mirror().label())),
            )
    }

    fn instance_grid(&mut self, cx: &mut Context<Self>) -> Div {
        if self.instances.is_empty() {
            return div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .text_color(rgb(MUTED))
                .child(div().text_xl().text_color(rgb(INK)).child("还没有实例"))
                .child(
                    div()
                        .text_sm()
                        .child("点击顶部「添加实例」从官方版本清单创建一个"),
                );
        }

        let mut grid = div().flex().flex_wrap().gap(px(12.));
        let instances = self.instances.clone();
        for (index, instance) in instances.iter().enumerate() {
            let key = instance_key(instance);
            let selected = self.selected_id.as_deref() == Some(key.as_str());
            let state = self.state_of(instance);
            let name = instance.name().to_string();
            let version = instance
                .minecraft_version()
                .unwrap_or("未知版本")
                .to_string();
            let loader = instance.loader().display_name().to_string();
            let group = instance.config().group.clone().unwrap_or_default();
            let busy = state.is_busy();

            let launch_label = if busy { "终止" } else { "启动" };
            let launch_style = if busy {
                ButtonTone::Danger
            } else {
                ButtonTone::Primary
            };

            let card = div()
                .id(SharedString::from(format!("instance-{index}")))
                .w(px(262.))
                .p(px(14.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .rounded(px(10.))
                .bg(rgb(SURFACE))
                .border_1()
                .border_color(if selected { rgb(ACCENT) } else { rgb(LINE) })
                .shadow_sm()
                .cursor_pointer()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_base()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(name.clone()),
                        )
                        .child(
                            div()
                                .px(px(6.))
                                .py(px(2.))
                                .rounded_sm()
                                .bg(if selected {
                                    rgb(0xd8f5ef)
                                } else {
                                    rgb(0xf0f4fa)
                                })
                                .text_xs()
                                .text_color(if selected {
                                    rgb(ACCENT_DARK)
                                } else {
                                    rgb(MUTED)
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
                        .text_color(rgb(MUTED))
                        .child(loader.clone())
                        .child("·")
                        .child(if group.is_empty() {
                            "未分组".to_string()
                        } else {
                            group.clone()
                        })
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

            grid = grid.child(card.on_click(cx.listener({
                let instance = instance.clone();
                move |this, _, _, cx| {
                    this.selected_id = Some(instance_key(&instance));
                    cx.notify();
                }
            })));
        }
        grid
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
                            .child(div().text_sm().text_color(rgb(MUTED)).child(format!(
                                "共 {} 个实例 · 离线账号模式",
                                self.instances.len()
                            ))),
                    )
                    .child(div().text_xs().text_color(rgb(MUTED)).child(format!(
                        "数据目录：{}",
                        self.service.paths().root().display()
                    ))),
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
            .bg(rgb(SURFACE))
            .border_t_1()
            .border_color(rgb(LINE))
            .text_xs()
            .text_color(rgb(MUTED))
            .child(div().flex_1().child(self.status.clone()))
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
                                    .bg(rgb(0xe6ecf6))
                                    .child(
                                        div()
                                            .h(px(6.))
                                            .w(px(150. * ratio))
                                            .rounded_full()
                                            .bg(rgb(ACCENT)),
                                    ),
                            )
                            .child(format!("{completed}/{total}"))
                    })),
            )
            .child(format!("Phase 3B · {}", self.service.mirror().label()))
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
                    .when(is_active, |row| row.bg(rgb(0xe8f7f3)))
                    .hover(|style| style.bg(rgb(0xf2f6fc)))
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
                            .child(div().text_xs().text_color(rgb(MUTED)).child(uuid)),
                    )
                    .child(if is_active {
                        div().text_sm().text_color(rgb(ACCENT_DARK)).child("✓")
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
            .bg(rgb(SURFACE))
            .border_1()
            .border_color(rgb(LINE))
            .shadow_lg()
            .child(
                div()
                    .px(px(10.))
                    .py(px(4.))
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .child("离线账号"),
            )
            .child(rows)
            .child(div().h(px(1.)).bg(rgb(LINE)).my(px(2.)))
            .child(
                div()
                    .id("account-popup-add")
                    .px(px(10.))
                    .py(px(8.))
                    .rounded_md()
                    .text_sm()
                    .text_color(rgb(ACCENT_DARK))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(0xf2f6fc)))
                    .child("＋ 添加离线角色")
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
                                .text_color(rgb(MUTED))
                                .child("离线模式：UUID 由 OfflinePlayer:<name> 的 MD5 确定性生成，局域网与白名单保持一致。"),
                        )
                        .child(field)
                        .child(
                            div()
                                .px(px(10.))
                                .py(px(8.))
                                .rounded_md()
                                .bg(rgb(0xf3f6fb))
                                .text_xs()
                                .text_color(rgb(MUTED))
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

    fn add_instance_modal(&mut self, cx: &mut Context<Self>) -> Div {
        let name = self.add_name.clone();
        let group = self.add_group.clone();
        let search = self.add_search.clone();
        let name_field = self.text_field(
            "实例名称",
            TextField::AddName,
            "例如 1.21.4 生存",
            &name,
            cx,
        );
        let group_field = self.text_field(
            "分组（可选）",
            TextField::AddGroup,
            "例如 Vanilla / Modpacks",
            &group,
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
                .h(px(220.))
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(rgb(MUTED))
                .child(match &versions_state {
                    VersionsState::Loading => "正在获取版本清单…".to_string(),
                    VersionsState::Failed(message) => format!("加载失败：{message}"),
                    _ => "没有匹配的版本".to_string(),
                })
        } else {
            let versions_for_rows = filtered.clone();
            let entity_for_rows = entity.clone();
            let selected_for_rows = selected_version.clone();
            div().h(px(220.)).child(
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
                                    row.bg(rgb(0xe8f7f3)).text_color(rgb(ACCENT_DARK))
                                })
                                .hover(|style| style.bg(rgb(0xf2f6fc)))
                                .cursor_pointer()
                                .child(id.clone())
                                .child(div().text_xs().text_color(rgb(MUTED)).child(format!(
                                                "{} · {}",
                                                option.version_type,
                                                option
                                                    .release_time
                                                    .get(..10)
                                                    .unwrap_or(option.release_time.as_str())
                                            )))
                                .on_click(move |_, _window, app| {
                                    let _ = entity.update(app, |this, cx| {
                                        this.choose_version(&id, cx);
                                    });
                                })
                        })
                        .collect::<Vec<_>>()
                })
                .h(px(220.)),
            )
        };

        let group_chip = |label: &str, cx: &mut Context<Self>| {
            div()
                .id(SharedString::from(format!("group-chip-{label}")))
                .px(px(8.))
                .py(px(3.))
                .rounded_sm()
                .bg(rgb(0xf0f4fa))
                .text_xs()
                .text_color(rgb(0x475569))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(0xe3ebf7)))
                .child(label.to_string())
                .on_click(cx.listener({
                    let label = label.to_string();
                    move |this, _, _, cx| {
                        this.add_group = label.clone();
                        this.active_field = Some(TextField::AddGroup);
                        cx.notify();
                    }
                }))
        };

        modal_overlay()
            .track_focus(&self.text_focus)
            .on_key_down(cx.listener(|this, event, window, cx| this.modal_key(event, window, cx)))
            .child(
                modal_card(760.).child(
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
                                        .text_lg()
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .child("新建实例"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(MUTED))
                                        .child("目录与 mmc-pack 将自动生成"),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_end()
                                .gap(px(10.))
                                .child(div().flex_1().child(name_field))
                                .child(div().w(px(260.)).child(group_field)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(div().text_xs().text_color(rgb(MUTED)).child("常用分组："))
                                .child(group_chip("Vanilla", cx))
                                .child(group_chip("Modpacks", cx))
                                .child(group_chip("生存", cx)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(10.))
                                .child(div().flex_1().child(search_field))
                                .child(
                                    div()
                                        .id("release-only")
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
                                                    rgb(ACCENT)
                                                } else {
                                                    rgb(0xc9d5e8)
                                                })
                                                .bg(if release_only {
                                                    rgb(ACCENT)
                                                } else {
                                                    rgb(SURFACE)
                                                })
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_color(rgb(0xffffff))
                                                .text_xs()
                                                .child(if release_only { "✓" } else { "" }),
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
                                        .h(px(30.))
                                        .flex()
                                        .items_center()
                                        .rounded_md()
                                        .bg(rgb(0xf1f4fa))
                                        .border_1()
                                        .border_color(rgb(LINE))
                                        .text_sm()
                                        .cursor_pointer()
                                        .child("刷新")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.reload_versions(cx);
                                        })),
                                ),
                        )
                        .child(version_list)
                        .child(modal_actions(
                            cx,
                            "cancel-add-instance",
                            |_window| {},
                            |this, _, cx| {
                                this.show_add_instance = false;
                                this.active_field = None;
                                cx.notify();
                            },
                            "创建实例",
                            |this, _, cx| this.create_instance(cx),
                        )),
                ),
            )
    }

    fn edit_modal(&mut self, cx: &mut Context<Self>) -> Div {
        let name = self.edit_name.clone();
        let group = self.edit_group.clone();
        let min = self.edit_min.clone();
        let max = self.edit_max.clone();
        let jvm = self.edit_jvm.clone();
        let name_field = self.text_field("实例名称", TextField::EditName, "实例名称", &name, cx);
        let group_field = self.text_field("分组", TextField::EditGroup, "未分组", &group, cx);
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
                                .gap(px(10.))
                                .child(div().flex_1().child(name_field))
                                .child(div().w(px(200.)).child(group_field)),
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
                                                .text_color(rgb(MUTED))
                                                .child("Java 路径"),
                                        )
                                        .child(
                                            div()
                                                .id("rescan-java")
                                                .text_xs()
                                                .text_color(rgb(ACCENT_DARK))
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
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .id("open-game-folder")
                                        .text_xs()
                                        .text_color(rgb(ACCENT_DARK))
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

    fn logs_panel(&mut self, cx: &mut Context<Self>) -> Div {
        let logs = self.logs.clone();
        let count = logs.borrow().len();
        let auto_scroll = self.auto_scroll;
        let list = div().h(px(220.)).child(
            uniform_list("game-log-list", count, move |range, _window, _app| {
                let logs = logs.clone();
                let logs = logs.borrow();
                range
                    .map(|index| {
                        let line = &logs[index];
                        let color = match line.level {
                            LogLevel::Info => rgb(0x475569),
                            LogLevel::Warn => rgb(0xb45309),
                            LogLevel::Error => rgb(0xdc2626),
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

        div()
            .h(px(246.))
            .flex()
            .flex_col()
            .bg(rgb(0xfbfcfe))
            .border_t_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .h(px(26.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .text_xs()
                    .text_color(rgb(MUTED))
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
                            .child(format!("INFO {}", self.log_info))
                            .child(format!("WARN {}", self.log_warn))
                            .child(format!("ERROR {}", self.log_error)),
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
                    .text_color(rgb(MUTED))
                    .child("启动游戏后，stdout / stderr 会实时显示在这里")
                    .into_any_element()
            } else {
                list.into_any_element()
            })
            .child(div().h(px(2.)))
    }
}

impl Render for NmclApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(BG))
            .text_color(rgb(INK))
            .font_family(SharedString::from("Microsoft YaHei UI"))
            .child(self.toolbar(cx))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .child(self.sidebar(cx))
                    .child(self.content(cx)),
            );

        if self.show_logs {
            root = root.child(self.logs_panel(cx));
        }
        root = root.child(self.status_bar());

        if self.show_accounts {
            root = root.child(self.accounts_popup(cx));
        }
        if self.show_add_account {
            root = root.child(self.add_account_modal(cx));
        }
        if self.show_add_instance {
            root = root.child(self.add_instance_modal(cx));
        }
        if self.show_edit {
            root = root.child(self.edit_modal(cx));
        }
        root
    }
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
        .bg(rgba(0x0f172a80))
}

fn modal_card(width: f32) -> Div {
    div()
        .w(px(width))
        .p(px(22.))
        .flex()
        .flex_col()
        .gap(px(14.))
        .rounded(px(12.))
        .bg(rgb(SURFACE))
        .border_1()
        .border_color(rgb(LINE))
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
                .bg(rgb(0xf1f4fa))
                .border_1()
                .border_color(rgb(LINE))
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
                .bg(rgb(ACCENT))
                .text_color(rgb(0xffffff))
                .text_sm()
                .cursor_pointer()
                .child(confirm_label.to_string())
                .on_click(cx.listener(move |this, _, window, cx| {
                    confirm(this, window, cx);
                    cx.notify();
                })),
        )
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
        .child(label.to_string());
    let styled = match tone {
        ButtonTone::Primary => base.bg(rgb(ACCENT)).text_color(rgb(0xffffff)),
        ButtonTone::Danger => base.bg(rgb(DANGER)).text_color(rgb(0xffffff)),
        ButtonTone::Secondary => base
            .bg(rgb(0xf1f4fa))
            .border_1()
            .border_color(rgb(LINE))
            .text_color(rgb(INK)),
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
            row.bg(rgb(0xe8f7f3)).text_color(rgb(ACCENT_DARK))
        })
        .hover(|style| style.bg(rgb(0xf2f6fc)))
        .child(label.to_string())
        .child(if selected { "✓" } else { "" })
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
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(SharedString::from("nmcl — Minecraft 启动器")),
                    appears_transparent: false,
                    traffic_light_position: None,
                }),
                ..Default::default()
            },
            |_, cx| cx.new(NmclApp::new),
        )
        .expect("打开主窗口失败");
        cx.activate(true);
    });
}

fn main() {
    run();
}
