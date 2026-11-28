//! Forge / NeoForge 安装器执行层：下载 installer、解包数据、运行 Processor。
//!
//! 纯路径/参数解析在 launcher-core::installer；这里负责网络下载、zip 解包、
//! Java 子进程与事件日志。安装结果写入 versions/<id>/<id>.json，供启动链路
//! 通过 resolve_layered 直接加载。

use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use launcher_core::installer::{
    loader_profile_id, main_class_from_manifest, processor_classpath, resolve_data,
    resolve_processor_args, InstallerBundle, InstallerPaths,
};
use launcher_core::{CorePaths, Instance, ModLoaderKind, VersionInfo};
use launcher_net::{DownloadOptions, DownloadTask, Downloader, HttpTransport, Mirror};

use crate::error::{AppError, Result};
use crate::events::{AppEvent, EventBus};

/// 安装任务参数。
pub struct InstallerJob {
    pub paths: CorePaths,
    pub transport: Arc<dyn HttpTransport>,
    pub download_options: DownloadOptions,
    pub events: EventBus,
    pub instance_id: String,
    pub loader: ModLoaderKind,
    pub minecraft_version: String,
    pub loader_version: String,
    pub java: PathBuf,
    pub base_version: VersionInfo,
    pub mirror: Mirror,
}

/// 执行安装，返回安装后的版本 id。
pub async fn install_loader(job: &InstallerJob) -> Result<String> {
    let profile_id = loader_profile_id(job.loader, &job.minecraft_version, &job.loader_version)?;
    let version_dir = job.paths.versions_dir().join(&profile_id);
    let version_json_path = version_dir.join(format!("{profile_id}.json"));
    let marker = version_dir.join(".installed");
    if marker.is_file() && version_json_path.is_file() {
        emit(job, format!("{profile_id} 已安装，跳过重复安装"), 1, 1);
        return Ok(profile_id);
    }

    emit(job, format!("准备安装 {profile_id}"), 0, 1);
    let installer = download_installer(job, &profile_id).await?;
    let data_root = job
        .paths
        .root()
        .join("cache")
        .join("installer-data")
        .join(&profile_id);
    let bundle = extract_bundle(&installer, &data_root)?;
    launcher_core::installer::validate_bundle(&bundle)?;
    let actual_id = bundle.version.id.clone();
    if actual_id != profile_id {
        emit(
            job,
            format!("安装器元数据版本 id 为 {actual_id}，使用其实际 id"),
            0,
            1,
        );
    }

    let mc_jar = job
        .paths
        .versions_dir()
        .join(&job.minecraft_version)
        .join(format!("{}.jar", job.minecraft_version));
    ensure_vanilla_jar(job, &mc_jar).await?;

    download_profile_libraries(job, &bundle.profile.libraries).await?;

    let paths = InstallerPaths::new(
        job.paths.root(),
        &installer,
        &data_root,
        &mc_jar,
        &job.minecraft_version,
    );
    let data = resolve_data(&bundle.profile, "client", &paths)?;
    for value in data.values() {
        let path = Path::new(value);
        if path.is_absolute() {
            if let Some(parent) = path.parent() {
                tokio::fs::create_dir_all(parent).await.map_err(|error| {
                    AppError::Installer(format!(
                        "创建 Processor 输出目录失败 {}：{error}",
                        parent.display()
                    ))
                })?;
            }
        }
    }

    let processors: Vec<_> = bundle
        .profile
        .processors
        .iter()
        .filter(|processor| processor.runs_for("client"))
        .collect();
    let total = processors.len();
    emit(
        job,
        format!("Processor 管线：{total} 个任务（version {actual_id}）"),
        0,
        total,
    );

    for (index, processor) in processors.iter().enumerate() {
        let classpath = processor_classpath(processor, &paths.libraries)?;
        for entry in &classpath {
            if !entry.is_file() {
                return Err(AppError::Installer(format!(
                    "Processor 类路径缺少文件：{}",
                    entry.display()
                )));
            }
        }
        let main_class = processor_main_class(processor, &paths.libraries)?;
        let args = resolve_processor_args(processor, &data, "client", &paths)?;
        emit(
            job,
            format!(
                "[{}/{}] Running {} ({})",
                index + 1,
                total,
                processor_label(processor),
                main_class
            ),
            index,
            total,
        );
        emit_log(
            job,
            format!(
                "[Installer {}/{}] {}",
                index + 1,
                total,
                processor_label(processor)
            ),
        );

        let classpath_text = std::env::join_paths(&classpath).map_err(|error| {
            AppError::Installer(format!("Processor classpath 拼接失败：{error}"))
        })?;
        let output = tokio::process::Command::new(&job.java)
            .arg("-cp")
            .arg(&classpath_text)
            .arg(&main_class)
            .args(&args)
            .current_dir(job.paths.root())
            .output()
            .await
            .map_err(|error| {
                AppError::Installer(format!("启动 Processor {main_class} 失败：{error}"))
            })?;

        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        for line in stdout
            .lines()
            .filter(|line| !line.trim().is_empty())
            .take(80)
        {
            emit_log(job, format!("[{}] {line}", processor_label(processor)));
        }
        for line in stderr
            .lines()
            .filter(|line| !line.trim().is_empty())
            .take(80)
        {
            emit_log(job, format!("[{}] {line}", processor_label(processor)));
        }
        if !output.status.success() {
            let tail = stderr
                .lines()
                .chain(stdout.lines())
                .filter(|line| !line.trim().is_empty())
                .rev()
                .take(8)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join(" | ");
            return Err(AppError::Installer(format!(
                "Processor {} 退出码 {:?}：{tail}",
                main_class,
                output.status.code()
            )));
        }
        emit(
            job,
            format!(
                "[{}/{}] 完成 {}",
                index + 1,
                total,
                processor_label(processor)
            ),
            index + 1,
            total,
        );
    }

    if let Some(patched) = data.get("PATCHED") {
        if !Path::new(patched).is_file() {
            return Err(AppError::Installer(format!(
                "Processor 完成但未生成客户端补丁 JAR：{patched}"
            )));
        }
    }

    let actual_dir = job.paths.versions_dir().join(&actual_id);
    tokio::fs::create_dir_all(&actual_dir)
        .await
        .map_err(|error| AppError::Installer(format!("创建版本目录失败：{error}")))?;
    let bytes = serde_json::to_vec_pretty(&bundle.version)?;
    write_atomic(&actual_dir.join(format!("{actual_id}.json")), &bytes).await?;

    let profile_cache = job
        .paths
        .versions_dir()
        .join("loader-profiles")
        .join("forge-installer")
        .join(&job.minecraft_version)
        .join(format!("{}.json", job.loader_version));
    if let Some(parent) = profile_cache.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|error| AppError::Installer(format!("创建 Profile 缓存目录失败：{error}")))?;
    }
    write_atomic(&profile_cache, &bytes).await?;
    write_atomic(&actual_dir.join(".installed"), b"ok\n").await?;
    emit(job, format!("加载器安装完成：{actual_id}"), total, total);
    emit_log(job, format!("安装器完成：{actual_id}"));
    Ok(actual_id)
}

