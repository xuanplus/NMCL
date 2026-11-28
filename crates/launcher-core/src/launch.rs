//! 启动计划构建：classpath、natives、参数替换与下载清单。
//!
//! 设计要点：
//! - classpath 用 std::env::join_paths 拼接，自动处理 Windows 的 ; 与 Unix 的 :；
//! - 库按 groupId:artifactId(:classifier) 去重，加载器覆盖原版；
//! - natives 解压到实例隔离目录，用指纹标记复用，清理/覆盖时容忍 Windows 文件锁；
//! - 资源索引对象按 assets/objects/<前两位>/<完整哈希> 推导下载任务。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::assets::{asset_object_path, AssetIndexFile};
use crate::error::{CoreError, Result};
use crate::instance::{Instance, InstanceConfig};
use crate::manifest::{Artifact, Library, MavenCoordinate, VersionInfo};
use crate::paths::CorePaths;
use crate::rules::OsEnvironment;

/// 启动器品牌名，写入 -Dminecraft.launcher.brand。
pub const LAUNCHER_NAME: &str = "nmcl";
/// 启动器版本，写入 -Dminecraft.launcher.version。
pub const LAUNCHER_VERSION: &str = env!("CARGO_PKG_VERSION");
/// 资源对象下载的默认基地址。
pub const DEFAULT_ASSET_BASE_URL: &str = "https://resources.download.minecraft.net";
/// 实例内 natives 目录名。
pub const NATIVES_DIR_NAME: &str = "natives";
/// 记录 natives 解压结果的指纹文件名。
pub const NATIVES_MARKER: &str = ".nmcl-natives";
/// 日志配置文件目录（相对 assets 根）。
pub const LOG_CONFIGS_DIR: &str = "log_configs";

/// 认证与玩家信息，用于替换启动参数占位符。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthInfo {
    pub player_name: String,
    pub uuid: String,
    pub access_token: String,
    /// msa / legacy / offline
    pub user_type: String,
    pub xuid: Option<String>,
    pub client_id: Option<String>,
}

impl AuthInfo {
    pub fn new(
        player_name: impl Into<String>,
        uuid: impl Into<String>,
        access_token: impl Into<String>,
        user_type: impl Into<String>,
    ) -> Self {
        Self {
            player_name: player_name.into(),
            uuid: uuid.into(),
            access_token: access_token.into(),
            user_type: user_type.into(),
            xuid: None,
            client_id: None,
        }
    }

    /// 离线账号占位值；UUID 由 launcher-auth 生成后传入。
    pub fn offline(player_name: impl Into<String>, uuid: impl Into<String>) -> Self {
        Self::new(player_name, uuid, "0", "legacy")
    }
}

/// 内存设置（MB）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemorySettings {
    pub min_mb: u32,
    pub max_mb: u32,
}

impl MemorySettings {
    pub fn new(min_mb: u32, max_mb: u32) -> Result<Self> {
        if min_mb == 0 || max_mb == 0 || min_mb > max_mb {
            return Err(CoreError::invalid_config(
                "launch.memory",
                "内存设置非法：需要 0 < min <= max",
            ));
        }
        Ok(Self { min_mb, max_mb })
    }

    /// 按实例配置决定是否覆盖内存；未开启覆盖时返回 None。
    pub fn from_instance_config(config: &InstanceConfig) -> Option<Self> {
        if !config.override_memory {
            return None;
        }
        Self::new(config.min_mem_alloc_mb, config.max_mem_alloc_mb).ok()
    }
}

/// 构建启动计划的输入。
#[derive(Debug, Clone)]
pub struct LaunchOptions {
    pub auth: AuthInfo,
    pub java_executable: PathBuf,
    pub java_major: u32,
    pub memory: Option<MemorySettings>,
    pub jvm_args: Vec<String>,
    pub game_args: Vec<String>,
    pub resolution: Option<(u32, u32)>,
    pub environment: OsEnvironment,
    pub natives_dir: Option<PathBuf>,
    pub asset_base_url: String,
}

impl LaunchOptions {
    pub fn new(auth: AuthInfo, java_executable: impl Into<PathBuf>) -> Self {
        Self {
            auth,
            java_executable: java_executable.into(),
            java_major: 0,
            memory: None,
            jvm_args: Vec::new(),
            game_args: Vec::new(),
            resolution: None,
            environment: OsEnvironment::current(),
            natives_dir: None,
            asset_base_url: DEFAULT_ASSET_BASE_URL.to_string(),
        }
    }

    pub fn with_java_major(mut self, java_major: u32) -> Self {
        self.java_major = java_major;
        self
    }

    pub fn with_memory(mut self, memory: Option<MemorySettings>) -> Self {
        self.memory = memory;
        self
    }

    pub fn with_jvm_args(mut self, args: Vec<String>) -> Self {
        self.jvm_args = args;
        self
    }

    pub fn with_game_args(mut self, args: Vec<String>) -> Self {
        self.game_args = args;
        self
    }

    pub fn with_resolution(mut self, width: u32, height: u32) -> Self {
        self.resolution = Some((width, height));
        self
    }

    pub fn with_environment(mut self, environment: OsEnvironment) -> Self {
        self.environment = environment;
        self
    }
}

/// 一条待执行的命令行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchCommand {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub working_dir: PathBuf,
}

