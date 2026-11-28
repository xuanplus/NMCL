//! nmcl 启动器核心领域层。
//!
//! 与 UI 完全解耦：本 crate 不依赖 gpui，也不包含任何渲染期逻辑；
//! 所有耗时操作只暴露同步接口，由上层通过 tokio / GPUI 后台执行器调度。
//!
//! 模块划分：
//! - error     ：统一错误类型 CoreError 与 Result 别名
//! - rules     ：Mojang allow / disallow 规则引擎（OS、架构、版本、特性）
//! - manifest  ：version_manifest_v2.json 与单个版本 JSON 的数据模型
//! - version   ：inheritsFrom 链合并与加载器分层
//! - modloader ：加载器抽象与本地版本 id 命名
//! - assets    ：资源索引模型与 objects 路径推导
//! - launch    ：启动计划构建（classpath、natives、参数替换、下载清单）
//! - instance  ：Prism / MultiMC 兼容的实例模型与持久化
//! - paths     ：便携模式与系统标准目录的数据路径布局

pub mod assets;
pub mod content;
pub mod error;
pub mod installer;
pub mod instance;
pub mod launch;
pub mod manifest;
pub mod modloader;
pub mod mods;
pub mod mrpack;
pub mod paths;
pub mod rules;
pub mod settings;
pub mod version;

pub use error::{CoreError, Result};

pub use assets::{AssetIndexFile, AssetObject};
pub use content::{remove_pack, scan_packs, toggle_pack, LocalPack, PackKind};
pub use installer::{
    loader_profile_id, main_class_from_manifest, processor_classpath, resolve_data,
    resolve_processor_args, resolve_token, InstallDataValue, InstallProfile, InstallerBundle,
    InstallerPaths, Processor,
};
pub use instance::{
    Instance, InstanceConfig, InstanceStore, InstanceType, MmcComponent, MmcPack, MmcRequirement,
    ModLoaderKind,
};
pub use launch::{
    asset_object_downloads, AuthInfo, LaunchCommand, LaunchOptions, LaunchPlan, MemorySettings,
    NativeLibrary, RemoteFile,
};
pub use manifest::{
    Argument, ArgumentValue, Arguments, AssetIndex, DownloadArtifact, JavaVersion, Library,
    MavenCoordinate, VersionDownloads, VersionInfo, VersionManifestV2, VersionSummary, VersionType,
};
pub use modloader::{Loader, ModLoader};
pub use mods::{
    file_sha1, read_mod_metadata, remove_mod, scan_local_mods, set_mod_enabled, LocalMod,
    ModMetadata, ModPlatform,
};
pub use mrpack::{
    dependencies_for, extract_overrides, parse_index, read_index, verify_file_hashes, MrpackEnv,
    MrpackFile, MrpackIndex, MrpackLoader, MRPACK_INDEX,
};
pub use paths::CorePaths;
pub use rules::{is_allowed, Arch, OsEnvironment, OsName, Rule, RuleAction, RuleSet};
pub use settings::{AfterLaunch, DownloadSource, GlobalSettings, ThemeMode};
pub use version::{VersionResolver, VersionSource};