fn processor_label(processor: &launcher_core::installer::Processor) -> String {
    processor
        .jar
        .split(':')
        .nth(1)
        .filter(|value| !value.is_empty())
        .unwrap_or("Processor")
        .to_string()
}

fn emit(job: &InstallerJob, message: String, completed: usize, total: usize) {
    job.events.emit(AppEvent::LoaderInstallProgress {
        instance_id: job.instance_id.clone(),
        message: message.clone(),
        completed,
        total,
    });
    job.events.emit(AppEvent::Status(message));
}

fn emit_log(job: &InstallerJob, line: String) {
    job.events.emit(AppEvent::Log {
        instance_id: job.instance_id.clone(),
        level: crate::launch::LogLevel::Info,
        line,
    });
}

async fn download_installer(job: &InstallerJob, profile_id: &str) -> Result<PathBuf> {
    let url = installer_url(job.loader, &job.minecraft_version, &job.loader_version)?;
    let dir = job.paths.root().join("cache").join("installers");
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|error| AppError::Installer(format!("创建安装器缓存目录失败：{error}")))?;
    let file_name = url
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or("installer.jar");
    let destination = dir.join(file_name);
    if destination.is_file() {
        emit(
            job,
            format!("复用安装器缓存：{}", destination.display()),
            1,
            1,
        );
        return Ok(destination);
    }
    emit(job, format!("下载安装器：{url}"), 1, 1);
    let task = DownloadTask::new(format!("installer-{profile_id}"), url, destination.clone());
    let report = Downloader::new(job.transport.clone(), job.download_options.clone())
        .run(vec![task], None)
        .await;
    if !report.is_success() {
        let detail = report
            .failed
            .first()
            .map(|failure| failure.message.clone())
            .unwrap_or_else(|| "未知错误".to_string());
        return Err(AppError::Installer(format!("安装器下载失败：{detail}")));
    }
    Ok(destination)
}

