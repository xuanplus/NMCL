//! Phase 4A 冒烟：通过 Fabric Meta 选择最新稳定版，创建 Fabric 实例并启动。
//!
//! 运行：
//!   $env:NMCL_DATA_ROOT='C:\nmcl\.p2-data'; cargo run -p launcher-app --example launch_fabric

use std::time::{Duration, Instant};

use launcher_app::{AppEvent, AppService};
use launcher_core::{CorePaths, Instance, ModLoaderKind};
use launcher_net::{LoaderFlavor, LoaderMetaClient, Mirror, ReqwestTransport};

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

    let transport = ReqwestTransport::new();
    let meta = LoaderMetaClient::new(&transport, Mirror::from_env());
    let versions = meta.versions(LoaderFlavor::Fabric, "1.21.4").await?;
    let loader = versions
        .iter()
        .find(|version| version.stable)
        .or_else(|| versions.first())
        .ok_or("没有 Fabric 版本")?
        .version
        .clone();
    println!("FABRIC loader={loader} total={}", versions.len());

    let service = AppService::new(paths.clone(), Mirror::from_env())?;
    let account = match service.active_account() {
        Some(account) => account,
        None => service.create_offline_account("Steve")?,
    };
    let instance_root = paths.instances_dir().join("Fabric 1.21.4");
    let instance = if Instance::is_valid(&instance_root) {
        Instance::open(&instance_root)?
    } else {
        service.create_modded_instance(
            "Fabric 1.21.4",
            "1.21.4",
            Some("Modpacks"),
            ModLoaderKind::Fabric,
            &loader,
        )?
    };
    println!(
        "FABRIC instance={} loader={:?} version={:?}",
        instance.name(),
        instance.loader(),
        instance.loader_version()
    );

    let mut events = service.subscribe();
    service.start_launch(instance, account.clone())?;
    let start = Instant::now();
    let mut running_at = None;
    let mut stopped = false;
    let mut exit_code = None;
    loop {
        match tokio::time::timeout(Duration::from_secs(1), events.recv()).await {
            Ok(Ok(event)) => match event {
                AppEvent::InstanceStateChanged { state, .. } => {
                    println!("FABRIC STATE {state:?}");
                    if matches!(state, launcher_app::InstanceState::Running { .. }) {
                        running_at = Some(Instant::now());
                    }
                }
                AppEvent::LaunchProgress {
                    message, current, ..
                } => {
                    println!("FABRIC PROGRESS {message} {current:?}");
                }
                AppEvent::Log { level, line, .. } => {
                    if line.contains("KnotClient")
                        || line.contains("Backend library")
                        || line.contains("Fabric")
                        || line.contains("ERROR")
                        || line.contains("WARN")
                    {
                        println!("FABRIC LOG [{}] {line}", level.label());
                    }
                }
                AppEvent::ProcessExited { code, .. } => {
                    exit_code = Some(code);
                    break;
                }
                AppEvent::Status(message) => println!("FABRIC STATUS {message}"),
                _ => {}
            },
            Ok(Err(error)) => println!("FABRIC event lag {error}"),
            Err(_) => {}
        }

        if let Some(running) = running_at {
            if !stopped && running.elapsed() > Duration::from_secs(20) {
                println!("FABRIC STEP: stopping");
                if let Err(error) = service.stop_instance(&launcher_app::instance_key(
                    &Instance::open(&instance_root)?,
                )) {
                    println!("FABRIC STOP ERROR {error}");
                }
                stopped = true;
            }
        }
        if start.elapsed() > Duration::from_secs(180) {
            println!("FABRIC TIMEOUT");
            break;
        }
    }
    println!("FABRIC DONE in {:?} exit={exit_code:?}", start.elapsed());
    Ok(())
}
