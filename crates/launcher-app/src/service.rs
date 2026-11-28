//! 账号服务、实例创建与启动编排。

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use launcher_auth::{Account, AccountStore};
use launcher_core::assets::AssetIndexFile;
use launcher_core::installer::loader_profile_id;
use launcher_core::launch::{
    asset_object_downloads, AuthInfo, LaunchOptions, LaunchPlan, MemorySettings, RemoteFile,
    DEFAULT_ASSET_BASE_URL,
};
use launcher_core::mrpack::{dependencies_for, extract_overrides, read_index, verify_file_hashes};
use launcher_core::{
    remove_mod, scan_local_mods, set_mod_enabled, CorePaths, GlobalSettings, Instance,
    InstanceStore, LocalMod, ModLoaderKind, PackKind, VersionInfo, VersionManifestV2,
    VersionResolver,
};
use launcher_java::{find_for, java_executable_for_home, probe, JavaInstallation};
use launcher_net::{
    should_replace, DownloadOptions, DownloadTask, Downloader, HttpTransport, LoaderFlavor,
    LoaderMetaClient, LoaderProfile, MetadataClient, Mirror, ModrinthClient, ModrinthVersion,
    ProgressEvent, ProgressState, ReqwestTransport, VersionPriority,
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{broadcast, mpsc};

use crate::error::{AppError, Result};
use crate::events::{AppEvent, EventBus};
use crate::launch::{
    instance_key, terminate_process, InstanceState, JavaOption, LaunchRegistry, LaunchStage,
    LogEntry, LogLevel, LogParser, VersionOption,
};

/// UI 与后台任务之间的服务门面；可克隆后移入 tokio 任务。
#[derive(Clone)]
pub struct AppService {
    paths: CorePaths,
    accounts: Arc<Mutex<AccountStore>>,
    mirror: Arc<Mutex<Mirror>>,
    events: EventBus,
    transport: Arc<dyn HttpTransport>,
    download_options: Arc<Mutex<DownloadOptions>>,
    registry: Arc<LaunchRegistry>,
    request_counter: Arc<AtomicU64>,
    settings: Arc<Mutex<GlobalSettings>>,
}

impl AppService {
    /// 在数据根目录下加载账号仓库并准备网络层与 tokio 运行时。
    pub fn new(paths: CorePaths, mirror: Mirror) -> Result<Self> {
        paths.ensure()?;
        let accounts = AccountStore::load(paths.root().join("accounts.json"))?;
        let settings = GlobalSettings::load(paths.root()).unwrap_or_default();
        let mirror = if std::env::var_os("NMCL_MIRROR").is_some() {
            mirror
        } else {
            match settings.download_source {
                launcher_core::DownloadSource::Bmclapi => Mirror::Bmclapi,
                launcher_core::DownloadSource::Official => Mirror::Official,
            }
        };
        let download_options = download_options_for(&settings);
        runtime()?;

        Ok(Self {
            paths,
            accounts: Arc::new(Mutex::new(accounts)),
            mirror: Arc::new(Mutex::new(mirror)),
            events: EventBus::default(),
            transport: Arc::new(ReqwestTransport::new()),
            download_options: Arc::new(Mutex::new(download_options)),
            registry: Arc::new(LaunchRegistry::default()),
            request_counter: Arc::new(AtomicU64::new(0)),
            settings: Arc::new(Mutex::new(settings)),
        })
    }

    pub fn download_options(&self) -> DownloadOptions {
        self.download_options
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn settings(&self) -> GlobalSettings {
        self.settings
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn save_settings(&self, settings: GlobalSettings) -> Result<()> {
        let mut settings = settings;
        settings.normalize();
        settings.save(self.paths.root())?;
        {
            let mut current = self
                .settings
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *current = settings.clone();
        }
        if std::env::var_os("NMCL_MIRROR").is_none() {
            let mirror = match settings.download_source {
                launcher_core::DownloadSource::Bmclapi => Mirror::Bmclapi,
                launcher_core::DownloadSource::Official => Mirror::Official,
            };
            *self
                .mirror
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = mirror;
        }
        *self
            .download_options
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = download_options_for(&settings);
        self.events.emit(AppEvent::SettingsChanged { settings });
        Ok(())
    }

    fn apply_instance_defaults(&self, instance: &mut Instance) {
        let settings = self.settings();
        let config = instance.config_mut();
        config.min_mem_alloc_mb = settings.min_mem_mb;
        config.max_mem_alloc_mb = settings.max_mem_mb;
        config.jvm_args = settings.jvm_args.clone();
        config.java_path = settings.java_path.clone();
        config.override_memory = true;
    }

    pub fn paths(&self) -> &CorePaths {
        &self.paths
    }

    pub fn mirror(&self) -> Mirror {
        self.mirror
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<AppEvent> {
        self.events.subscribe()
    }

    pub fn accounts(&self) -> Vec<Account> {
        self.store().accounts().to_vec()
    }

    pub fn active_account(&self) -> Option<Account> {
        self.store().active().cloned()
    }

    pub fn status(&self, message: impl Into<String>) {
        self.events.emit(AppEvent::Status(message.into()));
    }

    /// 新建离线账号并广播账号变化。
    pub fn create_offline_account(&self, username: &str) -> Result<Account> {
        let account = {
            let mut store = self.store();
            store.create_offline(username)?
        };
        self.broadcast_accounts();
        Ok(account)
    }

    /// 切换当前角色。
    pub fn set_active_account(&self, id: &str) -> Result<()> {
        {
            let mut store = self.store();
            store.set_active(id)?;
        }
        self.broadcast_accounts();
        Ok(())
    }

    /// 改名（会重算离线 UUID）。
    pub fn rename_account(&self, id: &str, username: &str) -> Result<Account> {
        let account = {
            let mut store = self.store();
            store.rename(id, username)?
        };
        self.broadcast_accounts();
        Ok(account)
    }

    /// 删除角色。
    pub fn remove_account(&self, id: &str) -> Result<()> {
        {
            let mut store = self.store();
            store.remove(id)?;
        }
        self.broadcast_accounts();
        Ok(())
    }

    pub fn set_skin(&self, id: &str, skin: Option<PathBuf>) -> Result<()> {
        {
            let mut store = self.store();
            store.set_skin(id, skin)?;
        }
        self.events.emit(AppEvent::AccountsChanged);
        Ok(())
    }

    /// 在 instances/ 下创建标准实例，可选写入分组。
    pub fn create_instance(
        &self,
        name: &str,
        minecraft_version: &str,
        group: Option<&str>,
    ) -> Result<Instance> {
        let mut instance =
            InstanceStore::new(self.paths.instances_dir()).create(name, minecraft_version)?;
        if let Some(group) = group.map(str::trim).filter(|group| !group.is_empty()) {
            instance.config_mut().group = Some(group.to_string());
        }
        self.apply_instance_defaults(&mut instance);
        instance.save()?;
        self.events.emit(AppEvent::InstancesChanged);
        Ok(instance)
    }

    /// 创建带 Fabric/Quilt 加载器的实例，加载器组件写入 mmc-pack.json。
    pub fn create_modded_instance(
        &self,
        name: &str,
        minecraft_version: &str,
        group: Option<&str>,
        loader: ModLoaderKind,
        loader_version: &str,
    ) -> Result<Instance> {
        let mut instance = Instance::create_with_loader(
            &self.paths.instances_dir(),
            name,
            minecraft_version,
            loader,
            loader_version,
        )?;
        if let Some(group) = group.map(str::trim).filter(|group| !group.is_empty()) {
            instance.config_mut().group = Some(group.to_string());
        }
        self.apply_instance_defaults(&mut instance);
        instance.save()?;
        self.events.emit(AppEvent::InstancesChanged);
        Ok(instance)
    }

    /// 异步查询某一加载器在当前 MC 版本下的可用版本。
    pub fn load_loader_versions(&self, loader: ModLoaderKind, game_version: &str) {
        let Some(flavor) = loader_flavor(loader) else {
            self.events.emit(AppEvent::LoaderVersionsFailed {
                loader: loader.display_name().to_string(),
                game_version: game_version.to_string(),
                message: "该加载器暂未接入".to_string(),
            });
            return;
        };
        let Ok(runtime) = runtime() else {
            return;
        };
        let service = self.clone();
        let game = game_version.to_string();
        let loader_name = flavor.as_str().to_string();
        runtime.spawn(async move {
            let client = LoaderMetaClient::new(service.transport.as_ref(), service.mirror());
            match client.versions(flavor, &game).await {
                Ok(versions) => service.events.emit(AppEvent::LoaderVersionsLoaded {
                    loader: loader_name,
                    game_version: game,
                    versions,
                }),
                Err(error) => service.events.emit(AppEvent::LoaderVersionsFailed {
                    loader: loader_name,
                    game_version: game,
                    message: error.to_string(),
                }),
            }
        });
    }

    /// 扫描实例本地模组。
    pub fn local_mods(&self, instance: &Instance) -> Result<Vec<LocalMod>> {
        Ok(scan_local_mods(&instance.mods_dir())?)
    }

    /// 启用/禁用本地模组并广播刷新。
    pub fn set_local_mod_enabled(
        &self,
        instance: &Instance,
        path: &Path,
        enabled: bool,
    ) -> Result<PathBuf> {
        let mods_dir = instance.mods_dir();
        if !path.starts_with(&mods_dir) {
            return Err(AppError::Mods("模组路径不在实例 mods 目录内".to_string()));
        }
        let new_path = set_mod_enabled(path, enabled)?;
        self.events.emit(AppEvent::ModsChanged {
            instance_id: instance_key(instance),
        });
        Ok(new_path)
    }

    /// 删除本地模组并广播刷新。
    pub fn delete_local_mod(&self, instance: &Instance, path: &Path) -> Result<()> {
        let mods_dir = instance.mods_dir();
        if !path.starts_with(&mods_dir) {
            return Err(AppError::Mods("模组路径不在实例 mods 目录内".to_string()));
        }
        remove_mod(path)?;
        self.events.emit(AppEvent::ModsChanged {
            instance_id: instance_key(instance),
        });
        Ok(())
    }

    /// 异步搜索 Modrinth，并按当前实例的 MC 版本与加载器过滤。
    pub fn search_mods(&self, instance: Instance, query: String) {
        let request_id = self.request_counter.fetch_add(1, Ordering::SeqCst) + 1;
        let Some(flavor) = loader_flavor(instance.loader()) else {
            self.events.emit(AppEvent::ModSearchFailed {
                request_id,
                query,
                message: "原版实例不支持 Modrinth 模组".to_string(),
            });
            return;
        };
        let Some(game) = instance.minecraft_version().map(str::to_string) else {
            self.events.emit(AppEvent::ModSearchFailed {
                request_id,
                query,
                message: "实例缺少 Minecraft 版本".to_string(),
            });
            return;
        };
        let Ok(runtime) = runtime() else {
            return;
        };
        let service = self.clone();
        let query_for_task = query.clone();
        runtime.spawn(async move {
            let client = ModrinthClient::new(service.transport.as_ref(), game, Some(flavor));
            match client.search(&query_for_task, 20).await {
                Ok(hits) => service.events.emit(AppEvent::ModSearchLoaded {
                    request_id,
                    query: query_for_task,
                    hits,
                }),
                Err(error) => service.events.emit(AppEvent::ModSearchFailed {
                    request_id,
                    query: query_for_task,
                    message: error.to_string(),
                }),
            }
        });
    }

    /// 异步安装 Modrinth 项目及其 required 依赖。
    pub fn install_mod(&self, instance: Instance, project_id: String) {
        let key = instance_key(&instance);
        let Ok(runtime) = runtime() else {
            return;
        };
        let service = self.clone();
        runtime.spawn(async move {
            service.events.emit(AppEvent::ModInstallStatus {
                instance_id: key.clone(),
                message: "正在解析 Modrinth 依赖…".to_string(),
            });
            if let Err(error) = service.install_mod_flow(&instance, &project_id, &key).await {
                service.events.emit(AppEvent::ModInstallFinished {
                    instance_id: key.clone(),
                    installed: 0,
                    skipped: 0,
                    failed: 1,
                    message: format!("安装失败：{error}"),
                });
                service
                    .events
                    .emit(AppEvent::Status(format!("Modrinth 安装失败：{error}")));
            }
        });
    }

    /// 保存编辑后的实例并广播刷新。
    pub fn save_instance(&self, instance: &Instance) -> Result<()> {
        instance.save()?;
        self.events.emit(AppEvent::InstancesChanged);
        Ok(())
    }

    /// 异步拉取远端版本清单并广播结果。
    pub fn load_versions(&self) {
        let service = self.clone();
        let Ok(runtime) = runtime() else {
            return;
        };
        runtime.spawn(async move {
            match service.fetch_manifest().await {
                Ok(manifest) => {
                    let versions = manifest
                        .versions
                        .iter()
                        .map(VersionOption::from_summary)
                        .collect();
                    service.events.emit(AppEvent::VersionsLoaded(versions));
                }
                Err(error) => {
                    service
                        .events
                        .emit(AppEvent::VersionsFailed(error.to_string()));
                }
            }
        });
    }

    /// 异步探测 Java 安装并广播结果。
    pub fn detect_java(&self) {
        let service = self.clone();
        let Ok(runtime) = runtime() else {
            return;
        };
        runtime.spawn_blocking(move || {
            let installations = launcher_java::detect_all();
            let options = installations
                .iter()
                .map(JavaOption::from_installation)
                .collect();
            service.events.emit(AppEvent::JavaDetected(options));
        });
    }

    pub fn instance_state(&self, instance_id: &str) -> InstanceState {
        self.registry.state(instance_id)
    }

    /// 启动实例；立即返回，后续进度与日志通过事件总线推送。
    pub fn start_launch(&self, instance: Instance, account: Account) -> Result<()> {
        let key = instance_key(&instance);
        if !self.registry.try_begin(&key) {
            return Err(AppError::Busy);
        }

        self.emit_state(&key, InstanceState::Preparing);
        self.events.emit(AppEvent::Status(format!(
            "正在准备启动「{}」（账号：{}）",
            instance.name(),
            account.username
        )));

        let cancel = Arc::new(AtomicBool::new(false));
        let service = self.clone();
        let task_key = key.clone();
        let task_cancel = cancel.clone();
        let task = runtime()?.spawn(async move {
            service
                .run_launch(instance, account, task_key, task_cancel)
                .await;
        });

        // 极短的启动失败可能已经回到 Idle，此时不必再登记任务。
        if self.registry.state(&key).is_busy() {
            self.registry.install(&key, task.abort_handle(), cancel);
        }
        Ok(())
    }

    /// 终止运行中的进程，或取消准备/下载阶段的启动流程。
    pub fn stop_instance(&self, instance_id: &str) -> Result<()> {
        match self.registry.state(instance_id) {
            InstanceState::Idle => Err(AppError::NotRunning),
            InstanceState::Running { pid } => {
                terminate_process(pid).map_err(AppError::Terminate)?;
                self.events
                    .emit(AppEvent::Status(format!("正在终止游戏进程（PID {pid}）…")));
                Ok(())
            }
            InstanceState::Preparing | InstanceState::Downloading => {
                if let Some(flag) = self.registry.cancel_flag(instance_id) {
                    flag.store(true, Ordering::SeqCst);
                }
                if let Some(task) = self.registry.task(instance_id) {
                    task.abort();
                }
                self.registry.finish(instance_id);
                self.emit_state(instance_id, InstanceState::Idle);
                self.events.emit(AppEvent::Status("已取消启动".to_string()));
                Ok(())
            }
        }
    }

    fn store(&self) -> std::sync::MutexGuard<'_, AccountStore> {
        self.accounts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn broadcast_accounts(&self) {
        let (id, username) = {
            let store = self.store();
            let active = store.active();
            (
                active.map(|account| account.id.clone()),
                active.map(|account| account.username.clone()),
            )
        };
        self.events.emit(AppEvent::AccountsChanged);
        self.events
            .emit(AppEvent::ActiveAccountChanged { id, username });
    }

    async fn run_launch(
        &self,
        instance: Instance,
        account: Account,
        key: String,
        cancel: Arc<AtomicBool>,
    ) {
        let result = self.launch_inner(&instance, &account, &key, &cancel).await;
        match result {
            Ok(code) => {
                let level = if code == Some(0) {
                    LogLevel::Info
                } else {
                    LogLevel::Warn
                };
                self.emit_log(
                    &key,
                    level,
                    format!(
                        "游戏进程已退出（退出码 {}）",
                        code.map_or("未知".to_string(), |code| code.to_string())
                    ),
                );
                self.events.emit(AppEvent::ProcessExited {
                    instance_id: key.clone(),
                    code,
                });
            }
            Err(error) => {
                self.emit_log(&key, LogLevel::Error, format!("启动失败：{error}"));
                self.events
                    .emit(AppEvent::Status(format!("启动失败：{error}")));
            }
        }

        self.registry.finish(&key);
        self.emit_state(&key, InstanceState::Idle);
    }

    async fn launch_inner(
        &self,
        instance: &Instance,
        account: &Account,
        key: &str,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Option<i32>> {
        self.check_cancel(cancel)?;
        self.ensure_forge_loader(instance, key).await?;
        self.check_cancel(cancel)?;
        self.emit_stage(key, LaunchStage::Resolving, "解析版本元数据");
        let version = self.resolve_for_instance(instance).await?;
        let loader = instance.loader();
        if loader.is_modded() {
            self.emit_log(
                key,
                LogLevel::Info,
                format!(
                    "加载器：{} {}",
                    loader.display_name(),
                    instance.loader_version().unwrap_or("未知")
                ),
            );
        }
        self.emit_log(
            key,
            LogLevel::Info,
            format!(
                "版本解析完成：{}（mainClass {}）",
                version.id, version.main_class
            ),
        );
        self.check_cancel(cancel)?;

        let java = self.select_java(instance, &version).await?;
        self.emit_log(
            key,
            LogLevel::Info,
            format!(
                "使用 Java {}（{}）：{}",
                java.major,
                java.source.label(),
                java.executable.display()
            ),
        );

        let auth = AuthInfo::offline(account.username.clone(), account.uuid.replace('-', ""));
        let mut options = LaunchOptions::new(auth, java.launch_executable())
            .with_java_major(java.major)
            .with_memory(MemorySettings::from_instance_config(instance.config()));
        let config = instance.config();
        if config.override_java_args || !config.jvm_args.is_empty() {
            options = options.with_jvm_args(config.jvm_args.clone());
        }

        let plan = LaunchPlan::build(instance, &self.paths, &version, &options)?;
        self.emit_log(
            key,
            LogLevel::Info,
            format!(
                "启动计划就绪：{} 个 classpath 项、{} 个待校验文件",
                plan.classpath.len(),
                plan.downloads.len()
            ),
        );

        self.emit_state(key, InstanceState::Downloading);
        let library_tasks: Vec<DownloadTask> = plan
            .downloads
            .iter()
            .enumerate()
            .map(|(index, file)| {
                DownloadTask::from_remote_file_with_mirror(
                    task_label(file, index),
                    file,
                    &self.mirror(),
                )
            })
            .collect();
        self.download_stage(key, LaunchStage::Libraries, library_tasks)
            .await?;
        self.check_cancel(cancel)?;

        self.emit_stage(key, LaunchStage::Natives, "解压 natives");
        let natives_plan = plan.clone();
        let extraction = tokio::task::spawn_blocking(move || natives_plan.extract_natives())
            .await
            .map_err(|error| AppError::Launch(format!("natives 任务失败：{error}")))??;
        self.emit_log(
            key,
            LogLevel::Info,
            format!(
                "natives 完成：新增 {} 个、复用 {}",
                extraction.extracted,
                if extraction.reused { "是" } else { "否" }
            ),
        );
        for warning in &extraction.warnings {
            self.emit_log(key, LogLevel::Warn, warning.clone());
        }
        self.check_cancel(cancel)?;

        if let Some(index) = plan.asset_index.as_ref() {
            if !index.path.is_file() {
                let file = RemoteFile {
                    url: index.url.clone(),
                    destination: index.path.clone(),
                    sha1: index.sha1.clone(),
                    size: index.size,
                };
                let task = DownloadTask::from_remote_file_with_mirror(
                    "asset-index",
                    &file,
                    &self.mirror(),
                );
                self.download_stage(key, LaunchStage::Assets, vec![task])
                    .await?;
            }
            let text = tokio::fs::read_to_string(&index.path)
                .await
                .map_err(|error| AppError::Launch(format!("读取资源索引失败：{error}")))?;
            let asset_index: AssetIndexFile = serde_json::from_str(&text)?;
            let files = asset_object_downloads(
                &asset_index,
                &self.paths.assets_dir(),
                DEFAULT_ASSET_BASE_URL,
            )?;
            let tasks: Vec<DownloadTask> = files
                .iter()
                .enumerate()
                .map(|(index, file)| {
                    DownloadTask::from_remote_file_with_mirror(
                        task_label(file, index),
                        file,
                        &self.mirror(),
                    )
                })
                .collect();
            self.emit_log(
                key,
                LogLevel::Info,
                format!("资源索引：{} 个资源对象", tasks.len()),
            );
            self.download_stage(key, LaunchStage::Assets, tasks).await?;
        }
        self.check_cancel(cancel)?;

        self.emit_stage(key, LaunchStage::Starting, "启动游戏进程");
        self.spawn_game(key, plan).await
    }

    async fn spawn_game(&self, key: &str, plan: LaunchPlan) -> Result<Option<i32>> {
        let mut command = tokio::process::Command::new(&plan.command.program);
        command
            .args(&plan.command.args)
            .current_dir(&plan.command.working_dir)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());

        let mut child = command.spawn().map_err(|error| {
            AppError::Launch(format!(
                "无法启动 Java 进程（{}）：{error}",
                plan.command.program.display()
            ))
        })?;
        let pid = child.id().unwrap_or(0);
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let (sender, mut receiver) = mpsc::channel::<String>(4096);
        if let Some(stdout) = stdout {
            let sender = sender.clone();
            tokio::spawn(async move { pump_lines(stdout, sender).await });
        }
        if let Some(stderr) = stderr {
            let sender = sender.clone();
            tokio::spawn(async move { pump_lines(stderr, sender).await });
        }
        drop(sender);

        self.registry.set_state(key, InstanceState::Running { pid });
        self.emit_state(key, InstanceState::Running { pid });
        self.emit_log(key, LogLevel::Info, format!("已启动游戏进程，PID={pid}"));

        let log_path = self
            .paths
            .logs_dir()
            .join(format!("game-{}.log", sanitize_key(key)));
        let mut log_file = tokio::fs::File::create(&log_path).await.ok();
        let mut parser = LogParser::default();

        while let Some(line) = receiver.recv().await {
            if let Some(entry) = parser.push(&line) {
                self.write_entry(key, &entry, log_file.as_mut()).await;
            }
        }
        if let Some(entry) = parser.flush() {
            self.write_entry(key, &entry, log_file.as_mut()).await;
        }

        let status = child
            .wait()
            .await
            .map_err(|error| AppError::Launch(format!("等待游戏进程失败：{error}")))?;
        Ok(status.code())
    }

    async fn download_stage(
        &self,
        key: &str,
        stage: LaunchStage,
        tasks: Vec<DownloadTask>,
    ) -> Result<()> {
        let total = tasks.len();
        if total == 0 {
            return Ok(());
        }
        let total_bytes = tasks
            .iter()
            .filter_map(|task| task.size)
            .fold(0u64, u64::saturating_add);
        self.events.emit(AppEvent::LaunchProgress {
            instance_id: key.to_string(),
            stage,
            message: format!("{}：{} 个文件", stage.label(), total),
            current: None,
            completed: 0,
            total,
            downloaded: 0,
            total_bytes: Some(total_bytes),
        });

        let (sender, mut receiver) = mpsc::channel::<ProgressEvent>(8192);
        let events = self.events.clone();
        let relay_key = key.to_string();
        let relay = tokio::spawn(async move {
            let mut completed = 0usize;
            let mut failed = 0usize;
            let mut current = None;
            let mut last = Instant::now() - Duration::from_secs(1);
            while let Some(event) = receiver.recv().await {
                current = Some(event.task_id.clone());
                match event.state {
                    ProgressState::Completed => completed += 1,
                    ProgressState::Skipped => completed += 1,
                    ProgressState::Failed => failed += 1,
                    _ => {}
                }
                if last.elapsed() >= Duration::from_millis(200) {
                    events.emit(AppEvent::LaunchProgress {
                        instance_id: relay_key.clone(),
                        stage,
                        message: format!(
                            "{}：{completed}/{total} 个文件{}",
                            stage.label(),
                            if failed > 0 {
                                format!("，{failed} 个失败")
                            } else {
                                String::new()
                            }
                        ),
                        current: current.clone(),
                        completed,
                        total,
                        downloaded: 0,
                        total_bytes: Some(total_bytes),
                    });
                    last = Instant::now();
                }
            }
            events.emit(AppEvent::LaunchProgress {
                instance_id: relay_key,
                stage,
                message: format!("{}：完成 {completed}/{total} 个文件", stage.label()),
                current,
                completed,
                total,
                downloaded: 0,
                total_bytes: Some(total_bytes),
            });
        });

        let downloader = Downloader::new(self.transport.clone(), self.download_options());
        let report = downloader.run(tasks, Some(sender)).await;
        let _ = relay.await;

        if !report.is_success() {
            let detail = report
                .failed
                .iter()
                .take(3)
                .map(|failure| format!("{}：{}", failure.task_id, failure.message))
                .collect::<Vec<_>>()
                .join("；");
            return Err(AppError::Launch(format!(
                "{} 有 {} 个文件失败：{detail}",
                stage.label(),
                report.failed.len()
            )));
        }
        Ok(())
    }

    async fn version_source(&self, id: &str) -> Result<HashMap<String, VersionInfo>> {
        let mut source: HashMap<String, VersionInfo> = HashMap::new();
        let mut pending = vec![id.to_string()];
        let mut depth = 0usize;
        while let Some(current) = pending.pop() {
            depth += 1;
            if depth > 32 {
                return Err(AppError::Launch(format!(
                    "版本 {id} 的继承链过深或出现循环"
                )));
            }
            if source.contains_key(&current) {
                continue;
            }
            let info = self.load_version_info(&current).await?;
            if let Some(parent) = info.inherits_from.clone() {
                pending.push(parent);
            }
            source.insert(current, info);
        }
        Ok(source)
    }

    /// Forge/NeoForge 首次启动时执行安装器，已有完整标记则直接复用。
    async fn ensure_forge_loader(&self, instance: &Instance, key: &str) -> Result<()> {
        let loader = instance.loader();
        if !matches!(loader, ModLoaderKind::Forge | ModLoaderKind::NeoForge) {
            return Ok(());
        }
        let Some(mc_version) = instance.minecraft_version().map(str::to_string) else {
            return Err(AppError::Launch("实例缺少 Minecraft 版本".to_string()));
        };
        let Some(loader_version) = instance.loader_version().map(str::to_string) else {
            return Err(AppError::Launch(format!(
                "{} 实例缺少加载器版本（mmc-pack.json）",
                loader.display_name()
            )));
        };
        let profile_id = loader_profile_id(loader, &mc_version, &loader_version)?;
        let version_path = self
            .paths
            .versions_dir()
            .join(&profile_id)
            .join(format!("{profile_id}.json"));
        let marker = self
            .paths
            .versions_dir()
            .join(&profile_id)
            .join(".installed");
        if version_path.is_file() && marker.is_file() {
            return Ok(());
        }

        self.emit_log(
            key,
            LogLevel::Info,
            format!(
                "首次启动：安装 {} {}（Processor 管线）",
                loader.display_name(),
                loader_version
            ),
        );
        let base_version = self.load_version_info(&mc_version).await?;
        let java = if let Some(path) = instance.config().java_path.clone() {
            if path.is_dir() {
                java_executable_for_home(&path)
            } else {
                path
            }
        } else {
            let result = tokio::task::spawn_blocking(move || find_for(21))
                .await
                .map_err(|error| AppError::Launch(format!("Java 探测任务失败：{error}")))?;
            result?.executable
        };

        let job = crate::installer::InstallerJob {
            paths: self.paths.clone(),
            transport: self.transport.clone(),
            download_options: self.download_options(),
            events: self.events.clone(),
            instance_id: key.to_string(),
            loader,
            minecraft_version: mc_version,
            loader_version,
            java,
            base_version,
            mirror: self.mirror(),
        };
        let installed = crate::installer::install_loader(&job).await?;
        self.emit_log(key, LogLevel::Info, format!("加载器安装完成：{installed}"));
        Ok(())
    }

    /// 解析实例版本：Vanilla 走 inheritsFrom 合并，Fabric/Quilt 走分层合并。
    async fn resolve_for_instance(&self, instance: &Instance) -> Result<VersionInfo> {
        let base_id = instance
            .minecraft_version()
            .ok_or_else(|| AppError::Launch("实例缺少 Minecraft 版本".to_string()))?
            .to_string();
        let mut source = self.version_source(&base_id).await?;
        let loader = instance.loader();

        if !loader.is_modded() {
            return Ok(VersionResolver::new(&source).resolve(&base_id)?);
        }

        if matches!(loader, ModLoaderKind::Forge | ModLoaderKind::NeoForge) {
            let loader_version = instance
                .loader_version()
                .ok_or_else(|| {
                    AppError::Launch(format!(
                        "{} 实例缺少加载器版本（mmc-pack.json）",
                        loader.display_name()
                    ))
                })?
                .to_string();
            let layer_id = loader_profile_id(loader, &base_id, &loader_version)?;
            let layer = self.load_version_info(&layer_id).await?;
            source.insert(layer_id.clone(), layer);
            let ids = vec![base_id, layer_id];
            return Ok(VersionResolver::new(&source).resolve_layered(&ids)?);
        }

        let Some(flavor) = loader_flavor(loader) else {
            return Err(AppError::Launch(format!(
                "{} 加载器暂不支持",
                loader.display_name()
            )));
        };
        let loader_version = instance
            .loader_version()
            .ok_or_else(|| {
                AppError::Launch(format!(
                    "{} 实例缺少加载器版本（mmc-pack.json）",
                    loader.display_name()
                ))
            })?
            .to_string();
        let profile = self
            .ensure_loader_profile(flavor, &base_id, &loader_version)
            .await?;
        let layer_id = profile.id.clone();
        source.insert(layer_id.clone(), profile.version);
        let ids = vec![base_id, layer_id];
        Ok(VersionResolver::new(&source).resolve_layered(&ids)?)
    }

    /// 读取/下载 loader profile，并缓存为本地 VersionInfo 层。
    async fn ensure_loader_profile(
        &self,
        flavor: LoaderFlavor,
        game_version: &str,
        loader_version: &str,
    ) -> Result<LoaderProfile> {
        let cache = self
            .paths
            .versions_dir()
            .join("loader-profiles")
            .join(flavor.as_str())
            .join(game_version)
            .join(format!("{loader_version}.json"));
        if let Ok(bytes) = tokio::fs::read(&cache).await {
            if let Ok(version) = serde_json::from_slice::<VersionInfo>(&bytes) {
                return Ok(LoaderProfile {
                    id: version.id.clone(),
                    loader_version: loader_version.to_string(),
                    version,
                });
            }
        }

        let client = LoaderMetaClient::new(self.transport.as_ref(), self.mirror());
        let profile = client.profile(flavor, game_version, loader_version).await?;
        let bytes = serde_json::to_vec_pretty(&profile.version)?;
        save_atomic(&cache, &bytes)?;
        let version_cache = self
            .paths
            .versions_dir()
            .join(&profile.id)
            .join(format!("{}.json", profile.id));
        let _ = save_atomic(&version_cache, &bytes);
        Ok(profile)
    }

    /// 检查本地模组 SHA1 是否有 Modrinth 兼容更新。
    pub fn check_mod_updates(&self, instance: Instance) {
        let service = self.clone();
        let Ok(runtime) = runtime() else {
            self.status("异步运行时不可用，无法检查更新");
            return;
        };
        runtime.spawn(async move {
            let key = instance_key(&instance);
            match service.check_mod_updates_inner(&instance).await {
                Ok(updates) => {
                    let count = updates.len();
                    service.events.emit(AppEvent::ModUpdatesLoaded {
                        instance_id: key.clone(),
                        updates,
                    });
                    service.status(format!("更新检查完成：{count} 个可更新"));
                }
                Err(error) => {
                    service.events.emit(AppEvent::ModUpdateFailed {
                        instance_id: key,
                        message: error.to_string(),
                    });
                }
            }
        });
    }

    async fn check_mod_updates_inner(
        &self,
        instance: &Instance,
    ) -> Result<Vec<crate::events::ModUpdate>> {
        let Some(flavor) = loader_flavor(instance.loader()) else {
            return Err(AppError::Mods("该实例不支持 Modrinth 更新检查".to_string()));
        };
        let Some(game_version) = instance.minecraft_version().map(str::to_string) else {
            return Err(AppError::Mods("实例缺少 Minecraft 版本".to_string()));
        };
        let local = self.local_mods(instance)?;
        let hashes: Vec<String> = local.iter().filter_map(|item| item.sha1.clone()).collect();
        if hashes.is_empty() {
            self.status("本地没有可用于更新检查的模组");
            return Ok(Vec::new());
        }
        self.status(format!("正在检查 {} 个模组的更新…", hashes.len()));
        let client = ModrinthClient::new(self.transport.as_ref(), game_version, Some(flavor));
        let found = client.check_updates(&hashes).await?;
        let mut updates = Vec::new();
        for item in local {
            let Some(sha1) = item.sha1.as_deref() else {
                continue;
            };
            let Some(version) = found.get(sha1) else {
                continue;
            };
            if version.file.filename == item.file_name && version.version_number == item.version {
                continue;
            }
            updates.push(crate::events::ModUpdate {
                path: item.path.clone(),
                name: item.name.clone(),
                current_version: item.version.clone(),
                latest_version: version.version_number.clone(),
                version_id: version.id.clone(),
                file_name: version.file.filename.clone(),
                enabled: item.enabled,
            });
        }
        updates.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(updates)
    }

    /// 下载并替换一个模组更新，保留启停状态。
    pub fn update_mod(&self, instance: Instance, update: crate::events::ModUpdate) {
        let service = self.clone();
        let Ok(runtime) = runtime() else {
            self.status("异步运行时不可用，无法更新模组");
            return;
        };
        runtime.spawn(async move {
            let key = instance_key(&instance);
            match service.update_mod_inner(&instance, &update).await {
                Ok(()) => {
                    service.events.emit(AppEvent::ModsChanged {
                        instance_id: key.clone(),
                    });
                    service.events.emit(AppEvent::ModInstallFinished {
                        instance_id: key,
                        installed: 1,
                        skipped: 0,
                        failed: 0,
                        message: format!("{} 已更新到 {}", update.name, update.latest_version),
                    });
                }
                Err(error) => {
                    service.events.emit(AppEvent::ModUpdateFailed {
                        instance_id: key,
                        message: format!("更新 {} 失败：{error}", update.name),
                    });
                }
            }
        });
    }

    async fn update_mod_inner(
        &self,
        instance: &Instance,
        update: &crate::events::ModUpdate,
    ) -> Result<()> {
        let Some(flavor) = loader_flavor(instance.loader()) else {
            return Err(AppError::Mods("该实例不支持 Modrinth 更新".to_string()));
        };
        let Some(game_version) = instance.minecraft_version().map(str::to_string) else {
            return Err(AppError::Mods("实例缺少 Minecraft 版本".to_string()));
        };
        let client = ModrinthClient::new(self.transport.as_ref(), game_version, Some(flavor));
        let version = client.version_by_id(&update.version_id).await?;
        let file_name = if update.enabled {
            version.file.filename.clone()
        } else {
            format!("{}.disabled", version.file.filename)
        };
        let mods_dir = instance.mods_dir();
        tokio::fs::create_dir_all(&mods_dir)
            .await
            .map_err(|error| AppError::Mods(format!("创建 mods 目录失败：{error}")))?;
        let destination = mods_dir.join(&file_name);
        let mut task = DownloadTask::new(
            update.name.clone(),
            version.file.url.clone(),
            destination.clone(),
        );
        if let Some(sha1) = version.file.sha1.clone() {
            task = task.with_sha1(sha1);
        }
        if version.file.size > 0 {
            task = task.with_size(version.file.size);
        }
        self.status(format!(
            "正在更新 {} → {}…",
            update.name, version.version_number
        ));
        let report = Downloader::new(self.transport.clone(), self.download_options())
            .run(vec![task], None)
            .await;
        if !report.is_success() {
            let detail = report
                .failed
                .first()
                .map(|failure| failure.message.clone())
                .unwrap_or_else(|| "未知错误".to_string());
            return Err(AppError::Mods(format!("下载更新失败：{detail}")));
        }
        if update.path != destination && update.path.is_file() {
            tokio::fs::remove_file(&update.path)
                .await
                .map_err(|error| AppError::Mods(format!("删除旧模组失败：{error}")))?;
        }
        self.status(format!(
            "{} 已更新到 {}",
            update.name, version.version_number
        ));
        Ok(())
    }

    /// 搜索 Modrinth 整合包。
    pub fn search_modpacks(&self, query: String) {
        let Ok(runtime) = runtime() else {
            self.status("异步运行时不可用，无法搜索整合包");
            return;
        };
        let request_id = self.next_request_id();
        let service = self.clone();
        let query_for_task = query.clone();
        runtime.spawn(async move {
            let client = ModrinthClient::new(service.transport.as_ref(), "1.21.4", None);
            match client.search_modpacks(&query_for_task, 20).await {
                Ok(packs) => service.events.emit(AppEvent::ModpackSearchLoaded {
                    request_id,
                    query: query_for_task,
                    packs,
                }),
                Err(error) => service.events.emit(AppEvent::ModpackFailed {
                    message: format!("整合包搜索失败：{error}"),
                }),
            }
        });
    }

    /// 加载某个整合包的全部版本。
    pub fn load_modpack_versions(&self, project_id: String) {
        let Ok(runtime) = runtime() else {
            return;
        };
        let request_id = self.next_request_id();
        let service = self.clone();
        runtime.spawn(async move {
            let client = ModrinthClient::new(service.transport.as_ref(), "1.21.4", None);
            match client.modpack_versions(&project_id).await {
                Ok(versions) => service.events.emit(AppEvent::ModpackVersionsLoaded {
                    request_id,
                    project_id,
                    versions,
                }),
                Err(error) => service.events.emit(AppEvent::ModpackFailed {
                    message: format!("读取整合包版本失败：{error}"),
                }),
            }
        });
    }

    /// 搜索光影或资源包（按实例 MC 版本过滤）。
    pub fn search_content(&self, kind: PackKind, game_version: String, query: String) {
        let Ok(runtime) = runtime() else {
            return;
        };
        let request_id = self.next_request_id();
        let service = self.clone();
        runtime.spawn(async move {
            let client = ModrinthClient::new(service.transport.as_ref(), game_version, None);
            let kind_name = kind.project_type().to_string();
            match client.search_content(kind.project_type(), &query, 20).await {
                Ok(hits) => service.events.emit(AppEvent::ContentSearchLoaded {
                    request_id,
                    kind: kind_name,
                    query,
                    hits,
                }),
                Err(error) => service.events.emit(AppEvent::ContentSearchFailed {
                    kind: kind_name,
                    message: error.to_string(),
                }),
            }
        });
    }

    /// 下载并安装 Modrinth 光影/资源包到实例对应目录。
    pub fn install_content(&self, instance: Instance, kind: PackKind, project_id: String) {
        let Ok(runtime) = runtime() else {
            return;
        };
        let service = self.clone();
        runtime.spawn(async move {
            let key = instance_key(&instance);
            let kind_name = kind.project_type().to_string();
            let Some(game_version) = instance.minecraft_version().map(str::to_string) else {
                service.events.emit(AppEvent::ContentInstallStatus {
                    instance_id: key,
                    kind: kind_name,
                    message: "实例缺少 Minecraft 版本".to_string(),
                });
                return;
            };
            let client = ModrinthClient::new(service.transport.as_ref(), game_version, None);
            let versions = match client.project_versions(&project_id).await {
                Ok(versions) => versions,
                Err(error) => {
                    service.events.emit(AppEvent::ContentInstallStatus {
                        instance_id: key,
                        kind: kind_name,
                        message: format!("读取版本失败：{error}"),
                    });
                    return;
                }
            };
            let Some(version) = versions.into_iter().next() else {
                service.events.emit(AppEvent::ContentInstallStatus {
                    instance_id: key,
                    kind: kind_name,
                    message: "没有适配当前 MC 版本的下载".to_string(),
                });
                return;
            };
            let Some(filename) = Path::new(&version.file.filename)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
            else {
                service.events.emit(AppEvent::ContentInstallStatus {
                    instance_id: key,
                    kind: kind_name,
                    message: "下载文件名无效".to_string(),
                });
                return;
            };
            let directory = instance.minecraft_dir().join(kind.directory());
            if let Err(error) = tokio::fs::create_dir_all(&directory).await {
                service.events.emit(AppEvent::ContentInstallStatus {
                    instance_id: key,
                    kind: kind_name,
                    message: format!("创建目录失败：{error}"),
                });
                return;
            }
            service.events.emit(AppEvent::ContentInstallStatus {
                instance_id: key.clone(),
                kind: kind_name.clone(),
                message: format!("正在下载 {}…", version.file.filename),
            });
            let mut task = DownloadTask::new(
                filename.clone(),
                version.file.url.clone(),
                directory.join(&filename),
            );
            if let Some(sha1) = version.file.sha1.clone() {
                task = task.with_sha1(sha1);
            }
            if version.file.size > 0 {
                task = task.with_size(version.file.size);
            }
            let report = Downloader::new(service.transport.clone(), service.download_options())
                .run(vec![task], None)
                .await;
            let message = if report.is_success() {
                format!("已安装 {}", version.file.filename)
            } else {
                report
                    .failed
                    .first()
                    .map(|failure| format!("安装失败：{}", failure.message))
                    .unwrap_or_else(|| "安装失败".to_string())
            };
            service.events.emit(AppEvent::ContentInstallStatus {
                instance_id: key.clone(),
                kind: kind_name,
                message,
            });
            service
                .events
                .emit(AppEvent::ContentChanged { instance_id: key });
        });
    }

    /// 下载指定 Modrinth 整合包版本并创建实例。
    pub fn install_modpack_version(&self, version_id: String, group: Option<String>) {
        self.install_modpack_version_with_icon(version_id, group, None);
    }

    pub fn install_modpack_version_with_icon(
        &self,
        version_id: String,
        group: Option<String>,
        icon_url: Option<String>,
    ) {
        let Ok(runtime) = runtime() else {
            return;
        };
        let service = self.clone();
        runtime.spawn(async move {
            match service
                .download_and_install_modpack(&version_id, group, icon_url)
                .await
            {
                Ok((instance, _)) => {
                    service.events.emit(AppEvent::ModpackInstalled {
                        instance_id: instance_key(&instance),
                        name: instance.name().to_string(),
                    });
                }
                Err(error) => service.events.emit(AppEvent::ModpackFailed {
                    message: error.to_string(),
                }),
            }
        });
    }

    /// 从本地 mrpack 文件导入实例。
    pub fn import_modpack_file(&self, path: PathBuf, group: Option<String>) {
        let Ok(runtime) = runtime() else {
            return;
        };
        let service = self.clone();
        runtime.spawn(async move {
            match service.apply_mrpack(&path, group).await {
                Ok(instance) => {
                    service.events.emit(AppEvent::ModpackInstalled {
                        instance_id: instance_key(&instance),
                        name: instance.name().to_string(),
                    });
                }
                Err(error) => service.events.emit(AppEvent::ModpackFailed {
                    message: error.to_string(),
                }),
            }
        });
    }

    async fn download_and_install_modpack(
        &self,
        version_id: &str,
        group: Option<String>,
        icon_url: Option<String>,
    ) -> Result<(Instance, String)> {
        let client = ModrinthClient::new(self.transport.as_ref(), "1.21.4", None);
        let version = client.version_by_id(version_id).await?;
        let cache_dir = self.paths.root().join("cache").join("modpacks");
        tokio::fs::create_dir_all(&cache_dir)
            .await
            .map_err(|error| AppError::Mods(format!("创建整合包缓存失败：{error}")))?;
        let destination = cache_dir.join(&version.file.filename);
        let mut task = DownloadTask::new(
            version.file.filename.clone(),
            version.file.url.clone(),
            destination.clone(),
        );
        if let Some(sha1) = version.file.sha1.clone() {
            task = task.with_sha1(sha1);
        }
        if version.file.size > 0 {
            task = task.with_size(version.file.size);
        }
        self.events.emit(AppEvent::ModpackStatus {
            message: "下载整合包索引…".to_string(),
            completed: 0,
            total: 1,
        });
        let report = Downloader::new(self.transport.clone(), self.download_options())
            .run(vec![task], None)
            .await;
        if !report.is_success() {
            let detail = report
                .failed
                .first()
                .map(|failure| failure.message.clone())
                .unwrap_or_else(|| "未知错误".to_string());
            return Err(AppError::Mods(format!("整合包下载失败：{detail}")));
        }
        let instance = self.apply_mrpack(&destination, group).await?;
        if let Some(icon_url) = icon_url {
            let _ = self.cache_source_icon(&instance, &icon_url).await;
        }
        Ok((instance, version.version_number))
    }

    async fn cache_source_icon(&self, instance: &Instance, url: &str) -> Result<()> {
        let response = reqwest::get(url)
            .await
            .map_err(|error| AppError::Mods(format!("下载整合包图标失败：{error}")))?;
        if !response.status().is_success() {
            return Err(AppError::Mods(format!(
                "下载整合包图标失败：HTTP {}",
                response.status()
            )));
        }
        let bytes = response
            .bytes()
            .await
            .map_err(|error| AppError::Mods(format!("读取整合包图标失败：{error}")))?;
        if bytes.is_empty() || bytes.len() > 1024 * 1024 {
            return Err(AppError::Mods("整合包图标大小无效".to_string()));
        }
        let image = image::load_from_memory(&bytes)
            .map_err(|error| AppError::Mods(format!("解码整合包图标失败：{error}")))?
            .to_rgba8();
        let path = instance.root().join("icon.png");
        image
            .save(&path)
            .map_err(|error| AppError::Mods(format!("写入整合包图标失败：{error}")))?;
        let mut instance = instance.clone();
        instance.config_mut().icon_key = "icon.png".to_string();
        instance.save()?;
        Ok(())
    }

    async fn apply_mrpack(&self, archive: &Path, group: Option<String>) -> Result<Instance> {
        let index = read_index(archive)?;
        let minecraft_version = index
            .minecraft_version()
            .ok_or_else(|| AppError::Mods("整合包缺少 Minecraft 版本".to_string()))?
            .to_string();
        let display_name = index.display_name();
        let name = self.unique_instance_name(&display_name);
        let instance = if let Some(loader) = index.loader() {
            self.create_modded_instance(
                &name,
                &minecraft_version,
                group.as_deref(),
                loader.kind,
                &loader.version,
            )?
        } else {
            self.create_instance(&name, &minecraft_version, group.as_deref())?
        };
        let game_dir = instance.minecraft_dir();
        tokio::fs::create_dir_all(&game_dir)
            .await
            .map_err(|error| AppError::Mods(format!("创建游戏目录失败：{error}")))?;
        let files = index.client_files();
        let total = files.len();
        self.events.emit(AppEvent::ModpackStatus {
            message: format!("整合包：准备下载 {total} 个客户端文件"),
            completed: 0,
            total,
        });
        let mut tasks = Vec::new();
        for file in &files {
            let relative = launcher_core::mrpack::validate_relative_path(&file.path)?;
            let destination = game_dir.join(relative);
            if let Some(parent) = destination.parent() {
                tokio::fs::create_dir_all(parent)
                    .await
                    .map_err(|error| AppError::Mods(format!("创建目录失败：{error}")))?;
            }
            let Some(url) = file.download_url() else {
                continue;
            };
            let mut task = DownloadTask::new(file.path.clone(), url.to_string(), destination);
            if let Some(sha1) = file.sha1() {
                task = task.with_sha1(sha1.to_string());
            }
            if file.file_size > 0 {
                task = task.with_size(file.file_size);
            }
            tasks.push(task);
        }
        let (sender, mut receiver) = mpsc::channel::<ProgressEvent>(8192);
        let events = self.events.clone();
        let relay = tokio::spawn(async move {
            let mut completed = 0usize;
            let mut last = Instant::now() - Duration::from_secs(1);
            while let Some(event) = receiver.recv().await {
                if matches!(
                    event.state,
                    ProgressState::Completed | ProgressState::Skipped | ProgressState::Failed
                ) {
                    completed += 1;
                }
                if last.elapsed() >= Duration::from_millis(250) {
                    events.emit(AppEvent::ModpackStatus {
                        message: format!("下载整合包文件：{completed}/{total}"),
                        completed,
                        total,
                    });
                    last = Instant::now();
                }
            }
        });
        let report = Downloader::new(self.transport.clone(), self.download_options())
            .run(tasks, Some(sender))
            .await;
        let _ = relay.await;
        if !report.is_success() {
            let detail = report
                .failed
                .iter()
                .take(3)
                .map(|failure| format!("{}：{}", failure.task_id, failure.message))
                .collect::<Vec<_>>()
                .join("；");
            return Err(AppError::Mods(format!("整合包文件下载失败：{detail}")));
        }
        for file in &files {
            let relative = launcher_core::mrpack::validate_relative_path(&file.path)?;
            let path = game_dir.join(relative);
            if file.sha512().is_some() && !verify_file_hashes(&path, file)? {
                let _ = tokio::fs::remove_file(&path).await;
                return Err(AppError::Mods(format!(
                    "整合包文件 SHA512 校验失败：{}",
                    file.path
                )));
            }
        }
        self.events.emit(AppEvent::ModpackStatus {
            message: "解压 overrides 与 client-overrides…".to_string(),
            completed: total,
            total,
        });
        let archive_for_extract = archive.to_path_buf();
        let game_dir_for_extract = game_dir.clone();
        let written = tokio::task::spawn_blocking(move || {
            extract_overrides(&archive_for_extract, &game_dir_for_extract)
        })
        .await
        .map_err(|error| AppError::Mods(format!("解压任务失败：{error}")))??;
        let sources_path = game_dir.join(".nmcl-modrinth.json");
        let mut sources: HashMap<String, ModrinthSource> = tokio::fs::read(&sources_path)
            .await
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        for file in &files {
            if let Some(filename) = Path::new(&file.path)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
            {
                if let Some(url) = file.download_url() {
                    sources.insert(
                        filename,
                        ModrinthSource {
                            project_id: String::new(),
                            version_id: index.version_id.clone(),
                            url: url.to_string(),
                            sha1: file.sha1().map(str::to_string),
                            size: file.file_size,
                        },
                    );
                }
            }
        }
        if !sources.is_empty() {
            tokio::fs::write(&sources_path, serde_json::to_vec_pretty(&sources)?)
                .await
                .map_err(|error| AppError::Mods(format!("写入 Modrinth 来源清单失败：{error}")))?;
        }
        let metadata = serde_json::json!({
            "name": display_name,
            "versionId": index.version_id,
            "summary": index.summary,
            "overrides": written,
        });
        tokio::fs::write(
            game_dir.join(".nmcl-mrpack.json"),
            serde_json::to_vec_pretty(&metadata)?,
        )
        .await
        .map_err(|error| AppError::Mods(format!("写入整合包元数据失败：{error}")))?;
        self.events.emit(AppEvent::InstancesChanged);
        self.events.emit(AppEvent::ModpackStatus {
            message: format!("整合包安装完成：{written} 个覆盖文件"),
            completed: total,
            total,
        });
        Ok(instance)
    }

    /// 导出实例为标准 mrpack。
    pub fn export_instance(&self, instance: Instance, destination: PathBuf) {
        let Ok(runtime) = runtime() else {
            return;
        };
        let service = self.clone();
        runtime.spawn(async move {
            let result =
                tokio::task::spawn_blocking(move || export_mrpack(&instance, &destination)).await;
            match result {
                Ok(Ok(path)) => {
                    service
                        .events
                        .emit(AppEvent::ModpackExportFinished { path });
                }
                Ok(Err(error)) => service.events.emit(AppEvent::ModpackFailed {
                    message: error.to_string(),
                }),
                Err(error) => service.events.emit(AppEvent::ModpackFailed {
                    message: format!("导出任务失败：{error}"),
                }),
            }
        });
    }

    /// 复制实例目录并重命名副本。
    pub fn clone_instance(&self, instance: Instance) -> Result<Instance> {
        let name = self.unique_instance_name(&format!("{} 副本", instance.name()));
        let destination = self.paths.instances_dir().join(&name);
        copy_instance_dir(instance.root(), &destination)?;
        let mut clone = Instance::open(&destination)?;
        clone.config_mut().name = name;
        clone.save()?;
        self.events.emit(AppEvent::InstancesChanged);
        Ok(clone)
    }

    pub fn delete_instance(&self, instance: Instance) -> Result<()> {
        let root = instance.root().to_path_buf();
        if !root.starts_with(self.paths.instances_dir()) {
            return Err(AppError::Mods("实例路径不在 instances 目录内".to_string()));
        }
        std::fs::remove_dir_all(&root)
            .map_err(|error| AppError::Mods(format!("删除实例失败：{error}")))?;
        self.events.emit(AppEvent::InstancesChanged);
        self.status(format!("已删除实例：{}", instance.name()));
        Ok(())
    }

    pub fn set_instance_icon(&self, instance: Instance, icon_key: String) -> Result<()> {
        let mut instance = instance;
        instance.config_mut().icon_key = icon_key;
        instance.save()?;
        self.events.emit(AppEvent::InstancesChanged);
        Ok(())
    }

    fn unique_instance_name(&self, base: &str) -> String {
        let instances = self.paths.instances_dir();
        let mut candidate = base.trim().to_string();
        if candidate.is_empty() {
            candidate = "整合包".to_string();
        }
        if !instances.join(&candidate).exists() {
            return candidate;
        }
        for index in 2..1000 {
            let next = format!("{base} ({index})");
            if !instances.join(&next).exists() {
                return next;
            }
        }
        format!("{base} (copy)")
    }

    fn next_request_id(&self) -> u64 {
        self.request_counter.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// 递归收集 Modrinth 项目及 required 依赖，并批量下载到实例 mods。
    async fn install_mod_flow(
        &self,
        instance: &Instance,
        project_id: &str,
        key: &str,
    ) -> Result<()> {
        let Some(flavor) = loader_flavor(instance.loader()) else {
            return Err(AppError::Mods(
                "只有 Fabric/Quilt 实例支持 Modrinth 模组".to_string(),
            ));
        };
        let Some(game_version) = instance.minecraft_version().map(str::to_string) else {
            return Err(AppError::Mods("实例缺少 Minecraft 版本".to_string()));
        };
        let client = ModrinthClient::new(self.transport.as_ref(), game_version, Some(flavor));

        let mut queue = VecDeque::new();
        queue.push_back(ModDependency::Project(
            project_id.to_string(),
            VersionPriority::Explicit,
        ));
        let mut selected: HashMap<String, (ModrinthVersion, VersionPriority)> = HashMap::new();
        let mut seen_versions = HashSet::new();

        while let Some(dependency) = queue.pop_front() {
            if selected.len() >= 64 {
                break;
            }
            let (priority, version) = match dependency {
                ModDependency::Project(project, priority) => {
                    if let Some((_, current)) = selected.get(&project) {
                        if !should_replace(*current, priority) {
                            continue;
                        }
                    }
                    (priority, client.best_version(&project).await?)
                }
                ModDependency::Version(version_id, priority) => {
                    if !seen_versions.insert(version_id.clone()) {
                        continue;
                    }
                    let version = client.version_by_id(&version_id).await?;
                    if let Some((_, current)) = selected.get(&version.project_id) {
                        if !should_replace(*current, priority) {
                            continue;
                        }
                    }
                    (priority, version)
                }
            };
            for project in version.required_project_ids() {
                if project != version.project_id {
                    queue.push_back(ModDependency::Project(project, VersionPriority::Floating));
                }
            }
            for version_id in version.required_version_ids() {
                queue.push_back(ModDependency::Version(version_id, VersionPriority::Pinned));
            }
            selected.insert(version.project_id.clone(), (version, priority));
        }

        let versions: Vec<ModrinthVersion> =
            selected.into_values().map(|(version, _)| version).collect();
        if versions.is_empty() {
            return Err(AppError::Mods("没有找到可安装的版本".to_string()));
        }

        let mods_dir = instance.mods_dir();
        tokio::fs::create_dir_all(&mods_dir)
            .await
            .map_err(|error| AppError::Mods(format!("创建 mods 目录失败：{error}")))?;

        let mut tasks = Vec::new();
        let mut skipped = 0usize;
        let mut seen_files = HashSet::new();
        for version in &versions {
            if !seen_files.insert(version.file.filename.clone()) {
                continue;
            }
            let destination = mods_dir.join(&version.file.filename);
            let disabled = mods_dir.join(format!("{}.disabled", version.file.filename));
            if !destination.exists() && disabled.exists() {
                skipped += 1;
                continue;
            }
            let mut task = DownloadTask::new(
                version.file.filename.clone(),
                version.file.url.clone(),
                destination,
            );
            if let Some(sha1) = version.file.sha1.clone() {
                task = task.with_sha1(sha1);
            }
            if version.file.size > 0 {
                task = task.with_size(version.file.size);
            }
            tasks.push(task);
        }

        self.events.emit(AppEvent::ModInstallStatus {
            instance_id: key.to_string(),
            message: format!("下载 {} 个文件（{} 个模组）…", tasks.len(), versions.len()),
        });
        let downloader = Downloader::new(self.transport.clone(), self.download_options());
        let report = downloader.run(tasks, None).await;
        let failed = report.failed.len();
        let total_skipped = skipped + report.skipped;
        if failed == 0 {
            self.record_modrinth_sources(instance, &versions).await?;
        }
        let message = if failed == 0 {
            format!(
                "安装完成：{} 个新增、{} 个跳过",
                report.completed, total_skipped
            )
        } else {
            let detail = report
                .failed
                .iter()
                .take(3)
                .map(|failure| format!("{}：{}", failure.task_id, failure.message))
                .collect::<Vec<_>>()
                .join("；");
            format!(
                "{} 个新增、{} 个跳过、{} 个失败：{detail}",
                report.completed, total_skipped, failed
            )
        };
        self.events.emit(AppEvent::ModsChanged {
            instance_id: key.to_string(),
        });
        self.events.emit(AppEvent::ModInstallFinished {
            instance_id: key.to_string(),
            installed: report.completed,
            skipped: total_skipped,
            failed,
            message: message.clone(),
        });
        if failed > 0 {
            self.events
                .emit(AppEvent::Status(format!("Modrinth 安装：{message}")));
        }
        Ok(())
    }

    async fn record_modrinth_sources(
        &self,
        instance: &Instance,
        versions: &[ModrinthVersion],
    ) -> Result<()> {
        let path = instance.minecraft_dir().join(".nmcl-modrinth.json");
        let mut sources: HashMap<String, ModrinthSource> = tokio::fs::read(&path)
            .await
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        for version in versions {
            if version.file.filename.trim().is_empty() {
                continue;
            }
            sources.insert(
                version.file.filename.clone(),
                ModrinthSource {
                    project_id: version.project_id.clone(),
                    version_id: version.id.clone(),
                    url: version.file.url.clone(),
                    sha1: version.file.sha1.clone(),
                    size: version.file.size,
                },
            );
        }
        let bytes = serde_json::to_vec_pretty(&sources)?;
        tokio::fs::write(&path, bytes)
            .await
            .map_err(|error| AppError::Mods(format!("写入 Modrinth 来源清单失败：{error}")))?;
        Ok(())
    }

    async fn load_version_info(&self, id: &str) -> Result<VersionInfo> {
        let path = self
            .paths
            .versions_dir()
            .join(id)
            .join(format!("{id}.json"));
        if let Ok(bytes) = tokio::fs::read(&path).await {
            if let Ok(info) = serde_json::from_slice::<VersionInfo>(&bytes) {
                return Ok(info);
            }
        }

        let manifest = self.fetch_manifest().await?;
        let summary = manifest
            .find(id)
            .ok_or_else(|| AppError::Launch(format!("版本清单中找不到 {id}")))?;
        let client = MetadataClient::with_mirror(self.transport.as_ref(), self.mirror());
        let info = client.fetch_version(summary).await?;
        let bytes = serde_json::to_vec_pretty(&info)?;
        save_atomic(&path, &bytes)?;
        Ok(info)
    }

    async fn fetch_manifest(&self) -> Result<VersionManifestV2> {
        let cache = self.paths.meta_dir().join("version_manifest_v2.json");
        let client = MetadataClient::with_mirror(self.transport.as_ref(), self.mirror());
        match client.fetch_manifest().await {
            Ok(manifest) => {
                if let Ok(bytes) = serde_json::to_vec_pretty(&manifest) {
                    let _ = save_atomic(&cache, &bytes);
                }
                Ok(manifest)
            }
            Err(error) => {
                if let Ok(bytes) = tokio::fs::read(&cache).await {
                    if let Ok(manifest) = serde_json::from_slice(&bytes) {
                        return Ok(manifest);
                    }
                }
                Err(error.into())
            }
        }
    }

    async fn select_java(
        &self,
        instance: &Instance,
        version: &VersionInfo,
    ) -> Result<JavaInstallation> {
        if let Some(path) = instance.config().java_path.clone() {
            let executable = if path.is_dir() {
                java_executable_for_home(&path)
            } else {
                path
            };
            let executable_for_task = executable.clone();
            let result = tokio::task::spawn_blocking(move || probe(&executable_for_task))
                .await
                .map_err(|error| AppError::Launch(format!("Java 探测任务失败：{error}")))?;
            return Ok(result?);
        }

        let required = version.required_java_major().unwrap_or(21);
        let result = tokio::task::spawn_blocking(move || find_for(required))
            .await
            .map_err(|error| AppError::Launch(format!("Java 探测任务失败：{error}")))?;
        Ok(result?)
    }

    fn emit_state(&self, key: &str, state: InstanceState) {
        self.registry.set_state(key, state);
        self.events.emit(AppEvent::InstanceStateChanged {
            instance_id: key.to_string(),
            state,
        });
    }

    fn emit_stage(&self, key: &str, stage: LaunchStage, message: &str) {
        self.events.emit(AppEvent::LaunchProgress {
            instance_id: key.to_string(),
            stage,
            message: message.to_string(),
            current: None,
            completed: 0,
            total: 0,
            downloaded: 0,
            total_bytes: None,
        });
    }

    fn emit_log(&self, key: &str, level: LogLevel, line: impl Into<String>) {
        self.events.emit(AppEvent::Log {
            instance_id: key.to_string(),
            level,
            line: line.into(),
        });
    }

    async fn write_entry(&self, key: &str, entry: &LogEntry, file: Option<&mut tokio::fs::File>) {
        self.emit_log(key, entry.level, entry.text.clone());
        if let Some(file) = file {
            let _ = file.write_all(entry.text.as_bytes()).await;
            let _ = file.write_all(b"\n").await;
        }
    }

    fn check_cancel(&self, cancel: &Arc<AtomicBool>) -> Result<()> {
        if cancel.load(Ordering::SeqCst) {
            return Err(AppError::Launch("启动已取消".to_string()));
        }
        Ok(())
    }
}

static RUNTIME: OnceLock<std::result::Result<tokio::runtime::Runtime, String>> = OnceLock::new();

fn runtime() -> Result<&'static tokio::runtime::Runtime> {
    let runtime = RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .thread_name("nmcl-worker")
            .build()
            .map_err(|error| error.to_string())
    });
    match runtime {
        Ok(runtime) => Ok(runtime),
        Err(message) => Err(AppError::Runtime(message.clone())),
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct ModrinthSource {
    project_id: String,
    version_id: String,
    url: String,
    sha1: Option<String>,
    size: u64,
}

fn copy_instance_dir(source: &Path, destination: &Path) -> Result<()> {
    fn copy(source: &Path, destination: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(destination)?;
        for entry in std::fs::read_dir(source)? {
            let entry = entry?;
            let name = entry.file_name();
            if name == "logs" || name == "crash-reports" {
                continue;
            }
            let from = entry.path();
            let to = destination.join(&name);
            if from.is_dir() {
                copy(&from, &to)?;
            } else {
                std::fs::copy(&from, &to)?;
            }
        }
        Ok(())
    }
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| AppError::Mods(format!("创建克隆目录失败：{error}")))?;
    }
    copy(source, destination).map_err(|error| AppError::Mods(format!("复制实例失败：{error}")))?;
    Ok(())
}

fn export_mrpack(instance: &Instance, destination: &Path) -> Result<PathBuf> {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    let game_dir = instance.minecraft_dir();
    let sources_path = game_dir.join(".nmcl-modrinth.json");
    let sources: HashMap<String, ModrinthSource> = std::fs::read(&sources_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let minecraft_version = instance
        .minecraft_version()
        .ok_or_else(|| AppError::Mods("实例缺少 Minecraft 版本".to_string()))?;
    let loader = instance.loader();
    let dependencies = dependencies_for(minecraft_version, loader, instance.loader_version());

    let mut files = Vec::new();
    let mods_dir = game_dir.join("mods");
    let mut exported_names = HashSet::new();
    if let Ok(entries) = std::fs::read_dir(&mods_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(filename) = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
            else {
                continue;
            };
            let Some(source) = sources.get(&filename) else {
                continue;
            };
            let actual = launcher_core::file_sha1(&path);
            if source.sha1.is_some() && actual != source.sha1 {
                continue;
            }
            let mut hashes = std::collections::BTreeMap::new();
            if let Some(sha1) = actual {
                hashes.insert("sha1".to_string(), sha1);
            }
            let size = std::fs::metadata(&path)
                .map(|meta| meta.len())
                .unwrap_or(source.size);
            files.push(launcher_core::MrpackFile {
                path: format!("mods/{filename}"),
                hashes,
                env: launcher_core::MrpackEnv::default(),
                downloads: vec![source.url.clone()],
                file_size: size,
            });
            exported_names.insert(filename);
        }
    }

    let index = launcher_core::MrpackIndex {
        format_version: 1,
        game: "minecraft".to_string(),
        version_id: format!("nmcl-{}", chrono_like_stamp()),
        name: instance.name().to_string(),
        summary: "由 NMCL 导出".to_string(),
        files,
        dependencies,
    };
    let index_bytes = serde_json::to_vec_pretty(&index)?;
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| AppError::Mods(format!("创建导出目录失败：{error}")))?;
    }
    let temp = destination.with_extension("mrpack.tmp");
    let file = std::fs::File::create(&temp)
        .map_err(|error| AppError::Mods(format!("创建导出文件失败：{error}")))?;
    let mut zip = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    zip.start_file(launcher_core::MRPACK_INDEX, options)
        .map_err(|error| AppError::Mods(format!("写入 mrpack 索引失败：{error}")))?;
    zip.write_all(&index_bytes)
        .map_err(|error| AppError::Mods(format!("写入 mrpack 索引失败：{error}")))?;
    if instance.pack_path().is_file() {
        zip.start_file("mmc-pack.json", options)
            .map_err(|error| AppError::Mods(format!("写入 mmc-pack 失败：{error}")))?;
        zip.write_all(
            &std::fs::read(instance.pack_path())
                .map_err(|error| AppError::Mods(format!("读取 mmc-pack 失败：{error}")))?,
        )
        .map_err(|error| AppError::Mods(format!("写入 mmc-pack 失败：{error}")))?;
    }
    if instance.config_path().is_file() {
        zip.start_file("instance.cfg", options)
            .map_err(|error| AppError::Mods(format!("写入 instance.cfg 失败：{error}")))?;
        zip.write_all(
            &std::fs::read(instance.config_path())
                .map_err(|error| AppError::Mods(format!("读取 instance.cfg 失败：{error}")))?,
        )
        .map_err(|error| AppError::Mods(format!("写入 instance.cfg 失败：{error}")))?;
    }
    add_dir_to_zip(&mut zip, &mods_dir, "overrides/mods", options, &|name| {
        !exported_names.contains(name)
    })?;
    add_dir_to_zip(
        &mut zip,
        &game_dir.join("config"),
        "overrides/config",
        options,
        &|_| true,
    )?;
    if game_dir.join("options.txt").is_file() {
        zip.start_file("overrides/options.txt", options)
            .map_err(|error| AppError::Mods(format!("写入 options.txt 失败：{error}")))?;
        zip.write_all(
            &std::fs::read(game_dir.join("options.txt"))
                .map_err(|error| AppError::Mods(format!("读取 options.txt 失败：{error}")))?,
        )
        .map_err(|error| AppError::Mods(format!("写入 options.txt 失败：{error}")))?;
    }
    zip.finish()
        .map_err(|error| AppError::Mods(format!("完成 mrpack 失败：{error}")))?;
    std::fs::rename(&temp, destination)
        .map_err(|error| AppError::Mods(format!("保存 mrpack 失败：{error}")))?;
    Ok(destination.to_path_buf())
}