fn installer_url(
    loader: ModLoaderKind,
    minecraft_version: &str,
    loader_version: &str,
) -> Result<String> {
    match loader {
        ModLoaderKind::NeoForge => Ok(format!(
            "https://maven.neoforged.net/releases/net/neoforged/neoforge/{loader_version}/neoforge-{loader_version}-installer.jar"
        )),
        ModLoaderKind::Forge => {
            let full = if loader_version.starts_with(minecraft_version) {
                loader_version.to_string()
            } else {
                format!("{minecraft_version}-{loader_version}")
            };
            Ok(format!(
                "https://maven.minecraftforge.net/net/minecraftforge/forge/{full}/forge-{full}-installer.jar"
            ))
        }
        other => Err(AppError::Installer(format!(
            "{} 不是 Forge 系加载器",
            other.display_name()
        ))),
    }
}

fn extract_bundle(installer: &Path, data_root: &Path) -> Result<InstallerBundle> {
    let file = std::fs::File::open(installer)
        .map_err(|error| AppError::Installer(format!("打开安装器失败：{error}")))?;
    let mut zip = zip::ZipArchive::new(file)
        .map_err(|error| AppError::Installer(format!("读取安装器 zip 失败：{error}")))?;
    let profile_bytes = read_zip_entry(&mut zip, "install_profile.json")?;
    let version_bytes = read_zip_entry(&mut zip, "version.json")?;
    let profile = serde_json::from_slice(&profile_bytes)
        .map_err(|error| AppError::Installer(format!("解析 install_profile.json 失败：{error}")))?;
    let version: VersionInfo = serde_json::from_slice(&version_bytes)
        .map_err(|error| AppError::Installer(format!("解析 version.json 失败：{error}")))?;
    let version_id = version.id.clone();

    for index in 0..zip.len() {
        let mut entry = zip
            .by_index(index)
            .map_err(|error| AppError::Installer(format!("读取安装器条目失败：{error}")))?;
        let Some(path) = entry.enclosed_name() else {
            continue;
        };
        let path = path.to_path_buf();
        let Some(relative) = path.strip_prefix("data").ok() else {
            continue;
        };
        if relative.as_os_str().is_empty()
            || relative
                .components()
                .any(|component| matches!(component, Component::ParentDir | Component::RootDir))
        {
            continue;
        }
        let destination = data_root.join(relative);
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| AppError::Installer(format!("创建安装器数据目录失败：{error}")))?;
        }
        let mut bytes = Vec::new();
        entry
            .read_to_end(&mut bytes)
            .map_err(|error| AppError::Installer(format!("读取安装器数据失败：{error}")))?;
        std::fs::write(&destination, bytes)
            .map_err(|error| AppError::Installer(format!("写入安装器数据失败：{error}")))?;
    }

    Ok(InstallerBundle {
        profile,
        version,
        version_id,
    })
}

