//! Prism / MultiMC 兼容的实例模型。
//!
//! 每个实例是一个独立目录，包含：
//! - instance.cfg   ：实例配置（INI 风格 key=value，保留未知键以便往返）；
//! - mmc-pack.json  ：组件清单（Minecraft 版本与模组加载器）；
//! - .minecraft/    ：隔离的游戏目录。
//!
//! 加载器版本只记录元数据，不做下载；下载与合并留在后续阶段的 launcher-net /
//! launcher-core 启动器模块中，避免核心层承担网络职责。

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, Result};

/// 实例配置文件名。
pub const INSTANCE_CONFIG_FILE: &str = "instance.cfg";
/// 组件清单文件名。
pub const MMC_PACK_FILE: &str = "mmc-pack.json";
/// 隔离游戏目录名。
pub const MINECRAFT_DIR: &str = ".minecraft";
/// 默认图标键。
pub const DEFAULT_ICON_KEY: &str = "default";
/// Vanilla 在 mmc-pack 中的组件 uid。
const MINECRAFT_UID: &str = "net.minecraft";

/// 实例类型。Prism 目前主要使用 OneSix。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum InstanceType {
    #[default]
    OneSix,
    Legacy,
    Custom(String),
}

impl InstanceType {
    /// 解析 InstanceType 字段，空值按 OneSix 处理。
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "" | "onesix" => Self::OneSix,
            "legacy" => Self::Legacy,
            other => Self::Custom(other.to_string()),
        }
    }

    /// 序列化时的拼写。
    pub fn as_str(&self) -> &str {
        match self {
            Self::OneSix => "OneSix",
            Self::Legacy => "Legacy",
            Self::Custom(custom) => custom.as_str(),
        }
    }
}

impl fmt::Display for InstanceType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// 支持的模组加载器。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModLoaderKind {
    Vanilla,
    Fabric,
    Quilt,
    Forge,
    NeoForge,
    LegacyFabric,
    LiteLoader,
}

impl ModLoaderKind {
    /// 全部加载器，便于 UI 生成下拉框。
    pub const ALL: [ModLoaderKind; 7] = [
        ModLoaderKind::Vanilla,
        ModLoaderKind::Fabric,
        ModLoaderKind::Quilt,
        ModLoaderKind::Forge,
        ModLoaderKind::NeoForge,
        ModLoaderKind::LegacyFabric,
        ModLoaderKind::LiteLoader,
    ];

    /// 从 mmc-pack 组件 uid 识别加载器；net.minecraft 识别为 Vanilla。
    pub fn from_component_uid(uid: &str) -> Option<Self> {
        match uid.trim() {
            MINECRAFT_UID => Some(Self::Vanilla),
            "net.fabricmc.fabric-loader" => Some(Self::Fabric),
            "org.quiltmc.quilt-loader" => Some(Self::Quilt),
            "net.minecraftforge" => Some(Self::Forge),
            "net.neoforged" => Some(Self::NeoForge),
            "net.legacyfabric.fabric-loader" => Some(Self::LegacyFabric),
            "com.mumfrey.liteloader" => Some(Self::LiteLoader),
            _ => None,
        }
    }

    /// 该加载器在 mmc-pack 中使用的组件 uid；Vanilla 没有独立组件。
    pub fn component_uid(self) -> Option<&'static str> {
        match self {
            Self::Vanilla => None,
            Self::Fabric => Some("net.fabricmc.fabric-loader"),
            Self::Quilt => Some("org.quiltmc.quilt-loader"),
            Self::Forge => Some("net.minecraftforge"),
            Self::NeoForge => Some("net.neoforged"),
            Self::LegacyFabric => Some("net.legacyfabric.fabric-loader"),
            Self::LiteLoader => Some("com.mumfrey.liteloader"),
        }
    }

    /// 展示名称。
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Vanilla => "Vanilla",
            Self::Fabric => "Fabric",
            Self::Quilt => "Quilt",
            Self::Forge => "Forge",
            Self::NeoForge => "NeoForge",
            Self::LegacyFabric => "Legacy Fabric",
            Self::LiteLoader => "LiteLoader",
        }
    }

    /// 是否安装过模组加载器。
    pub fn is_modded(self) -> bool {
        !matches!(self, Self::Vanilla)
    }
}

impl fmt::Display for ModLoaderKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.display_name())
    }
}

/// mmc-pack 中的组件依赖声明。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MmcRequirement {
    #[serde(default)]
    pub uid: String,
    #[serde(default)]
    pub equals: Option<String>,
    #[serde(default)]
    pub suggests: Option<String>,
}

/// mmc-pack 中的一个组件。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MmcComponent {
    pub uid: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub dependency_only: Option<bool>,
    #[serde(default)]
    pub important: Option<bool>,
    #[serde(default)]
    pub disabled: Option<bool>,
    #[serde(default)]
    pub cached_name: Option<String>,
    #[serde(default)]
    pub cached_version: Option<String>,
    #[serde(default)]
    pub cached_volatile: Option<bool>,
    #[serde(default)]
    pub cached_requires: Option<Vec<MmcRequirement>>,
    #[serde(default)]
    pub cached_conflicts: Option<Vec<MmcRequirement>>,
}

