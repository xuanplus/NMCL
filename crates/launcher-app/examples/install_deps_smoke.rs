use std::time::Duration;

use launcher_app::{AppEvent, AppService};
use launcher_core::{CorePaths, Instance, ModLoaderKind};
use launcher_net::Mirror;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::var_os("NMCL_DATA_ROOT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(".p2-data"));
    let service = AppService::new(CorePaths::new(&root), Mirror::from_env())?;
    let name = "Fabric Deps Phase4A";
    let instance_root = root.join("instances").join(name);
    let instance = if Instance::is_valid(&instance_root) {
        Instance::open(&instance_root)?
    } else {
        service.create_modded_instance(
            name,
            "1.21.4",
            Some("Modpacks"),
            ModLoaderKind::Fabric,
            "0.20.1",
        )?
    };
    let mods_dir = instance.mods_dir();
    std::fs::create_dir_all(&mods_dir)?;
    println!("INSTANCE {} mods={}", instance.name(), mods_dir.display());

    let mut events = service.subscribe();
    service.install_mod(instance, "PtjYWJkn".to_string());
    let deadline = tokio::time::Instant::now() + Duration::from_secs(90);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            println!("TIMEOUT");
            break;
        }
        match tokio::time::timeout(remaining, events.recv()).await {
            Ok(Ok(event)) => match event {
                AppEvent::ModInstallFinished {
                    installed,
                    skipped,
                    failed,
                    message,
                    ..
                } => {
                    println!("FINISHED installed={installed} skipped={skipped} failed={failed} message={message}");
                    break;
                }
                AppEvent::ModInstallStatus { message, .. } => println!("STATUS {message}"),
                AppEvent::ModsChanged { .. } => println!("MODS_CHANGED"),
                _ => {}
            },
            Ok(Err(error)) => println!("LAG {error}"),
            Err(_) => println!("RECV TIMEOUT"),
        }
    }
    if let Ok(entries) = std::fs::read_dir(&mods_dir) {
        for entry in entries.flatten() {
            println!("FILE {}", entry.file_name().to_string_lossy());
        }
    }
    Ok(())
}
