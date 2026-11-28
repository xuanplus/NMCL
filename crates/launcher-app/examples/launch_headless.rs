//! Phase 3B 冒烟：不经过 UI，直接调用 AppService 拉起 1.21.4，等待后终止。
//!
//! 运行：
//!   $env:NMCL_DATA_ROOT='C:\nmcl\.p2-data'; cargo run -p launcher-app --example launch_headless

use std::time::{Duration, Instant};

use launcher_app::{AppEvent, AppService, LogLevel};
use launcher_core::{CorePaths, Instance};
use launcher_net::Mirror;

fn data_root() -> std::path::PathBuf {
    std::env::var_os("NMCL_DATA_ROOT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("p2-data"))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = data_root();
    let paths = CorePaths::new(&root);
    paths.ensure()?;
    let service = AppService::new(paths.clone(), Mirror::from_env())?;

    let account = match service.active_account() {
        Some(account) => account,
        None => service.create_offline_account("Steve")?,
    };

    let instance = Instance::open(paths.instances_dir().join("1.21.4"))?;
    println!(
        "HEADLESS instance={} version={:?}",
        instance.name(),
        instance.minecraft_version()
    );

    let mut events = service.subscribe();
    let start = Instant::now();
    service.start_launch(instance, account.clone())?;
    println!(
        "HEADLESS account={} uuid={}",
        account.username, account.uuid
    );

    let mut launched_at: Option<Instant> = None;
    let mut stopped = false;
    let deadline = Instant::now() + Duration::from_secs(180);
    let mut exit_code = None;

    loop {
        match tokio::time::timeout(Duration::from_secs(1), events.recv()).await {
            Ok(Ok(event)) => match event {
                AppEvent::InstanceStateChanged { state, .. } => {
                    println!("HEADLESS STATE {state:?}");
                    if matches!(state, launcher_app::InstanceState::Running { .. }) {
                        launched_at = Some(Instant::now());
                    }
                }
                AppEvent::LaunchProgress {
                    stage,
                    message,
                    current,
                    completed,
                    total,
                    ..
                } => {
                    println!(
                        "HEADLESS PROGRESS stage={stage:?} {message} {completed}/{total} current={current:?}"
                    );
                }
                AppEvent::Log { level, line, .. } => {
                    if level >= LogLevel::Warn {
                        println!("HEADLESS LOG [{}] {line}", level.label());
                    }
                    if line.contains("Backend library") || line.contains("Sound engine started") {
                        println!("HEADLESS READY: {line}");
                    }
                }
                AppEvent::ProcessExited { code, .. } => {
                    println!("HEADLESS EXIT code={code:?}");
                    exit_code = Some(code);
                    break;
                }
                AppEvent::Status(message) => println!("HEADLESS STATUS {message}"),
                _ => {}
            },
            Ok(Err(error)) => println!("HEADLESS event lag: {error}"),
            Err(_) => {}
        }

        if let Some(launched) = launched_at {
            if !stopped && launched.elapsed() > Duration::from_secs(15) {
                println!("HEADLESS STEP: stopping process after 15s");
                if let Err(error) = service.stop_instance("1.21.4") {
                    println!("HEADLESS STOP ERROR: {error}");
                }
                stopped = true;
            }
        }
        if Instant::now() > deadline {
            println!("HEADLESS TIMEOUT");
            break;
        }
    }

    println!("HEADLESS DONE in {:?} exit={exit_code:?}", start.elapsed());
    Ok(())
}