impl LaunchCommand {
    /// 用于日志展示的命令行（简单引用含空格的参数）。
    pub fn display(&self) -> String {
        let mut parts = Vec::with_capacity(self.args.len() + 1);
        parts.push(quote_argument(&self.program.to_string_lossy()));
        parts.extend(self.args.iter().map(|argument| quote_argument(argument)));
        parts.join(" ")
    }
}

fn quote_argument(argument: &str) -> String {
    if argument.is_empty() || argument.chars().any(char::is_whitespace) {
        format!("\"{}\"", argument.replace('"', "\\\""))
    } else {
        argument.to_string()
    }
}

/// 一个需要下载到本地的文件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteFile {
    pub url: String,
    pub destination: PathBuf,
    pub sha1: Option<String>,
    pub size: Option<u64>,
}

/// 一个需要解压的 natives 归档。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeLibrary {
    pub archive: PathBuf,
    pub destination: PathBuf,
    pub excludes: Vec<String>,
    pub url: Option<String>,
    pub sha1: Option<String>,
}

/// 资源索引文件的位置与校验信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetIndexLocation {
    pub id: String,
    pub path: PathBuf,
    pub url: String,
    pub sha1: Option<String>,
    pub size: Option<u64>,
}

/// natives 解压结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NativesExtraction {
    pub extracted: usize,
    pub reused: bool,
    pub warnings: Vec<String>,
}

/// 单个归档的解压结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArchiveExtraction {
    pub extracted: usize,
    pub skipped_locked: Vec<PathBuf>,
}

/// 一次完整启动所需的全部信息。
#[derive(Debug, Clone)]
pub struct LaunchPlan {
    pub command: LaunchCommand,
    pub classpath: Vec<PathBuf>,
    pub natives: Vec<NativeLibrary>,
    pub downloads: Vec<RemoteFile>,
    pub asset_index: Option<AssetIndexLocation>,
    pub java_major: u32,
    pub main_class: String,
}

