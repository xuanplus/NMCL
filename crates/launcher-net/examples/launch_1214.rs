//! 端到端验证：真实下载并拉起原版 1.21.4（离线账号）。
//!
//! 运行：
//!   NMCL_DATA_ROOT=C:\nmcl\.p2-data cargo run -p launcher-net --example launch_1214
//!
//! 流程：Mojang 清单 -> 版本 JSON -> Java 探测 -> LaunchPlan -> 下载库/客户端/资源索引
//! -> natives 解压 -> 下载资源对象 -> 启动游戏 -> 等待主菜单日志标记。

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use launcher_core::assets::AssetIndexFile;
use launcher_core::launch::{
    asset_object_downloads, AuthInfo, LaunchOptions, LaunchPlan, MemorySettings,
    DEFAULT_ASSET_BASE_URL,
};
use launcher_core::{CorePaths, Instance, VersionResolver};
use launcher_java::{find_for, JavaInstallation};
use launcher_net::{
    DownloadOptions, DownloadReport, DownloadTask, Downloader, MetadataClient, Mirror,
    ProgressEvent, ProgressState, ReqwestTransport,
};
use tokio::sync::mpsc;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

fn data_root() -> PathBuf {
    if let Some(root) = std::env::var_os("NMCL_DATA_ROOT") {
        return PathBuf::from(root);
    }
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("p2-data")
}

fn describe_report(label: &str, report: &DownloadReport) {
    println!(
        "P2 {label}: completed={} skipped={} failed={} bytes={}",
        report.completed,
        report.skipped,
        report.failed.len(),
        report.bytes
    );
    for failure in &report.failed {
        eprintln!(
            "P2 {label} FAILED: {} {} {}",
            failure.task_id, failure.url, failure.message
        );
    }
}

async fn run_with_progress(
    downloader: &Downloader,
    tasks: Vec<DownloadTask>,
    label: &str,
) -> DownloadReport {
    println!("P2 {label}: queued {} tasks", tasks.len());
    let (sender, mut receiver) = mpsc::channel::<ProgressEvent>(8192);
    let label_owned = label.to_string();

    let monitor = tokio::spawn(async move {
        let mut window = std::time::Instant::now();
        let mut completed = 0u64;
        let mut skipped = 0u64;
        while let Some(event) = receiver.recv().await {
            match event.state {
                ProgressState::Completed => completed += 1,
                ProgressState::Skipped => skipped += 1,
                _ => {}
            }
            if window.elapsed() >= Duration::from_secs(5) {
                println!("P2 {label_owned} progress: completed={completed} skipped={skipped}");
                window = std::time::Instant::now();
            }
        }
        println!("P2 {label_owned} progress done: completed={completed} skipped={skipped}");
    });

    let report = downloader.run(tasks, Some(sender)).await;
    let _ = monitor.await;
    report
}

fn tail(path: &Path, lines: usize) -> Vec<String> {
    let mut text = String::new();
    if let Ok(mut file) = std::fs::File::open(path) {
        let _ = file.read_to_string(&mut text);
    }
    let all: Vec<&str> = text.lines().collect();
    let start = all.len().saturating_sub(lines);
    all[start..].iter().map(|line| line.to_string()).collect()
}