/// mmc-pack.json 根结构。
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MmcPack {
    #[serde(default = "default_pack_format")]
    pub format_version: u32,
    #[serde(default)]
    pub components: Vec<MmcComponent>,
}

fn default_pack_format() -> u32 {
    1
}

impl Default for MmcPack {
    fn default() -> Self {
        Self {
            format_version: 1,
            components: Vec::new(),
        }
    }
}

impl MmcPack {
    /// 空组件清单。
    pub fn new() -> Self {
        Self::default()
    }

    /// 按 uid 查找组件。
    pub fn component(&self, uid: &str) -> Option<&MmcComponent> {
        self.components
            .iter()
            .find(|component| component.uid == uid)
    }

    /// Minecraft 组件的版本。
    pub fn minecraft_version(&self) -> Option<&str> {
        self.component(MINECRAFT_UID)?
            .version
            .as_deref()
            .filter(|version| !version.is_empty())
    }

    /// 当前安装的加载器；没有加载器组件时为 Vanilla。
    pub fn loader(&self) -> ModLoaderKind {
        self.components
            .iter()
            .filter_map(|component| ModLoaderKind::from_component_uid(&component.uid))
            .find(|kind| kind.is_modded())
            .unwrap_or(ModLoaderKind::Vanilla)
    }

    /// 设置或新增 Minecraft 组件（放在数组首位）。
    pub fn set_minecraft(&mut self, version: &str) {
        let version = version.trim();
        if let Some(component) = self
            .components
            .iter_mut()
            .find(|component| component.uid == MINECRAFT_UID)
        {
            component.version = Some(version.to_string());
            if component.cached_version.is_none() {
                component.cached_version = Some(version.to_string());
            }
            return;
        }

        self.components.insert(
            0,
            MmcComponent {
                uid: MINECRAFT_UID.to_string(),
                version: Some(version.to_string()),
                important: Some(true),
                cached_name: Some("Minecraft".to_string()),
                cached_version: Some(version.to_string()),
                ..MmcComponent::default()
            },
        );
    }

    /// 移除所有模组加载器组件（保留 Minecraft 与未知组件）。
    pub fn remove_loader(&mut self) {
        self.components.retain(|component| {
            ModLoaderKind::from_component_uid(&component.uid)
                .map(|kind| !kind.is_modded())
                .unwrap_or(true)
        });
    }

    /// 替换加载器组件；Vanilla 等价于移除。
    pub fn set_loader(&mut self, loader: ModLoaderKind, version: &str) -> Result<()> {
        let Some(uid) = loader.component_uid() else {
            self.remove_loader();
            return Ok(());
        };

        let version = version.trim();
        if version.is_empty() {
            return Err(CoreError::invalid_config(
                MMC_PACK_FILE,
                format!("{} 加载器需要提供版本号", loader.display_name()),
            ));
        }

        self.remove_loader();
        self.components.push(MmcComponent {
            uid: uid.to_string(),
            version: Some(version.to_string()),
            important: Some(true),
            cached_name: Some(loader.display_name().to_string()),
            cached_version: Some(version.to_string()),
            ..MmcComponent::default()
        });
        Ok(())
    }
}

/// instance.cfg 的强类型视图。
///
/// 未建模的键保存在 extra 中，保存时原样写回，保证与 Prism 的往返兼容。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstanceConfig {
    pub instance_type: InstanceType,
    pub name: String,
    pub icon_key: String,
    pub group: Option<String>,
    pub notes: String,
    pub java_path: Option<PathBuf>,
    pub jvm_args: Vec<String>,
    pub override_java_args: bool,
    pub min_mem_alloc_mb: u32,
    pub max_mem_alloc_mb: u32,
    pub perm_gen_mb: u32,
    pub override_memory: bool,
    pub join_server_on_launch: bool,
    pub last_launch_time: Option<i64>,
    pub total_time_played_secs: Option<u64>,
    pub extra: BTreeMap<String, String>,
}

impl Default for InstanceConfig {
    fn default() -> Self {
        Self {
            instance_type: InstanceType::OneSix,
            name: String::new(),
            icon_key: DEFAULT_ICON_KEY.to_string(),
            group: None,
            notes: String::new(),
            java_path: None,
            jvm_args: Vec::new(),
            override_java_args: false,
            min_mem_alloc_mb: 512,
            max_mem_alloc_mb: 4096,
            perm_gen_mb: 128,
            override_memory: true,
            join_server_on_launch: false,
            last_launch_time: None,
            total_time_played_secs: None,
            extra: BTreeMap::new(),
        }
    }
}

impl InstanceConfig {
    /// 用实例名构造默认配置。
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    /// 从文件读取；不存在时返回 I/O 错误。
    pub fn load(path: &Path) -> Result<Self> {
        let text = fs::read_to_string(path).map_err(|error| CoreError::io(path, error))?;
        Self::parse(&text)
    }