impl LaunchPlan {
    /// 构建启动计划；resolve 阶段应已合并 inheritsFrom 链。
    pub fn build(
        instance: &Instance,
        paths: &CorePaths,
        version: &VersionInfo,
        options: &LaunchOptions,
    ) -> Result<Self> {
        let environment = &options.environment;
        let version_id = if version.id.trim().is_empty() {
            instance
                .minecraft_version()
                .unwrap_or("unknown")
                .to_string()
        } else {
            version.id.clone()
        };

        if version.main_class.trim().is_empty() {
            return Err(CoreError::invalid_metadata(format!(
                "版本 {version_id} 缺少 mainClass"
            )));
        }

        let game_dir = instance.minecraft_dir();
        let libraries_root = paths.libraries_dir();
        let assets_root = paths.assets_dir();
        let versions_root = paths.versions_dir();
        let natives_dir = options
            .natives_dir
            .clone()
            .unwrap_or_else(|| game_dir.join(NATIVES_DIR_NAME));

        let mut downloads: Vec<RemoteFile> = Vec::new();
        let mut download_seen: HashSet<PathBuf> = HashSet::new();
        let mut classpath: Vec<PathBuf> = Vec::new();
        let mut classpath_paths: HashSet<PathBuf> = HashSet::new();
        let mut classpath_keys: HashSet<String> = HashSet::new();
        let mut natives: Vec<NativeLibrary> = Vec::new();

        for library in &version.libraries {
            if !library.is_allowed(environment) {
                continue;
            }

            let coordinate = library.coordinate().ok();
            let mut native_only = false;

            // 老式写法：natives 映射 + classifiers
            if let Some(classifier) = library.native_classifier(environment) {
                if let Some(resolved) = resolve_library_file(
                    library,
                    Some(&classifier),
                    coordinate.as_ref(),
                    &libraries_root,
                ) {
                    if let Some(url) = &resolved.url {
                        push_download(
                            &mut downloads,
                            &mut download_seen,
                            RemoteFile {
                                url: url.clone(),
                                destination: resolved.path.clone(),
                                sha1: resolved.sha1.clone(),
                                size: resolved.size,
                            },
                        );
                    }
                    natives.push(NativeLibrary {
                        archive: resolved.path,
                        destination: natives_dir.clone(),
                        excludes: library
                            .extract
                            .as_ref()
                            .map(|extract| extract.exclude.clone())
                            .unwrap_or_default(),
                        url: resolved.url,
                        sha1: resolved.sha1,
                    });
                }
            // 现代写法：name 自带 natives 分类器，downloads.artifact 就是原生包
            } else if library.is_native_classifier_library() {
                let classifier = coordinate
                    .as_ref()
                    .and_then(|coordinate| coordinate.classifier.clone());
                let classifier_argument = if library.artifact().is_some() {
                    None
                } else {
                    classifier.as_deref()
                };
                if let Some(resolved) = resolve_library_file(
                    library,
                    classifier_argument,
                    coordinate.as_ref(),
                    &libraries_root,
                ) {
                    if let Some(url) = &resolved.url {
                        push_download(
                            &mut downloads,
                            &mut download_seen,
                            RemoteFile {
                                url: url.clone(),
                                destination: resolved.path.clone(),
                                sha1: resolved.sha1.clone(),
                                size: resolved.size,
                            },
                        );
                    }
                    natives.push(NativeLibrary {
                        archive: resolved.path,
                        destination: natives_dir.clone(),
                        excludes: library
                            .extract
                            .as_ref()
                            .map(|extract| extract.exclude.clone())
                            .unwrap_or_default(),
                        url: resolved.url,
                        sha1: resolved.sha1,
                    });
                }
                native_only = true;
            }

            if native_only || library.is_native_only() {
                continue;
            }

            if let Some(resolved) =
                resolve_library_file(library, None, coordinate.as_ref(), &libraries_root)
            {
                if let Some(url) = &resolved.url {
                    push_download(
                        &mut downloads,
                        &mut download_seen,
                        RemoteFile {
                            url: url.clone(),
                            destination: resolved.path.clone(),
                            sha1: resolved.sha1.clone(),
                            size: resolved.size,
                        },
                    );
                }

                if classpath_keys.insert(library.conflict_key())
                    && classpath_paths.insert(resolved.path.clone())
                {
                    classpath.push(resolved.path);
                }
            }
        }

        let client_jar = versions_root
            .join(&version_id)
            .join(format!("{version_id}.jar"));
        if let Some(client) = &version.downloads.client {
            if !client.url.is_empty() {
                push_download(
                    &mut downloads,
                    &mut download_seen,
                    RemoteFile {
                        url: client.url.clone(),
                        destination: client_jar.clone(),
                        sha1: client.sha1.clone(),
                        size: client.size,
                    },
                );
            }
        }
        if classpath_paths.insert(client_jar.clone()) {
            classpath.push(client_jar);
        }

        let asset_index = version.asset_index.as_ref().map(|index| {
            let path = crate::assets::assets_index_path(&assets_root, &index.id);
            AssetIndexLocation {
                id: index.id.clone(),
                path: path.clone(),
                url: index.url.clone(),
                sha1: index.sha1.clone(),
                size: index.size,
            }
        });
        if let Some(index) = &asset_index {
            if !index.url.is_empty() {
                push_download(
                    &mut downloads,
                    &mut download_seen,
                    RemoteFile {
                        url: index.url.clone(),
                        destination: index.path.clone(),
                        sha1: index.sha1.clone(),
                        size: index.size,
                    },
                );
            }
        }

        let mut log_argument = None;
        if let Some(logging) = &version.logging {
            if let Some(client) = &logging.client {
                let raw_name = client
                    .file
                    .path
                    .clone()
                    .or_else(|| client.file.id.clone())
                    .unwrap_or_else(|| "client-log4j.xml".to_string());
                let file_name = Path::new(&raw_name)
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or(raw_name);
                let path = assets_root.join(LOG_CONFIGS_DIR).join(&file_name);
                if !client.file.url.is_empty() {
                    push_download(
                        &mut downloads,
                        &mut download_seen,
                        RemoteFile {
                            url: client.file.url.clone(),
                            destination: path.clone(),
                            sha1: client.file.sha1.clone(),
                            size: client.file.size,
                        },
                    );
                }
                log_argument = Some((path, client.argument.clone()));
            }
        }

        let classpath_text = join_classpath(&classpath)?;
        let separator = classpath_separator();

        let mut variables: HashMap<String, String> = HashMap::new();
        let auth = &options.auth;
        variables.insert("auth_player_name".to_string(), auth.player_name.clone());
        variables.insert("auth_uuid".to_string(), auth.uuid.clone());
        variables.insert("auth_access_token".to_string(), auth.access_token.clone());
        variables.insert("auth_session".to_string(), auth.access_token.clone());
        variables.insert("user_type".to_string(), auth.user_type.clone());
        variables.insert("version_name".to_string(), version_id.clone());
        variables.insert(
            "version_type".to_string(),
            version
                .version_type
                .as_ref()
                .map(|version_type| version_type.as_str().to_string())
                .unwrap_or_else(|| "release".to_string()),
        );
        variables.insert(
            "game_directory".to_string(),
            game_dir.to_string_lossy().into_owned(),
        );
        variables.insert(
            "assets_root".to_string(),
            assets_root.to_string_lossy().into_owned(),
        );
        variables.insert(
            "assets_index_name".to_string(),
            version.asset_index_id().to_string(),
        );
        variables.insert(
            "natives_directory".to_string(),
            natives_dir.to_string_lossy().into_owned(),
        );
        variables.insert("launcher_name".to_string(), LAUNCHER_NAME.to_string());
        variables.insert("launcher_version".to_string(), LAUNCHER_VERSION.to_string());
        variables.insert("classpath".to_string(), classpath_text.clone());
        variables.insert("classpath_separator".to_string(), separator.to_string());
        variables.insert(
            "library_directory".to_string(),
            libraries_root.to_string_lossy().into_owned(),
        );
        variables.insert(
            "auth_xuid".to_string(),
            auth.xuid.clone().unwrap_or_default(),
        );
        variables.insert(
            "clientid".to_string(),
            auth.client_id.clone().unwrap_or_default(),
        );
        variables.insert("user_properties".to_string(), "{}".to_string());
        if let Some((width, height)) = options.resolution {
            variables.insert("resolution_width".to_string(), width.to_string());
            variables.insert("resolution_height".to_string(), height.to_string());
        }

        let mut missing: Vec<String> = Vec::new();
        let mut jvm: Vec<String> = Vec::new();
        if let Some(memory) = options.memory {
            jvm.push(format!("-Xms{}M", memory.min_mb));
            jvm.push(format!("-Xmx{}M", memory.max_mb));
        }

        let version_jvm = substitute_all(
            &version.jvm_arguments(environment),
            &variables,
            &mut missing,
        );
        if version_jvm.is_empty() {
            // 1.12 及更早的版本没有 jvm 参数，由启动器补齐 classpath 与 natives。
            jvm.push(format!(
                "-Djava.library.path={}",
                natives_dir.to_string_lossy()
            ));
            jvm.push("-cp".to_string());
            jvm.push(classpath_text.clone());
        } else {
            jvm.extend(version_jvm);
        }

        if let Some((log_path, argument)) = log_argument {
            jvm.push(argument.replace("${path}", &log_path.to_string_lossy()));
        }

        jvm.extend(substitute_all(&options.jvm_args, &variables, &mut missing));

        let mut game = substitute_all(
            &version.game_arguments(environment),
            &variables,
            &mut missing,
        );
        game.extend(substitute_all(&options.game_args, &variables, &mut missing));

        if !missing.is_empty() {
            missing.sort();
            missing.dedup();
            return Err(CoreError::MissingPlaceholders(missing.join(", ")));
        }

        jvm.push(version.main_class.clone());
        jvm.extend(game);

        Ok(Self {
            command: LaunchCommand {
                program: options.java_executable.clone(),
                args: jvm,
                working_dir: game_dir,
            },
            classpath,
            natives,
            downloads,
            asset_index,
            java_major: options.java_major,
            main_class: version.main_class.clone(),
        })
    }

