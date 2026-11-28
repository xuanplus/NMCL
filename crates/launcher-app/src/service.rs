//! 账号服务、实例创建与启动编排。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use launcher_auth::{Account, AccountStore};
use launcher_core::assets::AssetIndexFile;
use launcher_core::launch::{
    asset_object_downloads, AuthInfo, LaunchOptions, LaunchPlan, MemorySettings, RemoteFile,
    DEFAULT_ASSET_BASE_URL,
};
use launcher_core::{
    CorePaths, Instance, InstanceStore, VersionInfo, VersionManifestV2, VersionResolver,
};
use launcher_java::{find_for, java_executable_for_home, probe, JavaInstallation};
use launcher_net::{
    DownloadOptions, DownloadTask, Downloader, HttpTransport, MetadataClient, Mirror,
    ProgressEvent, ProgressState, ReqwestTransport,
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
    mirror: Mirror,
    events: EventBus,
    transport: Arc<dyn HttpTransport>,
    download_options: DownloadOptions,
    registry: Arc<LaunchRegistry>,
}

impl AppService {
    /// 在数据根目录下加载账号仓库并准备网络层与 tokio 运行时。
    pub fn new(paths: CorePaths, mirror: Mirror) -> Result<Self> {
        paths.ensure()?;
        let accounts = AccountStore::load(paths.root().join("accounts.json"))?;
        runtime()?;

        Ok(Self {
            paths,
            accounts: Arc::new(Mutex::new(accounts)),
            mirror,
            events: EventBus::default(),
            transport: Arc::new(ReqwestTransport::new()),
            download_options: DownloadOptions::default(),
            registry: Arc::new(LaunchRegistry::default()),
        })
    }

    pub fn paths(&self) -> &CorePaths {
        &self.paths
    }

    pub fn mirror(&self) -> &Mirror {
        &self.mirror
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
            instance.save()?;
        }
        self.events.emit(AppEvent::InstancesChanged);
        Ok(instance)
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
        self.emit_stage(key, LaunchStage::Resolving, "解析版本元数据");
        let version_id = instance
            .minecraft_version()
            .ok_or_else(|| AppError::Launch("实例缺少 Minecraft 版本".to_string()))?
            .to_string();
        let version = self.resolve_version(&version_id).await?;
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
                    &self.mirror,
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
                let task =
                    DownloadTask::from_remote_file_with_mirror("asset-index", &file, &self.mirror);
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
                        &self.mirror,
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

        let downloader = Downloader::new(self.transport.clone(), self.download_options.clone());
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

    async fn resolve_version(&self, id: &str) -> Result<VersionInfo> {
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
        let resolved = VersionResolver::new(&source).resolve(id)?;
        Ok(resolved)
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
        let client = MetadataClient::with_mirror(self.transport.as_ref(), self.mirror.clone());
        let info = client.fetch_version(summary).await?;
        let bytes = serde_json::to_vec_pretty(&info)?;
        save_atomic(&path, &bytes)?;
        Ok(info)
    }

    async fn fetch_manifest(&self) -> Result<VersionManifestV2> {
        let cache = self.paths.meta_dir().join("version_manifest_v2.json");
        let client = MetadataClient::with_mirror(self.transport.as_ref(), self.mirror.clone());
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