    /// 解析 INI 文本。格式错误的行会被跳过并记录警告，不影响其余字段。
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut config = Self::default();

        for (index, raw_line) in text.lines().enumerate() {
            let line = raw_line.trim();
            if line.is_empty()
                || line.starts_with('#')
                || line.starts_with(';')
                || line.starts_with('[')
            {
                continue;
            }

            let Some((key, value)) = line.split_once('=') else {
                tracing::warn!(line = index + 1, "instance.cfg 中存在无法解析的行，已跳过");
                continue;
            };

            config.apply_key(key.trim(), unescape_value(value.trim()));
        }

        Ok(config)
    }

    /// 序列化为 INI 文本。
    pub fn render(&self) -> String {
        let mut out = String::new();
        push_pair(&mut out, "InstanceType", self.instance_type.as_str());
        push_pair(&mut out, "name", &self.name);
        push_pair(&mut out, "iconKey", &self.icon_key);

        if let Some(group) = &self.group {
            push_pair(&mut out, "group", group);
        }

        push_pair(&mut out, "notes", &self.notes);

        if let Some(java_path) = &self.java_path {
            push_pair(&mut out, "JavaPath", &java_path.to_string_lossy());
        }

        push_pair(&mut out, "JvmArgs", &join_shell_like(&self.jvm_args));
        push_pair(
            &mut out,
            "OverrideJavaArgs",
            bool_str(self.override_java_args),
        );
        push_pair(&mut out, "MinMemAlloc", &self.min_mem_alloc_mb.to_string());
        push_pair(&mut out, "MaxMemAlloc", &self.max_mem_alloc_mb.to_string());
        push_pair(&mut out, "PermGen", &self.perm_gen_mb.to_string());
        push_pair(&mut out, "OverrideMemory", bool_str(self.override_memory));
        push_pair(
            &mut out,
            "JoinServerOnLaunch",
            bool_str(self.join_server_on_launch),
        );

        if let Some(timestamp) = self.last_launch_time {
            push_pair(&mut out, "lastLaunchTime", &timestamp.to_string());
        }

        if let Some(seconds) = self.total_time_played_secs {
            push_pair(&mut out, "totalTimePlayed", &seconds.to_string());
        }

        for (key, value) in &self.extra {
            push_pair(&mut out, key, value);
        }

        out
    }

    /// 原子写入（先写临时文件再重命名），避免崩溃时留下半个文件。
    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        write_atomic(path, &self.render())
    }

    /// 校验可保存的最小约束。
    pub fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty() {
            return Err(CoreError::invalid_config(
                INSTANCE_CONFIG_FILE,
                "实例名称不能为空",
            ));
        }
        if self.min_mem_alloc_mb == 0 || self.max_mem_alloc_mb == 0 {
            return Err(CoreError::invalid_config(
                INSTANCE_CONFIG_FILE,
                "内存上下限必须大于 0 MB",
            ));
        }
        if self.min_mem_alloc_mb > self.max_mem_alloc_mb {
            return Err(CoreError::invalid_config(
                INSTANCE_CONFIG_FILE,
                format!(
                    "最小内存 {} MB 大于最大内存 {} MB",
                    self.min_mem_alloc_mb, self.max_mem_alloc_mb
                ),
            ));
        }
        Ok(())
    }

    /// 设置内存上下限并开启覆盖。
    pub fn set_memory(&mut self, min_mb: u32, max_mb: u32) -> Result<()> {
        if min_mb == 0 || max_mb == 0 || min_mb > max_mb {
            return Err(CoreError::invalid_config(
                INSTANCE_CONFIG_FILE,
                "内存设置非法：需要 0 < min <= max",
            ));
        }
        self.min_mem_alloc_mb = min_mb;
        self.max_mem_alloc_mb = max_mb;
        self.override_memory = true;
        Ok(())
    }

    fn apply_key(&mut self, key: &str, value: String) {
        match key {
            "InstanceType" => self.instance_type = InstanceType::parse(&value),
            "name" => self.name = value,
            "iconKey" => {
                self.icon_key = if value.is_empty() {
                    DEFAULT_ICON_KEY.to_string()
                } else {
                    value
                }
            }
            "group" => self.group = non_empty(value),
            "notes" => self.notes = value,
            "JavaPath" => self.java_path = non_empty(value).map(PathBuf::from),
            "JvmArgs" => self.jvm_args = split_shell_like(&value),
            "OverrideJavaArgs" => self.override_java_args = parse_bool(&value),
            "MinMemAlloc" => {
                if let Some(memory) = parse_memory(&value) {
                    self.min_mem_alloc_mb = memory;
                }
            }
            "MaxMemAlloc" => {
                if let Some(memory) = parse_memory(&value) {
                    self.max_mem_alloc_mb = memory;
                }
            }
            "PermGen" => {
                if let Some(memory) = parse_memory(&value) {
                    self.perm_gen_mb = memory;
                }
            }
            "OverrideMemory" => self.override_memory = parse_bool(&value),
            "JoinServerOnLaunch" => self.join_server_on_launch = parse_bool(&value),
            "lastLaunchTime" => self.last_launch_time = value.parse::<i64>().ok(),
            "totalTimePlayed" => self.total_time_played_secs = value.parse::<u64>().ok(),
            other if !other.is_empty() => {
                self.extra.insert(other.to_string(), value);
            }
            _ => {}
        }
    }
}