fn add_dir_to_zip(
    zip: &mut zip::ZipWriter<std::fs::File>,
    root: &Path,
    prefix: &str,
    options: zip::write::SimpleFileOptions,
    include: &dyn Fn(&str) -> bool,
) -> Result<()> {
    use std::io::Write;
    if !root.is_dir() {
        return Ok(());
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = std::fs::read_dir(&dir)
            .map_err(|error| AppError::Mods(format!("读取导出目录失败：{error}")))?;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let Some(name) = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
            else {
                continue;
            };
            if !include(&name) {
                continue;
            }
            let relative = path
                .strip_prefix(root)
                .map_err(|error| AppError::Mods(format!("导出相对路径失败：{error}")))?;
            let archive_path =
                format!("{prefix}/{}", relative.to_string_lossy().replace('\\', "/"));
            zip.start_file(archive_path, options)
                .map_err(|error| AppError::Mods(format!("写入覆盖文件失败：{error}")))?;
            zip.write_all(
                &std::fs::read(&path)
                    .map_err(|error| AppError::Mods(format!("读取覆盖文件失败：{error}")))?,
            )
            .map_err(|error| AppError::Mods(format!("写入覆盖文件失败：{error}")))?;
        }
    }
    Ok(())
}

fn download_options_for(settings: &GlobalSettings) -> DownloadOptions {
    DownloadOptions {
        concurrency: settings.max_concurrent,
        retries: settings.retries,
        request_timeout: Duration::from_secs(settings.timeout_secs),
        ..DownloadOptions::default()
    }
}