#[tokio::main]
async fn main() -> Result<(), BoxError> {
    let root = data_root();
    println!("P2 DATA ROOT: {}", root.display());
    let paths = CorePaths::new(&root);
    paths.ensure()?;

    let mirror = Mirror::from_env();
    println!("P2 mirror: {:?} ({})", mirror, mirror.label());

    let transport = Arc::new(ReqwestTransport::new());
    let client = MetadataClient::with_mirror(transport.as_ref(), mirror.clone());

    println!("P2 STEP: fetching manifest");
    let manifest = client.fetch_manifest().await?;
    println!("P2 manifest latest release: {}", manifest.latest.release);
    let version = client.fetch_version_by_id(&manifest, "1.21.4").await?;
    println!(
        "P2 version: id={} java={:?} libraries={}",
        version.id,
        version.required_java_major(),
        version.libraries.len()
    );

    let mut source = HashMap::new();
    source.insert(version.id.clone(), version.clone());
    let resolved = VersionResolver::new(&source).resolve(&version.id)?;
    println!(
        "P2 resolved: id={} mainClass={}",
        resolved.id, resolved.main_class
    );

    let instance_root = paths.instances_dir().join("1.21.4");
    let instance = if instance_root.join("instance.cfg").is_file() {
        Instance::open(&instance_root)?
    } else {
        Instance::create(&paths.instances_dir(), "1.21.4", "1.21.4")?
    };
    println!("P2 instance: {}", instance.root().display());

    let required = resolved.required_java_major().unwrap_or(21);
    let java: JavaInstallation = find_for(required)?;
    println!(
        "P2 java: version={} major={} source={:?} exe={}",
        java.version,
        java.major,
        java.source,
        java.executable.display()
    );

    let options = LaunchOptions::new(
        AuthInfo::new("Player", "00000000000000000000000000000001", "0", "legacy"),
        java.launch_executable(),
    )
    .with_java_major(java.major)
    .with_memory(Some(MemorySettings {
        min_mb: 1024,
        max_mb: 2048,
    }))
    .with_game_args(vec![
        "--width".to_string(),
        "1280".to_string(),
        "--height".to_string(),
        "720".to_string(),
    ]);

    let plan = LaunchPlan::build(&instance, &paths, &resolved, &options)?;
    println!(
        "P2 plan: classpath={} downloads={} natives={}",
        plan.classpath.len(),
        plan.downloads.len(),
        plan.natives.len()
    );
    println!("P2 command: {}", plan.command.display());
    if let Some(index) = &plan.asset_index {
        println!("P2 asset index: {} -> {}", index.id, index.path.display());
    }

    let downloader = Downloader::new(
        transport.clone(),
        DownloadOptions {
            concurrency: 16,
            retries: 3,
            retry_backoff: Duration::from_millis(500),
            report_every_bytes: 2 * 1024 * 1024,
            request_timeout: Duration::from_secs(120),
        },
    );

    println!("P2 STEP: downloading libraries and client");
    let tasks: Vec<DownloadTask> = plan
        .downloads
        .iter()
        .enumerate()
        .map(|(index, file)| {
            DownloadTask::from_remote_file_with_mirror(format!("lib-{index}"), file, &mirror)
        })
        .collect();
    let report = run_with_progress(&downloader, tasks, "libraries").await;
    describe_report("libraries", &report);
    if !report.is_success() {
        return Err("库或客户端下载失败".into());
    }

    println!("P2 STEP: extracting natives");
    let extraction = plan.extract_natives()?;
    println!(
        "P2 natives: extracted={} reused={} warnings={:?}",
        extraction.extracted, extraction.reused, extraction.warnings
    );

    println!("P2 STEP: downloading assets");
    let index = plan.asset_index.as_ref().ok_or("缺少资源索引")?;
    let index_json = std::fs::read_to_string(&index.path)?;
    let asset_index: AssetIndexFile = serde_json::from_str(&index_json)?;
    println!(
        "P2 assets: {} objects, {} bytes",
        asset_index.len(),
        asset_index.total_size()
    );
    let asset_tasks =
        asset_object_downloads(&asset_index, &paths.assets_dir(), DEFAULT_ASSET_BASE_URL)?;
    let tasks: Vec<DownloadTask> = asset_tasks
        .iter()
        .enumerate()
        .map(|(index, file)| {
            DownloadTask::from_remote_file_with_mirror(format!("asset-{index}"), file, &mirror)
        })
        .collect();
    let report = run_with_progress(&downloader, tasks, "assets").await;
    describe_report("assets", &report);
    if !report.is_success() {
        return Err("资源对象下载失败".into());
    }

    println!("P2 STEP: launching");
    let log_path = paths.logs_dir().join("game-1.21.4.log");
    let stdout_file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&log_path)?;
    let stderr_file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)?;

    let mut command = Command::new(&plan.command.program);
    command
        .args(&plan.command.args)
        .current_dir(&plan.command.working_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout_file))
        .stderr(Stdio::from(stderr_file));

    let mut child = command.spawn()?;
    println!("P2 LAUNCHED: pid={}", child.id());

    let mut ready = false;
    let mut exited = None;
    for _ in 0..90 {
        if let Some(status) = child.try_wait()? {
            exited = Some(status);
            break;
        }

        if let Ok(text) = std::fs::read_to_string(&log_path) {
            let narrator = text.contains("Narrator library");
            let title = text.contains("Sound engine started") && text.contains("Created:");
            if narrator || title {
                ready = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }

    if let Some(status) = exited {
        println!("P2 EXITED: {status}");
    } else if ready {
        tokio::time::sleep(Duration::from_secs(8)).await;
        println!("P2 READY: true");
    } else {
        println!("P2 READY: false (timeout)");
    }

    println!("P2 LOG: {}", log_path.display());
    for line in tail(&log_path, 40) {
        println!("P2 TAIL: {line}");
    }

    Ok(())
}
