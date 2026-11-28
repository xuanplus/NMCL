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
    let local = service.local_mods(&instance)?;
    for item in &local {
        println!(
            "LOCAL {} {} {} {}",
            item.id,
            item.version,
            item.file_name,
            item.sha1.clone().unwrap_or_default()
        );
    }
    let mut events = service.subscribe();
    service.check_mod_updates(instance.clone());
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    let mut update = None;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            println!("TIMEOUT CHECK");
            break;
        }
        match tokio::time::timeout(remaining, events.recv()).await {
            Ok(Ok(AppEvent::ModUpdatesLoaded { updates, .. })) => {
                println!("UPDATES {}", updates.len());
                for item in &updates {
                    println!(
                        "UPDATE {} {} -> {} ({})",
                        item.name, item.current_version, item.latest_version, item.file_name
                    );
                }
                update = updates.into_iter().next();
                break;
            }
            Ok(Ok(AppEvent::ModUpdateFailed { message, .. })) => {
                println!("CHECK FAILED {message}");
                break;
            }
            Ok(Ok(AppEvent::Status(message))) => println!("STATUS {message}"),
            Ok(Ok(_)) => {}
            Ok(Err(error)) => println!("LAG {error}"),
            Err(_) => {}
        }
    }
    if let Some(update) = update {
        service.update_mod(instance.clone(), update);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                println!("TIMEOUT UPDATE");
                break;
            }
            match tokio::time::timeout(remaining, events.recv()).await {
                Ok(Ok(AppEvent::ModInstallFinished { message, .. })) => {
                    println!("UPDATED {message}");
                    break;
                }
                Ok(Ok(AppEvent::ModUpdateFailed { message, .. })) => {
                    println!("UPDATE FAILED {message}");
                    break;
                }
                Ok(Ok(AppEvent::Status(message))) => println!("STATUS {message}"),
                Ok(Ok(_)) => {}
                Ok(Err(error)) => println!("LAG {error}"),
                Err(_) => {}
            }
        }
    }
    for item in service.local_mods(&Instance::open(
        root.join("instances").join("NeoForge 1.21.4"),
    )?)? {
        println!("FINAL {} {} {}", item.id, item.version, item.file_name);
    }
    Ok(())
}