fn chrono_like_stamp() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    format!("{seconds}")
}

#[derive(Debug, Clone)]
enum ModDependency {
    Project(String, VersionPriority),
    Version(String, VersionPriority),
}

fn loader_flavor(loader: ModLoaderKind) -> Option<LoaderFlavor> {
    match loader {
        ModLoaderKind::Fabric => Some(LoaderFlavor::Fabric),
        ModLoaderKind::Quilt => Some(LoaderFlavor::Quilt),
        ModLoaderKind::Forge => Some(LoaderFlavor::Forge),
        ModLoaderKind::NeoForge => Some(LoaderFlavor::NeoForge),
        _ => None,
    }
}

fn task_label(file: &RemoteFile, index: usize) -> String {
    file.destination
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| format!("file-{index}"))
}

fn sanitize_key(key: &str) -> String {
    key.chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
                character
            } else {
                '_'
            }
        })
        .collect()
}

fn save_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| AppError::Launch(format!("创建元数据目录失败：{error}")))?;
    }
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, bytes)
        .map_err(|error| AppError::Launch(format!("写入 {} 失败：{error}", temporary.display())))?;
    if path.exists() {
        let _ = std::fs::remove_file(path);
    }
    std::fs::rename(&temporary, path)
        .map_err(|error| AppError::Launch(format!("重命名 {} 失败：{error}", path.display())))?;
    Ok(())
}

