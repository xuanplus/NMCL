use std::time::Duration;

use launcher_app::{AppEvent, AppService};
use launcher_core::{CorePaths, Instance};
use launcher_net::Mirror;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::var_os("NMCL_DATA_ROOT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(".p2-data"));
    let service = AppService::new(CorePaths::new(&root), Mirror::from_env())?;
    let instance = Instance::open(root.join("instances").join("NeoForge 1.21.4"))?;
    println!("INSTANCE {} {:?}", instance.name(), instance.loader());
    let mut events = service.subscribe();
    service.install_mod(instance, "u6dRKJwZ".to_string());
    let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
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
                    println!("FINISHED {installed} {skipped} {failed} {message}");
                    break;
                }
                AppEvent::ModInstallStatus { message, .. } => println!("STATUS {message}"),
                _ => {}
            },
            Ok(Err(error)) => println!("LAG {error}"),
            Err(_) => println!("RECV TIMEOUT"),
        }
    }
    let mods = service.local_mods(&Instance::open(
        root.join("instances").join("NeoForge 1.21.4"),
    )?)?;
    for item in mods {
        println!("MOD {} {} {}", item.id, item.name, item.version);
    }
    Ok(())
}
