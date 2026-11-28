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
    let instance = Instance::open(root.join("instances").join("Fabric 1.21.4"))?;
    println!(
        "INSTANCE {} {:?} {:?}",
        instance.name(),
        instance.loader(),
        instance.loader_version()
    );
    let mut events = service.subscribe();
    service.search_mods(instance, "sodium".to_string());
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            println!("TIMEOUT");
            break;
        }
        match tokio::time::timeout(remaining, events.recv()).await {
            Ok(Ok(event)) => match event {
                AppEvent::ModSearchLoaded { query, hits, .. } => {
                    println!("LOADED query={query} hits={}", hits.len());
                    for hit in hits.iter().take(5) {
                        println!("  {} {} {}", hit.project_id, hit.title, hit.downloads);
                    }
                    break;
                }
                AppEvent::ModSearchFailed { query, message, .. } => {
                    println!("FAILED query={query} message={message}");
                    break;
                }
                AppEvent::Status(message) => println!("STATUS {message}"),
                _ => {}
            },
            Ok(Err(error)) => println!("LAG {error}"),
            Err(_) => println!("RECV TIMEOUT"),
        }
    }
    Ok(())
}
