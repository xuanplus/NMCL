use std::time::Duration;

use launcher_app::{AppEvent, AppService};
use launcher_core::{read_index, CorePaths, Instance, InstanceStore};
use launcher_net::Mirror;

fn wait_for(
    events: &mut tokio::sync::broadcast::Receiver<AppEvent>,
    millis: u64,
) -> Option<AppEvent> {
    let deadline = std::time::Instant::now() + Duration::from_millis(millis);
    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return None;
        }
        match events.try_recv() {
            Ok(event) => return Some(event),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty) => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => return None,
        }
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::path::PathBuf::from(".p2-data");
    let service = AppService::new(CorePaths::new(&root), Mirror::from_env())?;
    let mut events = service.subscribe();
    let cache = root.join("cache").join("modpacks");
    let archive = std::fs::read_dir(&cache)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| path.extension().map(|ext| ext == "mrpack").unwrap_or(false))
        .ok_or("没有缓存的 mrpack")?;
    println!("CACHED {}", archive.display());
    service.import_modpack_file(archive, Some("Modpacks".to_string()));
    let installed = loop {
        match wait_for(&mut events, 180_000) {
            Some(AppEvent::ModpackStatus {
                message,
                completed,
                total,
            }) => {
                println!("STATUS [{completed}/{total}] {message}");
            }
            Some(AppEvent::ModpackInstalled { instance_id, name }) => {
                println!("INSTALLED {instance_id} {name}");
                break Some(instance_id);
            }
            Some(AppEvent::ModpackFailed { message }) => {
                return Err(format!("导入失败：{message}").into());
            }
            Some(_) => {}
            None => return Err("导入超时".into()),
        }
    };
    let id = installed.ok_or("未创建实例")?;
    let instance = Instance::open(service.paths().instances_dir().join(&id))?;
    let source_count: usize = std::fs::read(instance.minecraft_dir().join(".nmcl-modrinth.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|value| value.as_object().map(|object| object.len()))
        .unwrap_or(0);
    println!("SOURCES {source_count}");
    let output = root.join("exports").join("fabulously-v2.mrpack");
    let _ = std::fs::remove_file(&output);
    service.export_instance(instance, output.clone());
    loop {
        match wait_for(&mut events, 120_000) {
            Some(AppEvent::ModpackExportFinished { path }) => {
                println!("EXPORTED {}", path.display());
                break;
            }
            Some(AppEvent::ModpackFailed { message }) => {
                return Err(format!("导出失败：{message}").into());
            }
            Some(_) => {}
            None => return Err("导出超时".into()),
        }
    }
    let index = read_index(&output)?;
    println!(
        "INDEX name={} files={} deps={:?}",
        index.name,
        index.files.len(),
        index.dependencies
    );
    println!("INDEX loader={:?}", index.loader());
    assert!(index.files.len() >= 40, "导出的模组清单为空");
    assert!(index.files.iter().all(|file| file.sha1().is_some()));
    assert!(index.files.iter().all(|file| file.download_url().is_some()));
    assert!(index
        .files
        .iter()
        .all(|file| file.env.client.as_deref() != Some("unsupported")));
    println!("FIRST {:?}", index.files.first().map(|file| &file.path));
    let instances = InstanceStore::new(service.paths().instances_dir()).list()?;
    println!("INSTANCE_COUNT {}", instances.len());
    Ok(())
}