    /// 解压全部 natives；优先复用指纹匹配的既有目录。
    pub fn extract_natives(&self) -> Result<NativesExtraction> {
        if self.natives.is_empty() {
            return Ok(NativesExtraction {
                extracted: 0,
                reused: true,
                warnings: Vec::new(),
            });
        }

        let destination = self.natives[0].destination.clone();
        let fingerprint = natives_fingerprint(&self.natives);
        let marker_path = destination.join(NATIVES_MARKER);

        if fs::read_to_string(&marker_path)
            .map(|marker| marker.trim() == fingerprint)
            .unwrap_or(false)
        {
            return Ok(NativesExtraction {
                extracted: 0,
                reused: true,
                warnings: Vec::new(),
            });
        }

        fs::create_dir_all(&destination).map_err(|error| CoreError::io(&destination, error))?;
        let mut warnings = Vec::new();
        clear_natives_dir(&destination, &mut warnings);

        let mut extracted = 0;
        for native in &self.natives {
            let report =
                extract_natives_archive(&native.archive, &native.destination, &native.excludes)?;
            extracted += report.extracted;
            for path in report.skipped_locked {
                warnings.push(format!("文件被占用，沿用旧版本：{}", path.display()));
            }
        }

        if warnings.is_empty() {
            if let Err(error) = fs::write(&marker_path, &fingerprint) {
                warnings.push(format!("无法写入 natives 指纹：{error}"));
            }
        }

        Ok(NativesExtraction {
            extracted,
            reused: false,
            warnings,
        })
    }

    /// natives 目录（若有）。
    pub fn natives_dir(&self) -> Option<&Path> {
        self.natives
            .first()
            .map(|native| native.destination.as_path())
    }
}

/// 用 std::env::join_paths 拼接 classpath，自动选择平台分隔符并做必要转义。
pub fn join_classpath(paths: &[PathBuf]) -> Result<String> {
    let joined = std::env::join_paths(paths.iter())
        .map_err(|error| CoreError::invalid_config("classpath", error.to_string()))?;
    Ok(joined.to_string_lossy().into_owned())
}

/// 平台 classpath 分隔符，用于 classpath_separator 占位符。
pub fn classpath_separator() -> &'static str {
    if cfg!(windows) {
        ";"
    } else {
        ":"
    }
}

/// 由资源索引对象生成下载任务，按对象哈希去重。
pub fn asset_object_downloads(
    index: &AssetIndexFile,
    assets_root: &Path,
    base_url: &str,
) -> Result<Vec<RemoteFile>> {
    let mut downloads = Vec::new();
    let mut seen = HashSet::new();

    for object in index.objects.values() {
        let destination = asset_object_path(assets_root, &object.hash)?;
        // 官方与镜像的资源对象路径都带哈希前两位目录。
        let prefix = &object.hash.trim()[..2];
        let url = format!(
            "{}/{}/{}",
            base_url.trim_end_matches('/'),
            prefix,
            object.hash
        );
        push_download(
            &mut downloads,
            &mut seen,
            RemoteFile {
                url,
                destination,
                sha1: Some(object.hash.clone()),
                size: Some(object.size),
            },
        );
    }

    Ok(downloads)
}