/// 一个 Minecraft 实例。
#[derive(Debug, Clone)]
pub struct Instance {
    root: PathBuf,
    config: InstanceConfig,
    pack: MmcPack,
}

impl Instance {
    /// 判断目录是否为实例（存在 instance.cfg）。
    pub fn is_valid(root: impl AsRef<Path>) -> bool {
        root.as_ref().join(INSTANCE_CONFIG_FILE).is_file()
    }

    /// 在 parent 下创建 Vanilla 实例并落盘。
    pub fn create(parent: &Path, name: &str, minecraft_version: &str) -> Result<Self> {
        let name = name.trim();
        let minecraft_version = minecraft_version.trim();

        if name.is_empty() {
            return Err(CoreError::invalid_config(
                INSTANCE_CONFIG_FILE,
                "实例名称不能为空",
            ));
        }
        if minecraft_version.is_empty() {
            return Err(CoreError::invalid_config(
                MMC_PACK_FILE,
                "Minecraft 版本不能为空",
            ));
        }

        let root = parent.join(sanitize_dir_name(name));
        if root.exists() {
            return Err(CoreError::invalid_instance(&root, "同名实例目录已存在"));
        }

        fs::create_dir_all(&root).map_err(|error| CoreError::io(&root, error))?;

        let mut pack = MmcPack::new();
        pack.set_minecraft(minecraft_version);

        let instance = Self {
            root,
            config: InstanceConfig::new(name),
            pack,
        };

        instance.ensure_layout()?;
        instance.save()?;
        Ok(instance)
    }

    /// 创建带模组加载器的实例。loader_version 必须非空。
    pub fn create_with_loader(
        parent: &Path,
        name: &str,
        minecraft_version: &str,
        loader: ModLoaderKind,
        loader_version: &str,
    ) -> Result<Self> {
        let mut instance = Self::create(parent, name, minecraft_version)?;
        instance.set_loader(loader, loader_version)?;
        instance.save()?;
        Ok(instance)
    }

    /// 打开既有实例目录。
    pub fn open(root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        let config_path = root.join(INSTANCE_CONFIG_FILE);

        if !config_path.is_file() {
            return Err(CoreError::instance_not_found(&root));
        }

        let config = InstanceConfig::load(&config_path)?;

        let pack_path = root.join(MMC_PACK_FILE);
        let pack = if pack_path.is_file() {
            let text =
                fs::read_to_string(&pack_path).map_err(|error| CoreError::io(&pack_path, error))?;
            serde_json::from_str(&text).map_err(|error| CoreError::json(MMC_PACK_FILE, error))?
        } else {
            tracing::warn!(
                path = %pack_path.display(),
                "实例缺少 mmc-pack.json，按空组件清单打开"
            );
            MmcPack::new()
        };

        Ok(Self { root, config, pack })
    }

    /// 持久化 instance.cfg 与 mmc-pack.json。
    pub fn save(&self) -> Result<()> {
        self.config.save(&self.config_path())?;

        let json = serde_json::to_string_pretty(&self.pack)
            .map_err(|error| CoreError::json(MMC_PACK_FILE, error))?;
        write_atomic(&self.pack_path(), &(json + "\n"))
    }

    /// 创建隔离的游戏目录骨架。
    pub fn ensure_layout(&self) -> Result<()> {
        for directory in [
            self.minecraft_dir(),
            self.mods_dir(),
            self.config_dir(),
            self.resource_packs_dir(),
            self.shader_packs_dir(),
            self.saves_dir(),
            self.logs_dir(),
            self.screenshots_dir(),
            self.crash_reports_dir(),
        ] {
            fs::create_dir_all(&directory).map_err(|error| CoreError::io(&directory, error))?;
        }
        Ok(())
    }

    /// 实例根目录。
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 实例配置路径。
    pub fn config_path(&self) -> PathBuf {
        self.root.join(INSTANCE_CONFIG_FILE)
    }

    /// 组件清单路径。
    pub fn pack_path(&self) -> PathBuf {
        self.root.join(MMC_PACK_FILE)
    }

    /// 隔离的游戏目录（.minecraft）。
    pub fn minecraft_dir(&self) -> PathBuf {
        self.root.join(MINECRAFT_DIR)
    }

    /// 游戏目录别名，语义与启动参数中的 game_directory 一致。
    pub fn game_dir(&self) -> PathBuf {
        self.minecraft_dir()
    }