async fn pump_lines<R>(reader: R, sender: mpsc::Sender<String>)
where
    R: tokio::io::AsyncRead + Unpin,
{
    let mut lines = BufReader::new(reader).lines();
    loop {
        match lines.next_line().await {
            Ok(Some(line)) => {
                if sender.send(line).await.is_err() {
                    break;
                }
            }
            Ok(None) => break,
            Err(_) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launch::instance_key;
    use launcher_core::Instance;
    use tempfile::tempdir;

    fn service(temp: &tempfile::TempDir) -> AppService {
        AppService::new(CorePaths::new(temp.path().join("data")), Mirror::Bmclapi)
            .expect("创建服务")
    }

    #[test]
    fn account_changes_emit_events_and_persist() {
        let temp = tempdir().expect("临时目录");
        let service = service(&temp);
        let mut receiver = service.subscribe();

        let steve = service.create_offline_account("Steve").expect("创建 Steve");
        assert_eq!(
            receiver.try_recv().expect("事件"),
            AppEvent::AccountsChanged
        );
        assert!(matches!(
            receiver.try_recv().expect("事件"),
            AppEvent::ActiveAccountChanged { .. }
        ));

        let alex = service.create_offline_account("Alex").expect("创建 Alex");
        assert_eq!(service.accounts().len(), 2);
        assert_eq!(
            service.active_account().map(|account| account.username),
            Some("Steve".to_string())
        );

        service.set_active_account(&alex.id).expect("切换");
        assert_eq!(
            service.active_account().map(|account| account.username),
            Some("Alex".to_string())
        );

        let renamed = service.rename_account(&alex.id, "Notch").expect("改名");
        assert_eq!(renamed.uuid, launcher_auth::offline_uuid("Notch"));

        service.remove_account(&steve.id).expect("删除");
        assert_eq!(service.accounts().len(), 1);

        let reopened = AccountStore::load(temp.path().join("data/accounts.json")).expect("重载");
        assert_eq!(reopened.accounts().len(), 1);
        assert_eq!(
            reopened.active().map(|account| account.username.as_str()),
            Some("Notch")
        );
    }

    #[test]
    fn duplicate_account_reports_auth_error() {
        let temp = tempdir().expect("临时目录");
        let service = service(&temp);
        service.create_offline_account("Steve").expect("创建");
        let error = service.create_offline_account("steve").expect_err("重名");
        assert!(matches!(error, crate::AppError::Auth(_)));
    }

    #[test]
    fn creates_instance_with_group_and_saves() {
        let temp = tempdir().expect("临时目录");
        let service = service(&temp);
        let instance = service
            .create_instance("测试实例", "1.21.4", Some("Modpacks"))
            .expect("创建实例");
        assert!(instance.root().join("instance.cfg").is_file());
        assert!(instance.root().join("mmc-pack.json").is_file());
        assert_eq!(instance.config().group.as_deref(), Some("Modpacks"));
        assert_eq!(instance.minecraft_version(), Some("1.21.4"));

        let reloaded = Instance::open(instance.root()).expect("重新打开");
        assert_eq!(reloaded.name(), "测试实例");
        assert_eq!(reloaded.config().group.as_deref(), Some("Modpacks"));
    }

    #[test]
    fn creates_modded_instance_and_persists_loader() {
        let temp = tempdir().expect("临时目录");
        let service = service(&temp);
        let instance = service
            .create_modded_instance(
                "Fabric Test",
                "1.21.4",
                Some("Modpacks"),
                launcher_core::ModLoaderKind::Fabric,
                "0.16.10",
            )
            .expect("创建");
        assert_eq!(instance.loader(), launcher_core::ModLoaderKind::Fabric);
        assert_eq!(instance.loader_version(), Some("0.16.10"));
        assert_eq!(instance.config().group.as_deref(), Some("Modpacks"));

        let reopened = Instance::open(instance.root()).expect("重开");
        assert_eq!(reopened.loader(), launcher_core::ModLoaderKind::Fabric);
        assert_eq!(reopened.loader_version(), Some("0.16.10"));
    }

    #[test]
    fn stop_idle_instance_reports_not_running() {
        let temp = tempdir().expect("临时目录");
        let service = service(&temp);
        let error = service.stop_instance("missing").expect_err("未运行");
        assert!(matches!(error, crate::AppError::NotRunning));
    }

    #[test]
    fn instance_key_uses_directory_name() {
        let temp = tempdir().expect("临时目录");
        let service = service(&temp);
        let instance = service
            .create_instance("Key Test", "1.21.4", None)
            .expect("创建实例");
        assert_eq!(
            instance_key(&instance),
            instance.root().file_name().unwrap().to_string_lossy()
        );
    }
}