/// 解压单个 natives 归档；跳过 excludes 前缀，锁定的文件记录后继续。
pub fn extract_natives_archive(
    archive: &Path,
    destination: &Path,
    excludes: &[String],
) -> Result<ArchiveExtraction> {
    let file = fs::File::open(archive).map_err(|error| CoreError::io(archive, error))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|error| {
        CoreError::invalid_metadata(format!(
            "无法读取 natives 压缩包 {}：{error}",
            archive.display()
        ))
    })?;

    fs::create_dir_all(destination).map_err(|error| CoreError::io(destination, error))?;

    let mut report = ArchiveExtraction::default();
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(|error| {
            CoreError::invalid_metadata(format!("无法读取 natives 条目 #{index}：{error}"))
        })?;

        let Some(relative) = entry.enclosed_name() else {
            continue;
        };
        let name = relative.to_string_lossy().replace('\\', "/");
        if is_excluded(&name, excludes) {
            continue;
        }

        if entry.is_dir() {
            let directory = destination.join(&relative);
            fs::create_dir_all(&directory).map_err(|error| CoreError::io(&directory, error))?;
            continue;
        }

        let target = destination.join(&relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| CoreError::io(parent, error))?;
        }

        match fs::File::create(&target) {
            Ok(mut output) => {
                std::io::copy(&mut entry, &mut output)
                    .map_err(|error| CoreError::io(&target, error))?;
                report.extracted += 1;
            }
            Err(error) if is_locked(&error) => {
                report.skipped_locked.push(target);
            }
            Err(error) => return Err(CoreError::io(&target, error)),
        }
    }

    Ok(report)
}

fn is_excluded(name: &str, excludes: &[String]) -> bool {
    excludes.iter().any(|exclude| {
        let prefix = exclude.trim_end_matches('/');
        !prefix.is_empty() && (name == prefix || name.starts_with(&format!("{prefix}/")))
    })
}

fn is_locked(error: &std::io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(5) | Some(21) | Some(32) // AccessDenied / IsADirectory / SharingViolation
    ) || error.kind() == std::io::ErrorKind::PermissionDenied
}

fn clear_natives_dir(directory: &Path, warnings: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let result = if path.is_dir() {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
        if let Err(error) = result {
            warnings.push(format!("无法清理 {}：{error}", path.display()));
        }
    }
}

fn natives_fingerprint(natives: &[NativeLibrary]) -> String {
    let mut entries: Vec<String> = natives
        .iter()
        .map(|native| {
            let name = native
                .archive
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| native.archive.to_string_lossy().into_owned());
            let digest = native.sha1.clone().unwrap_or_else(|| {
                let size = fs::metadata(&native.archive)
                    .map(|metadata| metadata.len())
                    .unwrap_or(0);
                format!("len:{size}")
            });
            format!("{name}:{digest}")
        })
        .collect();
    entries.sort();
    entries.join("|")
}

fn push_download(downloads: &mut Vec<RemoteFile>, seen: &mut HashSet<PathBuf>, file: RemoteFile) {
    if file.url.is_empty() || !seen.insert(file.destination.clone()) {
        return;
    }
    downloads.push(file);
}

struct ResolvedLibraryFile {
    path: PathBuf,
    url: Option<String>,
    sha1: Option<String>,
    size: Option<u64>,
}

fn resolve_library_file(
    library: &Library,
    classifier: Option<&str>,
    coordinate: Option<&MavenCoordinate>,
    libraries_root: &Path,
) -> Option<ResolvedLibraryFile> {
    let artifact: Option<&Artifact> = match classifier {
        Some(classifier) => library.classifier_artifact(classifier),
        None => library.artifact(),
    };

    let path = match artifact {
        Some(artifact) if !artifact.path.is_empty() => libraries_root.join(&artifact.path),
        _ => {
            let mut coordinate = coordinate?.clone();
            if let Some(classifier) = classifier {
                coordinate.classifier = Some(classifier.to_string());
            }
            libraries_root.join(coordinate.path())
        }
    };

    let url = match artifact {
        Some(artifact) if !artifact.url.is_empty() => Some(artifact.url.clone()),
        _ => match classifier {
            Some(classifier) => library.classifier_url(classifier),
            None => library.artifact_url(),
        },
    };

    url.as_ref()?;

    Some(ResolvedLibraryFile {
        path,
        url,
        sha1: artifact.and_then(|artifact| artifact.sha1.clone()),
        size: artifact.and_then(|artifact| artifact.size),
    })
}

fn substitute_all(
    arguments: &[String],
    variables: &HashMap<String, String>,
    missing: &mut Vec<String>,
) -> Vec<String> {
    arguments
        .iter()
        .map(|argument| substitute(argument, variables, missing))
        .collect()
}

fn substitute(
    input: &str,
    variables: &HashMap<String, String>,
    missing: &mut Vec<String>,
) -> String {
    let mut output = String::with_capacity(input.len());
    let mut cursor = 0;

    while let Some(relative) = input[cursor..].find("${") {
        let start = cursor + relative;
        output.push_str(&input[cursor..start]);

        let after = start + "${".len();
        match input[after..].find('}') {
            Some(end) => {
                let name = &input[after..after + end];
                if is_placeholder_name(name) {
                    match variables.get(name) {
                        Some(value) => output.push_str(value),
                        None => {
                            if !missing.iter().any(|item| item == name) {
                                missing.push(name.to_string());
                            }
                            output.push_str(&input[start..after + end + 1]);
                        }
                    }
                    cursor = after + end + 1;
                } else {
                    output.push_str("${");
                    cursor = after;
                }
            }
            None => {
                output.push_str(&input[start..]);
                cursor = input.len();
            }
        }
    }

    output.push_str(&input[cursor..]);
    output
}