    pub fn mods_dir(&self) -> PathBuf {
        self.minecraft_dir().join("mods")
    }

    pub fn config_dir(&self) -> PathBuf {
        self.minecraft_dir().join("config")
    }

    pub fn resource_packs_dir(&self) -> PathBuf {
        self.minecraft_dir().join("resourcepacks")
    }

    pub fn shader_packs_dir(&self) -> PathBuf {
        self.minecraft_dir().join("shaderpacks")
    }

    pub fn saves_dir(&self) -> PathBuf {
        self.minecraft_dir().join("saves")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.minecraft_dir().join("logs")
    }

    pub fn screenshots_dir(&self) -> PathBuf {
        self.minecraft_dir().join("screenshots")
    }

    pub fn crash_reports_dir(&self) -> PathBuf {
        self.minecraft_dir().join("crash-reports")
    }

    /// 实例配置。
    pub fn config(&self) -> &InstanceConfig {
        &self.config
    }

    /// 可变配置；修改后需调用 save。
    pub fn config_mut(&mut self) -> &mut InstanceConfig {
        &mut self.config
    }

    /// 组件清单。
    pub fn pack(&self) -> &MmcPack {
        &self.pack
    }

    /// 可变组件清单；修改后需调用 save。
    pub fn pack_mut(&mut self) -> &mut MmcPack {
        &mut self.pack
    }

    /// 实例展示名称。
    pub fn name(&self) -> &str {
        &self.config.name
    }

    /// 当前 Minecraft 版本。
    pub fn minecraft_version(&self) -> Option<&str> {
        self.pack.minecraft_version()
    }

    /// 当前模组加载器。
    pub fn loader(&self) -> ModLoaderKind {
        self.pack.loader()
    }

    /// 当前模组加载器的版本号；Vanilla 或缺少版本时为 None。
    pub fn loader_version(&self) -> Option<&str> {
        self.pack
            .components
            .iter()
            .find(|component| {
                ModLoaderKind::from_component_uid(&component.uid)
                    .map(ModLoaderKind::is_modded)
                    .unwrap_or(false)
            })
            .and_then(|component| component.version.as_deref())
            .filter(|version| !version.is_empty())
    }

    /// 修改 Minecraft 版本（不落盘）。
    pub fn set_minecraft_version(&mut self, version: &str) {
        self.pack.set_minecraft(version);
    }

    /// 替换模组加载器（不落盘）；Vanilla 会移除加载器组件。
    pub fn set_loader(&mut self, loader: ModLoaderKind, loader_version: &str) -> Result<()> {
        self.pack.set_loader(loader, loader_version)
    }
}

/// 实例仓库：负责扫描与创建指定目录下的实例。
#[derive(Debug, Clone)]
pub struct InstanceStore {
    root: PathBuf,
}

impl InstanceStore {
    /// 指定实例仓库根目录。
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// 仓库根目录。
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 确保仓库根目录存在。
    pub fn ensure_root(&self) -> Result<()> {
        fs::create_dir_all(&self.root).map_err(|error| CoreError::io(&self.root, error))
    }

    /// 扫描全部可读实例；损坏的目录跳过并记录警告。
    pub fn list(&self) -> Result<Vec<Instance>> {
        let mut instances = Vec::new();

        if !self.root.exists() {
            return Ok(instances);
        }

        let entries = fs::read_dir(&self.root).map_err(|error| CoreError::io(&self.root, error))?;
        for entry in entries {
            let entry = entry.map_err(|error| CoreError::io(&self.root, error))?;
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }

            match Instance::open(&path) {
                Ok(instance) => instances.push(instance),
                Err(error) => {
                    tracing::warn!(path = %path.display(), %error, "跳过无法加载的实例目录");
                }
            }
        }

        instances.sort_by_key(|instance| instance.name().to_lowercase());
        Ok(instances)
    }

    /// 在仓库中创建 Vanilla 实例。
    pub fn create(&self, name: &str, minecraft_version: &str) -> Result<Instance> {
        self.ensure_root()?;
        Instance::create(&self.root, name, minecraft_version)
    }

    /// 按目录名打开实例。
    pub fn open(&self, directory_name: &str) -> Result<Instance> {
        Instance::open(self.root.join(directory_name))
    }
}

/// 把实例名转成安全的目录名（Windows 非法字符、保留名、长度）。
pub fn sanitize_dir_name(name: &str) -> String {
    const MAX_CHARS: usize = 64;
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];

    let mut sanitized = String::with_capacity(name.len());
    for character in name.chars() {
        if character.is_control()
            || matches!(
                character,
                '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
            )
        {
            sanitized.push('_');
        } else {
            sanitized.push(character);
        }
    }

    let mut result = trim_name(sanitized.trim());
    if result.is_empty() {
        result = String::from("Untitled");
    }

    if result.chars().count() > MAX_CHARS {
        result = result.chars().take(MAX_CHARS).collect();
        result = trim_name(&result);
        if result.is_empty() {
            result = String::from("Untitled");
        }
    }

    if RESERVED.contains(&result.to_ascii_uppercase().as_str()) {
        result.push('_');
    }

    result
}

