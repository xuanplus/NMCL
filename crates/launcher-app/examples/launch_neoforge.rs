use std::time::{Duration, Instant};

use launcher_app::{AppEvent, AppService};
use launcher_core::{CorePaths, Instance, ModLoaderKind};
use launcher_net::{LoaderFlavor, LoaderMetaClient, Mirror, ReqwestTransport};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::var_os("NMCL_DATA_ROOT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(".p2-data"));
    let transport = ReqwestTransport::new();
    let meta = LoaderMetaClient::new(&transport, Mirror::from_env());
    let versions = meta.versions(LoaderFlavor::NeoForge, "1.21.4").await?;
    let loader = versions
        .iter()
        .find(|version| version.stable)
        .or_else(|| versions.first())
        .ok_or("没有 NeoForge 版本")?
        .version
        .clone();
    println!("NEO loader={loader} total={}", versions.len());

    let service = AppService::new(CorePaths::new(&root), Mirror::from_env())?;
    let account = match service.active_account() {
        Some(account) => account,
        None => service.create_offline_account("Steve")?,
    };
    let instance_root = root.join("instances").join("NeoForge 1.21.4");
    let instance = if Instance::is_valid(&instance_root) {
        Instance::open(&instance_root)?
    } else {
        service.create_modded_instance(
            "NeoForge 1.21.4",
            "1.21.4",
            Some("Modpacks"),
            ModLoaderKind::NeoForge,
            &loader,
        )?
    };
    println!(
        "INSTANCE {} {:?} {:?}",
        instance.name(),
        instance.loader(),
        instance.loader_version()
    );

    let mut events = service.subscribe();
    service.start_launch(instance, account)?;
    let start = Instant::now();
    let mut running_at = None;
    let mut stopped = false;
    loop {
        match tokio::time::timeout(Duration::from_secs(1), events.recv()).await {
            Ok(Ok(event)) => match event {
                AppEvent::InstanceStateChanged { state, .. } => {
                    println!("STATE {state:?}");
                    if matches!(state, launcher_app::InstanceState::Running { .. }) {
                        running_at = Some(Instant::now());
                    }
                }
                AppEvent::LoaderInstallProgress {
                    message,
                    completed,
                    total,
                    ..
                } => {
                    println!("INSTALL [{completed}/{total}] {message}");
                }
                AppEvent::Log { line, .. } => {
                    if line.contains("Processor")
                        || line.contains("安装器")
                        || line.contains("Processor")
                        || line.contains("BinaryPatcher")
                        || line.contains("ERROR")
                        || line.contains("Exception")
                    {
                        println!("LOG {line}");
                    }
                }
                AppEvent::Status(message) => println!("STATUS {message}"),
                AppEvent::ProcessExited { code, .. } => {
                    println!("EXIT {code:?}");
                    break;
                }
                _ => {}
            },
            Ok(Err(error)) => println!("LAG {error}"),
            Err(_) => {}
        }
        if let Some(running) = running_at {
            if !stopped && running.elapsed() > Duration::from_secs(90) {
                println!("STOP");
                let current = Instance::open(&instance_root)?;
                let _ = service.stop_instance(&launcher_app::instance_key(&current));
                stopped = true;
            }
        }
        if start.elapsed() > Duration::from_secs(300) {
            println!("TIMEOUT");
            break;
        }
    }
    println!("DONE {:?}", start.elapsed());
    Ok(())
}