fn is_placeholder_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '_' | '.' | '-')
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    const MODERN_JSON: &str = r#"{
        "id": "1.21.4",
        "type": "release",
        "mainClass": "net.minecraft.client.main.Main",
        "assetIndex": {
            "id": "19",
            "sha1": "asset-index-sha1",
            "size": 123,
            "totalSize": 456,
            "url": "https://example.invalid/19.json"
        },
        "downloads": {
            "client": {
                "sha1": "client-sha1",
                "size": 100,
                "url": "https://example.invalid/client.jar"
            }
        },
        "javaVersion": { "component": "java-runtime-delta", "majorVersion": 21 },
        "libraries": [
            {
                "name": "com.example:core:1.0",
                "downloads": {
                    "artifact": {
                        "path": "com/example/core/1.0/core-1.0.jar",
                        "sha1": "core-sha1",
                        "size": 10,
                        "url": "https://example.invalid/core.jar"
                    }
                }
            },
            {
                "name": "com.mojang:jtracy:1.0.29:natives-windows",
                "downloads": {
                    "artifact": {
                        "path": "com/mojang/jtracy/1.0.29/jtracy-1.0.29-natives-windows.jar",
                        "sha1": "native-sha1",
                        "size": 20,
                        "url": "https://example.invalid/jtracy-natives.jar"
                    }
                },
                "rules": [{ "action": "allow", "os": { "name": "windows" } }]
            },
            {
                "name": "com.example:only-osx:1.0",
                "downloads": {
                    "artifact": {
                        "path": "com/example/only-osx/1.0/only-osx-1.0.jar",
                        "sha1": "osx-sha1",
                        "size": 30,
                        "url": "https://example.invalid/osx.jar"
                    }
                },
                "rules": [{ "action": "allow", "os": { "name": "osx" } }]
            },
            {
                "name": "org.example:native-via-map:1.0:natives-windows",
                "natives": { "windows": "natives-windows" },
                "downloads": {
                    "classifiers": {
                        "natives-windows": {
                            "path": "org/example/native-via-map/1.0/native-via-map-1.0-natives-windows.jar",
                            "sha1": "map-native-sha1",
                            "size": 40,
                            "url": "https://example.invalid/native-map.jar"
                        }
                    }
                }
            }
        ],
        "arguments": {
            "game": [
                "--username", "${auth_player_name}",
                "--uuid", "${auth_uuid}",
                "--accessToken", "${auth_access_token}",
                "--version", "${version_name}",
                "--gameDir", "${game_directory}",
                "--assetsDir", "${assets_root}",
                "--assetIndex", "${assets_index_name}"
            ],
            "jvm": [
                "-Djava.library.path=${natives_directory}",
                "-cp",
                "${classpath}"
            ]
        },
        "logging": {
            "client": {
                "argument": "-Dlog4j.configurationFile=${path}",
                "file": {
                    "id": "client-1.21.2.xml",
                    "sha1": "log-sha1",
                    "size": 5,
                    "url": "https://example.invalid/log.xml"
                },
                "type": "log4j2-xml"
            }
        }
    }"#;

    const LEGACY_JSON: &str = r#"{
        "id": "1.12.2",
        "type": "release",
        "mainClass": "net.minecraft.client.main.Main",
        "assets": "1.12",
        "downloads": {
            "client": {
                "sha1": "legacy-client-sha1",
                "size": 10,
                "url": "https://example.invalid/client-1.12.2.jar"
            }
        },
        "libraries": [],
        "minecraftArguments": "--username ${auth_player_name} --version ${version_name} --gameDir ${game_directory} --assetsDir ${assets_root} --assetIndex ${assets_index_name} --uuid ${auth_uuid} --accessToken ${auth_access_token} --userType ${user_type} --versionType ${version_type}"
    }"#;

    fn auth() -> AuthInfo {
        AuthInfo::new("Steve", "069a79f444e94726a5befca90e38aaf5", "token", "msa")
    }

    fn windows() -> OsEnvironment {
        OsEnvironment::new(crate::OsName::Windows, crate::Arch::X86_64)
    }

    fn setup() -> (tempfile::TempDir, Instance, CorePaths) {
        let temp = tempdir().expect("临时目录");
        let paths = CorePaths::new(temp.path().join("data"));
        paths.ensure().expect("创建数据目录");
        let instance =
            Instance::create(&paths.instances_dir(), "Test", "1.21.4").expect("创建实例");
        (temp, instance, paths)
    }

    fn options() -> LaunchOptions {
        LaunchOptions::new(auth(), "C:/java/bin/javaw.exe")
            .with_java_major(21)
            .with_memory(Some(MemorySettings {
                min_mb: 1024,
                max_mb: 4096,
            }))
            .with_environment(windows())
    }

    #[test]
    fn builds_modern_launch_plan() {
        let (_temp, instance, paths) = setup();
        let version: VersionInfo = serde_json::from_str(MODERN_JSON).expect("版本 JSON");
        let plan = LaunchPlan::build(&instance, &paths, &version, &options()).expect("构建计划");

        assert_eq!(plan.main_class, "net.minecraft.client.main.Main");
        assert_eq!(plan.java_major, 21);

        let libraries_root = paths.libraries_dir();
        let core_jar = libraries_root.join("com/example/core/1.0/core-1.0.jar");
        let client_jar = paths.versions_dir().join("1.21.4/1.21.4.jar");
        assert_eq!(plan.classpath, vec![core_jar.clone(), client_jar.clone()]);
        assert!(!plan
            .classpath
            .iter()
            .any(|path| path.to_string_lossy().contains("jtracy")));
        assert!(!plan
            .classpath
            .iter()
            .any(|path| path.to_string_lossy().contains("only-osx")));

        assert_eq!(plan.natives.len(), 2);
        assert!(plan.natives.iter().any(|native| native
            .archive
            .to_string_lossy()
            .contains("jtracy-1.0.29-natives-windows.jar")));
        assert!(plan
            .natives
            .iter()
            .all(|native| native.destination == instance.minecraft_dir().join(NATIVES_DIR_NAME)));

        let classpath_text = join_classpath(&plan.classpath).expect("classpath 拼接");
        let args = &plan.command.args;
        assert!(args.iter().any(|argument| argument == "-Xms1024M"));
        assert!(args.iter().any(|argument| argument == "-Xmx4096M"));
        assert!(args.iter().any(|argument| argument == &classpath_text));
        assert!(args.iter().any(|argument| argument
            == &format!(
                "-Djava.library.path={}",
                instance.minecraft_dir().join(NATIVES_DIR_NAME).display()
            )));
        assert!(args
            .iter()
            .any(|argument| argument.starts_with("-Dlog4j.configurationFile=")));

        let main_index = args
            .iter()
            .position(|argument| argument == "net.minecraft.client.main.Main")
            .expect("应存在 mainClass");
        let username_index = args
            .iter()
            .position(|argument| argument == "--username")
            .expect("应存在 --username");
        assert!(main_index < username_index);
        assert_eq!(args[username_index + 1], "Steve");
        assert!(args
            .iter()
            .any(|argument| argument == "069a79f444e94726a5befca90e38aaf5"));
        assert!(args.iter().any(|argument| argument
            == &format!(
                "-Dlog4j.configurationFile={}",
                paths
                    .assets_dir()
                    .join("log_configs")
                    .join("client-1.21.2.xml")
                    .display()
            )));

        assert_eq!(plan.downloads.len(), 6);
        assert!(plan.downloads.iter().any(|file| file
            .destination
            .to_string_lossy()
            .ends_with("jtracy-1.0.29-natives-windows.jar")));
        assert!(plan
            .downloads
            .iter()
            .any(|file| file.destination == client_jar));

        let index = plan.asset_index.expect("应有资源索引");
        assert_eq!(index.id, "19");
        assert_eq!(index.path, paths.assets_dir().join("indexes/19.json"));
        assert_eq!(plan.command.working_dir, instance.minecraft_dir());
        assert_eq!(plan.command.program, PathBuf::from("C:/java/bin/javaw.exe"));
    }

    #[test]
    fn builds_legacy_plan_with_default_jvm_arguments() {
        let (_temp, instance, paths) = setup();
        let version: VersionInfo = serde_json::from_str(LEGACY_JSON).expect("版本 JSON");
        let plan = LaunchPlan::build(&instance, &paths, &version, &options()).expect("构建计划");

        let args = &plan.command.args;
        assert!(args.iter().any(|argument| argument == "-cp"));
        assert!(args
            .iter()
            .any(|argument| argument.starts_with("-Djava.library.path=")));

        let username_index = args
            .iter()
            .position(|argument| argument == "--username")
            .expect("应存在 --username");
        assert_eq!(args[username_index + 1], "Steve");
        assert!(args.iter().any(|argument| argument == "1.12.2"));
        assert!(args.iter().any(|argument| argument == "1.12"));
        assert!(!args.iter().any(|argument| argument.contains("${")));
        assert_eq!(plan.asset_index, None);
        assert!(plan.natives.is_empty());
    }

    #[test]
    fn reports_missing_placeholders() {
        let (_temp, instance, paths) = setup();
        let version: VersionInfo = serde_json::from_str(
            r#"{
                "id": "broken",
                "mainClass": "Main",
                "arguments": { "game": ["--token", "${unknown_placeholder}"] }
            }"#,
        )
        .expect("版本 JSON");

        let error = LaunchPlan::build(&instance, &paths, &version, &options())
            .expect_err("缺失占位符应失败");
        assert!(matches!(error, CoreError::MissingPlaceholders(_)));
        assert!(error.to_string().contains("unknown_placeholder"));
    }

    #[test]
    fn keeps_non_placeholder_braces() {
        let (_temp, instance, paths) = setup();
        let version: VersionInfo = serde_json::from_str(
            r#"{
                "id": "braces",
                "mainClass": "Main",
                "arguments": { "game": ["${not a placeholder}", "--flag"] }
            }"#,
        )
        .expect("版本 JSON");

        let plan = LaunchPlan::build(&instance, &paths, &version, &options()).expect("构建计划");
        assert!(plan
            .command
            .args
            .iter()
            .any(|argument| argument == "${not a placeholder}"));
        assert!(plan
            .command
            .args
            .iter()
            .any(|argument| argument == "--flag"));
    }

    #[test]
    fn asset_objects_map_to_hashed_paths() {
        let index: AssetIndexFile = serde_json::from_str(
            r#"{
                "objects": {
                    "minecraft/lang/en_us.json": { "hash": "0123456789abcdef0123456789abcdef01234567", "size": 42 },
                    "minecraft/sounds/click.ogg": { "hash": "0123456789abcdef0123456789abcdef01234567", "size": 42 }
                }
            }"#,
        )
        .expect("索引 JSON");

        let files = asset_object_downloads(
            &index,
            Path::new("C:/data/assets"),
            "https://resources.example/",
        )
        .expect("生成下载任务");

        assert_eq!(files.len(), 1, "相同哈希应去重");
        assert_eq!(
            files[0].destination,
            Path::new("C:/data/assets/objects/01/0123456789abcdef0123456789abcdef01234567")
        );
        assert_eq!(
            files[0].url,
            "https://resources.example/01/0123456789abcdef0123456789abcdef01234567"
        );
        assert_eq!(
            files[0].sha1.as_deref(),
            Some("0123456789abcdef0123456789abcdef01234567")
        );
        assert_eq!(files[0].size, Some(42));
    }

    #[test]
    fn extracts_natives_and_respects_excludes() {
        let temp = tempdir().expect("临时目录");
        let archive = temp.path().join("native.jar");
        write_test_zip(&archive);
        let destination = temp.path().join("natives");

        let report = extract_natives_archive(&archive, &destination, &["META-INF/".to_string()])
            .expect("解压 natives");

        assert_eq!(report.extracted, 2);
        assert!(report.skipped_locked.is_empty());
        assert!(destination.join("libfoo.dll").is_file());
        assert!(destination.join("sub").join("libbar.so").is_file());
        assert!(!destination.join("META-INF").exists());
        assert_eq!(
            fs::read_to_string(destination.join("libfoo.dll")).expect("读取"),
            "native-binary"
        );
    }

    #[test]
    fn natives_are_reused_via_fingerprint() {
        let temp = tempdir().expect("临时目录");
        let archive = temp.path().join("native.jar");
        write_test_zip(&archive);
        let destination = temp.path().join("natives");

        let mut plan = LaunchPlan {
            command: LaunchCommand {
                program: PathBuf::new(),
                args: Vec::new(),
                working_dir: temp.path().to_path_buf(),
            },
            classpath: Vec::new(),
            natives: vec![NativeLibrary {
                archive: archive.clone(),
                destination: destination.clone(),
                excludes: vec!["META-INF/".to_string()],
                url: None,
                sha1: Some("native-sha1".to_string()),
            }],
            downloads: Vec::new(),
            asset_index: None,
            java_major: 8,
            main_class: "Main".to_string(),
        };

        let first = plan.extract_natives().expect("首次解压");
        assert_eq!(first.extracted, 2);
        assert!(!first.reused);

        let second = plan.extract_natives().expect("再次解压");
        assert!(second.reused);
        assert_eq!(second.extracted, 0);

        plan.natives[0].sha1 = Some("changed-sha1".to_string());
        let third = plan.extract_natives().expect("指纹变化后重新解压");
        assert!(!third.reused);
        assert_eq!(third.extracted, 2);
    }

    #[cfg(windows)]
    #[test]
    fn locked_native_entries_are_tolerated() {
        let temp = tempdir().expect("临时目录");
        let archive = temp.path().join("native.jar");
        write_test_zip(&archive);
        let destination = temp.path().join("natives");
        fs::create_dir_all(destination.join("libfoo.dll")).expect("创建占位目录");

        let report = extract_natives_archive(&archive, &destination, &["META-INF/".to_string()])
            .expect("锁定文件应被跳过而不是报错");
        assert_eq!(report.extracted, 1);
        assert_eq!(report.skipped_locked.len(), 1);
        assert!(destination.join("sub").join("libbar.so").is_file());
    }

    #[test]
    fn command_display_quotes_spaces() {
        let command = LaunchCommand {
            program: PathBuf::from("C:/Program Files/Java/bin/javaw.exe"),
            args: vec!["-Xmx2G".to_string(), "-Dfoo=bar baz".to_string()],
            working_dir: PathBuf::new(),
        };
        let display = command.display();
        assert!(display.contains("\"C:/Program Files/Java/bin/javaw.exe\""));
        assert!(display.contains("\"-Dfoo=bar baz\""));
        assert!(display.contains("-Xmx2G"));
    }

    fn write_test_zip(path: &Path) {
        use std::io::Write;
        use zip::write::SimpleFileOptions;

        let file = fs::File::create(path).expect("创建压缩包");
        let mut writer = zip::ZipWriter::new(file);
        let options = SimpleFileOptions::default();

        writer
            .start_file("META-INF/MANIFEST.MF", options)
            .expect("写条目");
        writer.write_all(b"manifest").expect("写内容");
        writer.start_file("libfoo.dll", options).expect("写条目");
        writer.write_all(b"native-binary").expect("写内容");
        writer.start_file("sub/libbar.so", options).expect("写条目");
        writer.write_all(b"native-lib").expect("写内容");
        writer.finish().expect("完成压缩包");
    }
}