fn trim_name(name: &str) -> String {
    name.trim_end_matches(['.', ' ']).to_string()
}

/// 按 shell 习惯切分参数：支持单/双引号，双引号内可用反斜杠转义引号。
/// 引号外的反斜杠按字面保留，避免破坏 Windows 路径。
pub fn split_shell_like(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for character in input.chars() {
        if escaped {
            current.push(character);
            escaped = false;
            in_token = true;
            continue;
        }

        match quote {
            Some(active) => {
                if active == '"' && character == '\\' {
                    escaped = true;
                } else if character == active {
                    quote = None;
                } else {
                    current.push(character);
                }
            }
            None => {
                if character == '"' || character == '\'' {
                    quote = Some(character);
                    in_token = true;
                } else if character.is_whitespace() {
                    if in_token {
                        tokens.push(std::mem::take(&mut current));
                        in_token = false;
                    }
                } else {
                    current.push(character);
                    in_token = true;
                }
            }
        }
    }

    if in_token {
        tokens.push(current);
    }

    tokens
}

/// 按 shell 习惯拼接参数，必要时加双引号。
pub fn join_shell_like(args: &[String]) -> String {
    args.iter()
        .map(|argument| quote_shell_token(argument))
        .collect::<Vec<_>>()
        .join(" ")
}

fn quote_shell_token(token: &str) -> String {
    let needs_quotes =
        token.is_empty() || token.chars().any(char::is_whitespace) || token.contains('"');
    if !needs_quotes {
        return token.to_string();
    }

    let mut quoted = String::with_capacity(token.len() + 2);
    quoted.push('"');
    for character in token.chars() {
        match character {
            '"' | '\\' => {
                quoted.push('\\');
                quoted.push(character);
            }
            _ => quoted.push(character),
        }
    }
    quoted.push('"');
    quoted
}

fn push_pair(out: &mut String, key: &str, value: &str) {
    out.push_str(key);
    out.push('=');
    out.push_str(&escape_value(value));
    out.push('\n');
}

fn escape_value(value: &str) -> String {
    let needs_quotes = !value.is_empty()
        && (value.starts_with(char::is_whitespace)
            || value.ends_with(char::is_whitespace)
            || value.starts_with('#')
            || value.starts_with(';')
            || value.contains('"')
            || value.contains('\\')
            || value.contains('\n')
            || value.contains('\r'));

    if !needs_quotes {
        return value.to_string();
    }

    let mut escaped = String::with_capacity(value.len() + 2);
    escaped.push('"');
    for character in value.chars() {
        match character {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            _ => escaped.push(character),
        }
    }
    escaped.push('"');
    escaped
}

fn unescape_value(raw: &str) -> String {
    let raw = raw.trim();
    let quoted = raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"');
    let inner = if quoted { &raw[1..raw.len() - 1] } else { raw };

    let mut out = String::with_capacity(inner.len());
    let mut characters = inner.chars();
    while let Some(character) = characters.next() {
        if character != '\\' {
            out.push(character);
            continue;
        }

        match characters.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('"') if quoted => out.push('"'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

fn non_empty(value: String) -> Option<String> {
    if value.trim().is_empty() {
        None
    } else {
        Some(value)
    }
}

fn parse_bool(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "true" | "1" | "yes" | "on"
    )
}

fn parse_memory(value: &str) -> Option<u32> {
    value
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|memory| *memory > 0)
}

fn bool_str(value: bool) -> &'static str {
    if value {
        "true"
    } else {
        "false"
    }
}