fn read_zip_entry(zip: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Result<Vec<u8>> {
    let mut entry = zip
        .by_name(name)
        .map_err(|error| AppError::Installer(format!("安装器缺少 {name}：{error}")))?;
    let mut bytes = Vec::new();
    entry
        .read_to_end(&mut bytes)
        .map_err(|error| AppError::Installer(format!("读取 {name} 失败：{error}")))?;
    Ok(bytes)
}

async fn ensure_vanilla_jar(job: &InstallerJob, mc_jar: &Path) -> Result<()> {
    if mc_jar.is_file() {
        return Ok(());
    }
    let download = job
        .base_version
        .client_download()
        .ok_or_else(|| AppError::Installer("基础版本缺少客户端下载信息".to_string()))?;
    let Some(parent) = mc_jar.parent() else {
        return Err(AppError::Installer("客户端 JAR 路径无效".to_string()));
    };
    tokio::fs::create_dir_all(parent)
        .await
        .map_err(|error| AppError::Installer(format!("创建版本目录失败：{error}")))?;
    let mut task = DownloadTask::new(
        format!("client-{}", job.minecraft_version),
        download.url.clone(),
        mc_jar.to_path_buf(),
    );
    if let Some(sha1) = download.sha1.clone() {
        task = task.with_sha1(sha1);
    }
    if let Some(size) = download.size {
        task = task.with_size(size);
    }
    emit(job, "下载基础客户端 JAR".to_string(), 1, 1);
    let report = Downloader::new(job.transport.clone(), job.download_options.clone())
        .run(vec![task], None)
        .await;
    if !report.is_success() {
        let detail = report
            .failed
            .first()
            .map(|failure| failure.message.clone())
            .unwrap_or_else(|| "未知错误".to_string());
        return Err(AppError::Installer(format!(
            "基础客户端 JAR 下载失败：{detail}"
        )));
    }
    Ok(())
}

async fn download_profile_libraries(
    job: &InstallerJob,
    libraries: &[launcher_core::manifest::Library],
) -> Result<()> {
    let mut tasks = Vec::new();
    for library in libraries {
        let Some(artifact) = library.artifact() else {
            continue;
        };
        let path = artifact.path.as_str();
        if artifact.url.is_empty() || path.is_empty() {
            continue;
        }
        let destination = job.paths.libraries_dir().join(path);
        if let Some(parent) = destination.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|error| AppError::Installer(format!("创建库目录失败：{error}")))?;
        }
        let url = job.mirror.rewrite(&artifact.url);
        let mut task = DownloadTask::new(library.name.clone(), url, destination);
        if let Some(sha1) = artifact.sha1.clone() {
            task = task.with_sha1(sha1);
        }
        if let Some(size) = artifact.size {
            task = task.with_size(size);
        }
        tasks.push(task);
    }
    if tasks.is_empty() {
        return Ok(());
    }
    emit(
        job,
        format!("校验安装器依赖库：{} 个文件", tasks.len()),
        1,
        1,
    );
    let report = Downloader::new(job.transport.clone(), job.download_options.clone())
        .run(tasks, None)
        .await;
    if !report.is_success() {
        let detail = report
            .failed
            .iter()
            .take(4)
            .map(|failure| format!("{}：{}", failure.task_id, failure.message))
            .collect::<Vec<_>>()
            .join("；");
        return Err(AppError::Installer(format!(
            "安装器依赖库下载失败：{detail}"
        )));
    }
    Ok(())
}

fn processor_main_class(
    processor: &launcher_core::installer::Processor,
    libraries: &Path,
) -> Result<String> {
    let coordinate = launcher_core::manifest::MavenCoordinate::parse(&processor.jar)?;
    let jar = libraries.join(coordinate.path());
    let file = std::fs::File::open(&jar).map_err(|error| {
        AppError::Installer(format!(
            "打开 Processor JAR 失败 {}：{error}",
            jar.display()
        ))
    })?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|error| AppError::Installer(format!("读取 Processor JAR 失败：{error}")))?;
    let mut entry = archive
        .by_name("META-INF/MANIFEST.MF")
        .map_err(|error| AppError::Installer(format!("Processor 缺少 MANIFEST：{error}")))?;
    let mut manifest = String::new();
    entry
        .read_to_string(&mut manifest)
        .map_err(|error| AppError::Installer(format!("读取 Processor MANIFEST 失败：{error}")))?;
    main_class_from_manifest(&manifest).ok_or_else(|| {
        AppError::Installer(format!(
            "Processor {} 的 MANIFEST 缺少 Main-Class",
            processor.jar
        ))
    })
}

async fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let temp = path.with_extension(format!("tmp-{}", std::process::id()));
    tokio::fs::write(&temp, bytes)
        .await
        .map_err(|error| AppError::Installer(format!("写入临时文件失败：{error}")))?;
    tokio::fs::rename(&temp, path)
        .await
        .map_err(|error| AppError::Installer(format!("替换文件失败：{error}")))
}

/// 生成用于错误提示的安装器摘要。
pub fn describe_install(instance: &Instance) -> String {
    format!(
        "{} {} {}",
        instance.name(),
        instance.loader().display_name(),
        instance.loader_version().unwrap_or("未知")
    )
}