fn write_atomic(path: &Path, contents: &str) -> Result<()> {
    let parent = path.parent().ok_or_else(|| {
        CoreError::io(
            path,
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "路径缺少父目录"),
        )
    })?;
    fs::create_dir_all(parent).map_err(|error| CoreError::io(parent, error))?;

    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| {
            CoreError::io(
                path,
                std::io::Error::new(std::io::ErrorKind::InvalidInput, "文件名不是有效 UTF-8"),
            )
        })?;
    let temporary = parent.join(format!(".{file_name}.tmp"));

    {
        let mut file =
            fs::File::create(&temporary).map_err(|error| CoreError::io(&temporary, error))?;
        file.write_all(contents.as_bytes())
            .map_err(|error| CoreError::io(&temporary, error))?;
        file.sync_all()
            .map_err(|error| CoreError::io(&temporary, error))?;
    }

    fs::rename(&temporary, path).map_err(|error| CoreError::io(path, error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn create_and_reopen_instance() {
        let temp = tempdir().expect("临时目录");
        let instance = Instance::create(temp.path(), "生存服 1.21", "1.21.4").expect("创建实例");

        assert!(instance.config_path().is_file());
        assert!(instance.pack_path().is_file());
        assert!(instance.minecraft_dir().is_dir());
        assert!(instance.mods_dir().is_dir());
        assert!(instance.config_dir().is_dir());
        assert!(instance.resource_packs_dir().is_dir());
        assert!(instance.shader_packs_dir().is_dir());
        assert!(instance.saves_dir().is_dir());
        assert!(instance.logs_dir().is_dir());

        let reopened = Instance::open(instance.root()).expect("重新打开实例");
        assert_eq!(reopened.name(), "生存服 1.21");
        assert_eq!(reopened.minecraft_version(), Some("1.21.4"));
        assert_eq!(reopened.loader(), ModLoaderKind::Vanilla);
        assert_eq!(reopened.config().max_mem_alloc_mb, 4096);
        assert_eq!(reopened.config().min_mem_alloc_mb, 512);
        assert!(reopened.config().override_memory);
    }

    #[test]
    fn duplicate_instance_directory_is_rejected() {
        let temp = tempdir().expect("临时目录");
        Instance::create(temp.path(), "重复", "1.20.1").expect("首次创建");
        let error = Instance::create(temp.path(), "重复", "1.20.1").expect_err("重复应失败");
        assert!(matches!(error, CoreError::InvalidInstance { .. }));
    }

    #[test]
    fn loader_roundtrip_via_mmc_pack() {
        let temp = tempdir().expect("临时目录");
        let instance = Instance::create_with_loader(
            temp.path(),
            "Fabric 实例",
            "1.21.4",
            ModLoaderKind::Fabric,
            "0.16.9",
        )
        .expect("创建 Fabric 实例");

        assert_eq!(instance.loader(), ModLoaderKind::Fabric);

        let reopened = Instance::open(instance.root()).expect("重新打开");
        assert_eq!(reopened.loader(), ModLoaderKind::Fabric);
        assert_eq!(reopened.minecraft_version(), Some("1.21.4"));

        let pack = reopened.pack();
        assert_eq!(
            pack.component("net.fabricmc.fabric-loader")
                .and_then(|component| component.version.as_deref()),
            Some("0.16.9")
        );

        let text = fs::read_to_string(reopened.pack_path()).expect("读取组件清单");
        assert!(text.contains("\"formatVersion\": 1"));
        assert!(text.contains("net.fabricmc.fabric-loader"));
    }

    #[test]
    fn switching_loader_replaces_previous_component() {
        let temp = tempdir().expect("临时目录");
        let mut instance = Instance::create(temp.path(), "切换加载器", "1.20.1").expect("创建");

        instance
            .set_loader(ModLoaderKind::Forge, "47.2.0")
            .expect("设置 Forge");
        assert_eq!(instance.loader(), ModLoaderKind::Forge);
        assert!(instance
            .pack()
            .component("net.fabricmc.fabric-loader")
            .is_none());

        instance
            .set_loader(ModLoaderKind::NeoForge, "21.1.80")
            .expect("设置 NeoForge");
        assert_eq!(instance.loader(), ModLoaderKind::NeoForge);
        assert!(instance.pack().component("net.minecraftforge").is_none());

        instance
            .set_loader(ModLoaderKind::Vanilla, "")
            .expect("切回 Vanilla");
        assert_eq!(instance.loader(), ModLoaderKind::Vanilla);
        assert_eq!(instance.minecraft_version(), Some("1.20.1"));
    }

    #[test]
    fn loader_version_is_required_for_modded_loader() {
        let temp = tempdir().expect("临时目录");
        let mut instance = Instance::create(temp.path(), "缺少版本", "1.20.1").expect("创建");
        assert!(instance.set_loader(ModLoaderKind::Fabric, "  ").is_err());
    }

    #[test]
    fn instance_cfg_preserves_unknown_keys_and_paths() {
        let temp = tempdir().expect("临时目录");
        let root = temp.path().join("demo");
        fs::create_dir_all(&root).expect("创建目录");
        fs::write(
            root.join(INSTANCE_CONFIG_FILE),
            r#"InstanceType=OneSix
name=demo
iconKey=grass
group=整合包
managedPack=true
JavaPath="C:\\Java\\jdk-21\\bin\\javaw.exe"
JvmArgs=-Xmx4G -Dfoo="bar baz"
notes=line1\nline2
MaxMemAlloc=8192
"#,
        )
        .expect("写入配置");
        fs::write(
            root.join(MMC_PACK_FILE),
            r#"{"formatVersion":1,"components":[{"uid":"net.minecraft","version":"1.20.1"}]}"#,
        )
        .expect("写入组件清单");

        let instance = Instance::open(&root).expect("打开实例");
        assert_eq!(
            instance
                .config()
                .extra
                .get("managedPack")
                .map(String::as_str),
            Some("true")
        );
        assert_eq!(
            instance.config().java_path.as_deref(),
            Some(Path::new(r"C:\Java\jdk-21\bin\javaw.exe"))
        );
        assert_eq!(
            instance.config().jvm_args,
            vec!["-Xmx4G".to_string(), "-Dfoo=bar baz".to_string()]
        );
        assert_eq!(instance.config().notes, "line1\nline2");
        assert_eq!(instance.config().group.as_deref(), Some("整合包"));
        assert_eq!(instance.config().max_mem_alloc_mb, 8192);

        instance.save().expect("保存实例");
        let reopened = Instance::open(&root).expect("再次打开");
        assert_eq!(reopened.config().extra, instance.config().extra);
        assert_eq!(reopened.config().java_path, instance.config().java_path);
        assert_eq!(reopened.config().jvm_args, instance.config().jvm_args);
        assert_eq!(reopened.config().notes, instance.config().notes);
        assert_eq!(reopened.config().group, instance.config().group);
    }

    #[test]
    fn malformed_config_lines_are_skipped() {
        let config = InstanceConfig::parse("garbage line without equals\nname=ok\n").expect("解析");
        assert_eq!(config.name, "ok");
    }

    #[test]
    fn config_validation() {
        let mut config = InstanceConfig::new("测试");
        config.min_mem_alloc_mb = 4096;
        config.max_mem_alloc_mb = 1024;
        assert!(config.validate().is_err());

        assert!(config.set_memory(0, 1024).is_err());
        config.set_memory(1024, 4096).expect("合法内存");
        assert!(config.validate().is_ok());

        let empty = InstanceConfig::default();
        assert!(empty.validate().is_err());
    }

    #[test]
    fn shell_like_quoting_roundtrip() {
        let arguments = vec![
            "-Xmx4G".to_string(),
            "-Dfoo=bar baz".to_string(),
            r"-Djava.library.path=C:\nmcl\natives".to_string(),
            r#"C:\Program Files\Java\bin\javaw.exe"#.to_string(),
        ];

        let joined = join_shell_like(&arguments);
        assert_eq!(split_shell_like(&joined), arguments);
        assert!(split_shell_like("").is_empty());
        assert!(split_shell_like("   ").is_empty());
        assert_eq!(
            split_shell_like("-a \"b c\" 'd e'"),
            vec!["-a".to_string(), "b c".to_string(), "d e".to_string()]
        );
    }

    #[test]
    fn sanitize_dir_name_replaces_invalid_characters() {
        assert_eq!(sanitize_dir_name("a/b:c*d?"), "a_b_c_d_");
        assert_eq!(sanitize_dir_name("  name  "), "name");
        assert_eq!(sanitize_dir_name("name."), "name");
        assert_eq!(sanitize_dir_name(""), "Untitled");
        assert_eq!(sanitize_dir_name("CON"), "CON_");

        let long_name = "a".repeat(100);
        assert_eq!(sanitize_dir_name(&long_name).len(), 64);
    }

    #[test]
    fn instance_store_lists_and_skips_broken_directories() {
        let temp = tempdir().expect("临时目录");
        let store = InstanceStore::new(temp.path().join("instances"));

        store.create("Beta", "1.20.1").expect("创建 Beta");
        store.create("Alpha", "1.21.4").expect("创建 Alpha");

        fs::create_dir_all(store.root().join("broken")).expect("创建损坏目录");
        fs::write(store.root().join("notes.txt"), "not an instance").expect("写入普通文件");

        let instances = store.list().expect("扫描实例");
        assert_eq!(instances.len(), 2);
        assert_eq!(instances[0].name(), "Alpha");
        assert_eq!(instances[1].name(), "Beta");

        let alpha = store.open("Alpha").expect("按目录打开");
        assert_eq!(alpha.minecraft_version(), Some("1.21.4"));
    }

    #[test]
    fn missing_instance_config_reports_not_found() {
        let temp = tempdir().expect("临时目录");
        let error = Instance::open(temp.path()).expect_err("空目录应失败");
        assert!(error.is_not_found());
        assert!(!Instance::is_valid(temp.path()));
    }

    #[test]
    fn missing_mmc_pack_opens_with_empty_components() {
        let temp = tempdir().expect("临时目录");
        let root = temp.path().join("bare");
        fs::create_dir_all(&root).expect("创建目录");
        fs::write(root.join(INSTANCE_CONFIG_FILE), "name=bare\n").expect("写入配置");

        let instance = Instance::open(&root).expect("应可打开");
        assert_eq!(instance.name(), "bare");
        assert_eq!(instance.minecraft_version(), None);
        assert_eq!(instance.loader(), ModLoaderKind::Vanilla);
    }

    #[test]
    fn exposes_loader_version_from_pack() {
        let temp = tempdir().expect("临时目录");
        let fabric = Instance::create_with_loader(
            temp.path(),
            "Fabric 版本",
            "1.21.4",
            ModLoaderKind::Fabric,
            "0.16.9",
        )
        .expect("创建 Fabric 实例");
        assert_eq!(fabric.loader_version(), Some("0.16.9"));

        let vanilla =
            Instance::create(temp.path(), "Vanilla 版本", "1.21.4").expect("创建 Vanilla 实例");
        assert_eq!(vanilla.loader_version(), None);
    }
}
