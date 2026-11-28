//! Mojang 版本元数据模型。
//!
//! 覆盖两类上游数据：
//! 1. version_manifest_v2.json（VersionManifestV2 / VersionSummary）；
//! 2. 单个版本的 JSON（VersionInfo），包括 downloads、libraries、assetIndex、
//!    javaVersion、arguments 与旧版 minecraftArguments。
//!
//! 防御性策略：所有可选字段都用 #[serde(default)] 或 Option 处理；第三方加载器
//! 生成的 JSON 即使缺少某个字段也只会得到空值，不会因为反序列化失败而崩溃。

use std::collections::HashMap;
use std::fmt;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::{CoreError, Result};
use crate::rules::{is_allowed, OsEnvironment, OsName, Rule};

/// Mojang 官方库的默认 Maven 仓库地址。
pub const DEFAULT_LIBRARY_BASE: &str = "https://libraries.minecraft.net";

/// natives 映射中的架构占位符。
pub const NATIVES_ARCH_PLACEHOLDER: &str = concat!("$", "{arch}");

/// 版本类型。未知类型保留原始字符串，方便 UI 原样展示。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum VersionType {
    Release,
    Snapshot,
    OldAlpha,
    OldBeta,
    Other(String),
}

impl VersionType {
    /// 解析版本类型字符串。
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "release" => Self::Release,
            "snapshot" => Self::Snapshot,
            "old_alpha" => Self::OldAlpha,
            "old_beta" => Self::OldBeta,
            other => Self::Other(other.to_string()),
        }
    }

    /// 转为元数据中的拼写。
    pub fn as_str(&self) -> &str {
        match self {
            Self::Release => "release",
            Self::Snapshot => "snapshot",
            Self::OldAlpha => "old_alpha",
            Self::OldBeta => "old_beta",
            Self::Other(other) => other.as_str(),
        }
    }

    /// 是否为正式版。
    pub fn is_release(&self) -> bool {
        matches!(self, Self::Release)
    }
}

impl fmt::Display for VersionType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl Serialize for VersionType {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for VersionType {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct VersionTypeVisitor;

        impl<'de> Visitor<'de> for VersionTypeVisitor {
            type Value = VersionType;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("Mojang 版本类型字符串")
            }

            fn visit_str<E>(self, value: &str) -> std::result::Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(VersionType::parse(value))
            }

            fn visit_string<E>(self, value: String) -> std::result::Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(VersionType::parse(&value))
            }
        }

        deserializer.deserialize_str(VersionTypeVisitor)
    }
}

/// 版本清单中的 latest 段。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct LatestVersions {
    #[serde(default)]
    pub release: String,
    #[serde(default)]
    pub snapshot: String,
}

/// 版本清单中的单个版本摘要。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionSummary {
    #[serde(default)]
    pub id: String,
    #[serde(rename = "type", default)]
    pub version_type: Option<VersionType>,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub time: String,
    #[serde(default)]
    pub release_time: String,
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub compliance_level: Option<u32>,
    #[serde(default)]
    pub size: Option<u64>,
}

/// version_manifest_v2.json 的根结构。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct VersionManifestV2 {
    #[serde(default)]
    pub latest: LatestVersions,
    #[serde(default)]
    pub versions: Vec<VersionSummary>,
}

impl VersionManifestV2 {
    /// 按版本 id 查找摘要。
    pub fn find(&self, id: &str) -> Option<&VersionSummary> {
        self.versions.iter().find(|version| version.id == id)
    }

    /// 取 latest.release 指向的摘要。
    pub fn latest_release(&self) -> Option<&VersionSummary> {
        self.find(&self.latest.release)
    }

    /// 取 latest.snapshot 指向的摘要。
    pub fn latest_snapshot(&self) -> Option<&VersionSummary> {
        self.find(&self.latest.snapshot)
    }

    /// 全部正式版（保持上游顺序）。
    pub fn releases(&self) -> impl Iterator<Item = &VersionSummary> {
        self.versions.iter().filter(|version| {
            version
                .version_type
                .as_ref()
                .map(VersionType::is_release)
                .unwrap_or(false)
        })
    }
}

/// 单个版本的完整 JSON。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionInfo {
    #[serde(default)]
    pub id: String,
    #[serde(rename = "type", default)]
    pub version_type: Option<VersionType>,
    #[serde(default)]
    pub time: String,
    #[serde(default)]
    pub release_time: String,
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub compliance_level: Option<u32>,
    #[serde(default)]
    pub main_class: String,
    #[serde(default)]
    pub minimum_launcher_version: Option<u32>,
    /// 旧版资源索引名，例如 legacy、pre-1.6；新版本以 assetIndex.id 为准。
    #[serde(default)]
    pub assets: String,
    #[serde(default)]
    pub asset_index: Option<AssetIndex>,
    #[serde(default)]
    pub downloads: VersionDownloads,
    #[serde(default)]
    pub java_version: Option<JavaVersion>,
    #[serde(default)]
    pub libraries: Vec<Library>,
    /// 1.13 之后的结构化参数；可为 null。
    #[serde(default)]
    pub arguments: Option<Arguments>,
    /// 1.12 及更早版本的整串参数。
    #[serde(default)]
    pub minecraft_arguments: Option<String>,
    #[serde(default)]
    pub logging: Option<Logging>,
    /// 加载器（Fabric / Forge / NeoForge）用来指向父版本。
    #[serde(default)]
    pub inherits_from: Option<String>,
    #[serde(default)]
    pub jar: Option<String>,
    #[serde(default)]
    pub priority: Option<i32>,
    /// Forge / NeoForge 补丁数据，原样保留。
    #[serde(default)]
    pub data: Option<serde_json::Value>,
}

impl VersionInfo {
    /// 资源索引标识：优先 assetIndex.id，其次 assets，最后回退为 legacy。
    pub fn asset_index_id(&self) -> &str {
        if let Some(index) = &self.asset_index {
            if !index.id.is_empty() {
                return &index.id;
            }
        }
        if !self.assets.is_empty() {
            return &self.assets;
        }
        "legacy"
    }

    /// 元数据声明所需 Java 主版本号（8 / 17 / 21）。
    pub fn required_java_major(&self) -> Option<u32> {
        self.java_version
            .as_ref()
            .map(|version| version.major_version)
    }

    /// 客户端 jar 的下载信息。
    pub fn client_download(&self) -> Option<&DownloadArtifact> {
        self.downloads.client.as_ref()
    }

    /// 合并解析后的游戏参数：结构化 arguments 优先，否则回退旧版整串参数。
    pub fn game_arguments(&self, environment: &OsEnvironment) -> Vec<String> {
        let structured = self
            .arguments
            .as_ref()
            .map(|arguments| arguments.game_args(environment))
            .unwrap_or_default();

        if !structured.is_empty() {
            return structured;
        }

        self.minecraft_arguments
            .as_deref()
            .map(split_legacy_arguments)
            .unwrap_or_default()
    }

    /// 合并解析后的 JVM 参数；旧版版本没有 JVM 参数，由启动器补默认值。
    pub fn jvm_arguments(&self, environment: &OsEnvironment) -> Vec<String> {
        self.arguments
            .as_ref()
            .map(|arguments| arguments.jvm_args(environment))
            .unwrap_or_default()
    }

    /// 过滤掉规则不允许的库，保持声明顺序。
    pub fn allowed_libraries(&self, environment: &OsEnvironment) -> Vec<&Library> {
        self.libraries
            .iter()
            .filter(|library| library.is_allowed(environment))
            .collect()
    }

    /// 规则允许的原生库（带 natives 映射且当前系统命中）。
    pub fn native_libraries(&self, environment: &OsEnvironment) -> Vec<&Library> {
        self.libraries
            .iter()
            .filter(|library| {
                library.is_allowed(environment) && library.native_classifier(environment).is_some()
            })
            .collect()
    }
}

/// 版本 JSON 的 downloads 段。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionDownloads {
    #[serde(default)]
    pub client: Option<DownloadArtifact>,
    #[serde(default)]
    pub server: Option<DownloadArtifact>,
    #[serde(default)]
    pub client_mappings: Option<DownloadArtifact>,
    #[serde(default)]
    pub server_mappings: Option<DownloadArtifact>,
    #[serde(default)]
    pub windows_server: Option<DownloadArtifact>,
}

/// 一个可下载文件。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadArtifact {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub url: String,
}

/// 资源索引（assetIndex）。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetIndex {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub total_size: Option<u64>,
    #[serde(default)]
    pub url: String,
}

/// 所需 Java 运行时。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JavaVersion {
    #[serde(default)]
    pub component: String,
    #[serde(default)]
    pub major_version: u32,
}

/// 日志配置（log4j2 客户端配置）。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Logging {
    #[serde(default)]
    pub client: Option<LoggingClient>,
}

/// 日志客户端配置项。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoggingClient {
    /// 启动参数模板，启动器需替换其中占位符。
    #[serde(default)]
    pub argument: String,
    #[serde(default)]
    pub file: DownloadArtifact,
    /// 日志类型，通常为 log4j2-xml。
    #[serde(default)]
    pub logging_type: Option<String>,
}

/// arguments 段，可选地包含 game 与 jvm 两组。
///
/// 兼容两种上游写法：标准对象写法，以及直接给出数组的简化写法（视为 game）。
#[derive(Debug, Clone, Default, Serialize)]
pub struct Arguments {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub game: Vec<Argument>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub jvm: Vec<Argument>,
}

impl Arguments {
    /// 解析 game 参数，按规则过滤。
    pub fn game_args(&self, environment: &OsEnvironment) -> Vec<String> {
        self.game
            .iter()
            .flat_map(|argument| argument.resolve(environment))
            .collect()
    }

    /// 解析 jvm 参数，按规则过滤。
    pub fn jvm_args(&self, environment: &OsEnvironment) -> Vec<String> {
        self.jvm
            .iter()
            .flat_map(|argument| argument.resolve(environment))
            .collect()
    }
}

impl<'de> Deserialize<'de> for Arguments {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum RawArguments {
            Object {
                #[serde(default)]
                game: Vec<Argument>,
                #[serde(default)]
                jvm: Vec<Argument>,
            },
            Bare(Vec<Argument>),
        }

        let raw = RawArguments::deserialize(deserializer)?;
        Ok(match raw {
            RawArguments::Object { game, jvm } => Arguments { game, jvm },
            RawArguments::Bare(game) => Arguments {
                game,
                jvm: Vec::new(),
            },
        })
    }
}

/// 单个启动参数：纯字符串，或带规则条件的字符串/字符串数组。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Argument {
    Plain(String),
    Conditional {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        rules: Vec<Rule>,
        value: ArgumentValue,
    },
}

impl Argument {
    /// 若规则允许，返回展开后的参数；否则返回空集合。
    pub fn resolve(&self, environment: &OsEnvironment) -> Vec<String> {
        match self {
            Self::Plain(value) => vec![value.clone()],
            Self::Conditional { rules, value } => {
                if is_allowed(rules, environment) {
                    value.to_vec()
                } else {
                    Vec::new()
                }
            }
        }
    }
}

/// 条件参数的值，可能是单个字符串或字符串数组。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ArgumentValue {
    One(String),
    Many(Vec<String>),
}

impl ArgumentValue {
    /// 统一展开为字符串数组。
    pub fn to_vec(&self) -> Vec<String> {
        match self {
            Self::One(value) => vec![value.clone()],
            Self::Many(values) => values.clone(),
        }
    }
}

/// 版本 JSON 中的一个库。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Library {
    /// Maven 坐标，例如 org.lwjgl:lwjgl:3.3.3:natives-windows。
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub downloads: Option<LibraryDownloads>,
    /// 系统名到 natives 分类器的映射。
    #[serde(default)]
    pub natives: Option<HashMap<String, String>>,
    #[serde(default)]
    pub rules: Vec<Rule>,
    #[serde(default)]
    pub extract: Option<ExtractRule>,
    /// 旧式元数据中的仓库基地址。
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub checksums: Option<Vec<String>>,
    #[serde(default, rename = "serverreq")]
    pub server_req: Option<bool>,
    #[serde(default, rename = "clientreq")]
    pub client_req: Option<bool>,
}

impl Library {
    /// 解析 Maven 坐标。
    pub fn coordinate(&self) -> Result<MavenCoordinate> {
        MavenCoordinate::parse(&self.name)
    }

    /// 规则是否允许当前环境。
    pub fn is_allowed(&self, environment: &OsEnvironment) -> bool {
        is_allowed(&self.rules, environment)
    }

    /// 当前系统的 natives 分类器，例如 natives-windows-64。
    pub fn native_classifier(&self, environment: &OsEnvironment) -> Option<String> {
        let natives = self.natives.as_ref()?;
        let key = match environment.name {
            OsName::Windows => "windows",
            OsName::Osx => "osx",
            OsName::Linux => "linux",
            OsName::Unknown => return None,
        };
        let template = natives.get(key)?;
        let arch = if environment.arch.is_64bit() {
            "64"
        } else {
            "32"
        };
        Some(template.replace(NATIVES_ARCH_PLACEHOLDER, arch))
    }

    /// 当前系统对应的 natives 下载条目。
    pub fn native_artifact(&self, environment: &OsEnvironment) -> Option<&Artifact> {
        let classifier = self.native_classifier(environment)?;
        self.classifier_artifact(&classifier)
    }

    /// 按分类器取下载条目。
    pub fn classifier_artifact(&self, classifier: &str) -> Option<&Artifact> {
        self.downloads
            .as_ref()?
            .classifiers
            .as_ref()?
            .get(classifier)
    }

    /// 普通 artifact 条目。
    pub fn artifact(&self) -> Option<&Artifact> {
        self.downloads.as_ref()?.artifact.as_ref()
    }

    /// 推断下载地址：优先 downloads.artifact.url，其次旧式 url 基地址 + Maven 路径。
    pub fn artifact_url(&self) -> Option<String> {
        if let Some(artifact) = self.artifact() {
            if !artifact.url.is_empty() {
                return Some(artifact.url.clone());
            }
        }

        let base = self.url.as_deref().unwrap_or(DEFAULT_LIBRARY_BASE);
        let path = self.coordinate().ok()?.path();
        Some(format!("{}/{}", base.trim_end_matches('/'), path))
    }

    /// 判断该库是否只提供 natives（没有普通 artifact）。
    pub fn is_native_only(&self) -> bool {
        self.artifact().is_none() && self.natives.is_some()
    }

    /// Maven 坐标中的分类器（例如 natives-windows）。
    pub fn classifier(&self) -> Option<String> {
        self.coordinate().ok()?.classifier
    }

    /// 是否为现代元数据写法的 natives 库：不带 natives 映射，分类器以 natives 开头。
    pub fn is_native_classifier_library(&self) -> bool {
        self.classifier()
            .map(|classifier| classifier.starts_with("natives"))
            .unwrap_or(false)
    }

    /// 冲突仲裁键：groupId:artifactId[:classifier]，忽略版本号。
    ///
    /// 加载器覆盖原版同名库（ASM、Guava 等）时用它判定冲突；classifier 必须保留，
    /// 因为同一 artifact 的 natives 包与普通包缺一不可。
    pub fn conflict_key(&self) -> String {
        match self.coordinate() {
            Ok(coordinate) => {
                let classifier = coordinate.classifier.unwrap_or_default();
                format!(
                    "{}:{}:{}",
                    coordinate.group, coordinate.artifact, classifier
                )
            }
            Err(_) => self.name.clone(),
        }
    }

    /// 按分类器推断下载地址（用于旧式元数据缺少 downloads 的情况）。
    pub fn classifier_url(&self, classifier: &str) -> Option<String> {
        if let Some(artifact) = self.classifier_artifact(classifier) {
            if !artifact.url.is_empty() {
                return Some(artifact.url.clone());
            }
        }

        let base = self.url.as_deref().unwrap_or(DEFAULT_LIBRARY_BASE);
        let mut coordinate = self.coordinate().ok()?;
        coordinate.classifier = Some(classifier.to_string());
        Some(format!(
            "{}/{}",
            base.trim_end_matches('/'),
            coordinate.path()
        ))
    }
}

/// 库的 downloads 段。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryDownloads {
    #[serde(default)]
    pub artifact: Option<Artifact>,
    #[serde(default)]
    pub classifiers: Option<HashMap<String, Artifact>>,
}

/// 库文件下载条目。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Artifact {
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub url: String,
}

/// natives 解压规则。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct ExtractRule {
    #[serde(default)]
    pub exclude: Vec<String>,
}

/// Maven 坐标 group:artifact:version[:classifier][@extension]。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MavenCoordinate {
    pub group: String,
    pub artifact: String,
    pub version: String,
    pub classifier: Option<String>,
    pub extension: String,
}

impl MavenCoordinate {
    /// 解析库名；无法识别时返回 InvalidMetadata 错误而不 panic。
    pub fn parse(coordinate: &str) -> Result<Self> {
        let coordinate = coordinate.trim();
        if coordinate.is_empty() {
            return Err(CoreError::invalid_metadata("Maven 坐标为空"));
        }

        let (base, extension) = match coordinate.split_once('@') {
            Some((base, extension)) if !extension.is_empty() => (base, extension.to_string()),
            Some((base, _)) => (base, "jar".to_string()),
            None => (coordinate, "jar".to_string()),
        };

        let parts: Vec<&str> = base.split(':').collect();
        let (group, artifact, version, classifier) = match parts.as_slice() {
            [group, artifact, version] => (*group, *artifact, *version, None),
            [group, artifact, version, classifier] => {
                (*group, *artifact, *version, Some(*classifier))
            }
            _ => {
                return Err(CoreError::invalid_metadata(format!(
                    "无法解析 Maven 坐标：{coordinate}"
                )));
            }
        };

        for (label, value) in [
            ("group", group),
            ("artifact", artifact),
            ("version", version),
        ] {
            if value.trim().is_empty() {
                return Err(CoreError::invalid_metadata(format!(
                    "Maven 坐标 {coordinate} 的 {label} 为空"
                )));
            }
        }

        Ok(Self {
            group: group.to_string(),
            artifact: artifact.to_string(),
            version: version.to_string(),
            classifier: classifier
                .filter(|value| !value.is_empty())
                .map(str::to_string),
            extension,
        })
    }

    /// 仓库内的目录部分，例如 org/lwjgl/lwjgl。
    pub fn directory(&self) -> String {
        format!("{}/{}", self.group.replace('.', "/"), self.artifact)
    }

    /// 文件名，例如 lwjgl-3.3.3-natives-windows.jar。
    pub fn file_name(&self) -> String {
        match &self.classifier {
            Some(classifier) => format!(
                "{}-{}-{}.{}",
                self.artifact, self.version, classifier, self.extension
            ),
            None => format!("{}-{}.{}", self.artifact, self.version, self.extension),
        }
    }

    /// 相对仓库根的完整路径。
    pub fn path(&self) -> String {
        format!("{}/{}/{}", self.directory(), self.version, self.file_name())
    }
}

/// 切分旧版 minecraftArguments（以空白分隔）。
pub fn split_legacy_arguments(input: &str) -> Vec<String> {
    input.split_whitespace().map(str::to_string).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::Arch;

    fn windows() -> OsEnvironment {
        OsEnvironment::new(OsName::Windows, Arch::X86_64)
    }

    fn macos() -> OsEnvironment {
        OsEnvironment::new(OsName::Osx, Arch::Aarch64)
    }

    const MANIFEST_JSON: &str = r#"{
        "latest": { "release": "1.21.4", "snapshot": "25w02a" },
        "versions": [
            {
                "id": "1.21.4",
                "type": "release",
                "url": "https://piston-meta.mojang.com/v1/packages/sha1/1.21.4.json",
                "time": "2024-12-03T10:12:34+00:00",
                "releaseTime": "2024-12-03T10:12:34+00:00",
                "sha1": "0d61c2b8a7c2c5a0d4c2f2a0d0c0b0a090807060",
                "complianceLevel": 1
            },
            {
                "id": "25w02a",
                "type": "snapshot",
                "url": "https://piston-meta.mojang.com/v1/packages/sha2/25w02a.json",
                "time": "2025-01-08T12:00:00+00:00",
                "releaseTime": "2025-01-08T12:00:00+00:00"
            }
        ]
    }"#;

    const VERSION_JSON: &str = r#"{
        "id": "1.21.4",
        "type": "release",
        "mainClass": "net.minecraft.client.main.Main",
        "minimumLauncherVersion": 21,
        "assets": "17",
        "assetIndex": {
            "id": "17",
            "sha1": "deadbeef",
            "size": 123456,
            "totalSize": 987654,
            "url": "https://piston-meta.mojang.com/v1/packages/17/17.json"
        },
        "downloads": {
            "client": {
                "sha1": "client-sha1",
                "size": 26000000,
                "url": "https://piston-data.mojang.com/v1/objects/client/client.jar"
            },
            "server": {
                "sha1": "server-sha1",
                "size": 53000000,
                "url": "https://piston-data.mojang.com/v1/objects/server/server.jar"
            }
        },
        "javaVersion": { "component": "java-runtime-delta", "majorVersion": 21 },
        "libraries": [
            {
                "name": "org.lwjgl:lwjgl:3.3.3",
                "downloads": {
                    "artifact": {
                        "path": "org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3.jar",
                        "sha1": "lwjgl-sha1",
                        "size": 1000,
                        "url": "https://libraries.minecraft.net/org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3.jar"
                    },
                    "classifiers": {
                        "natives-windows": {
                            "path": "org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3-natives-windows.jar",
                            "sha1": "natives-sha1",
                            "size": 2000,
                            "url": "https://libraries.minecraft.net/org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3-natives-windows.jar"
                        }
                    }
                },
                "natives": { "windows": "natives-windows" }
            },
            {
                "name": "org.lwjgl:lwjgl:3.3.3:natives-macos",
                "rules": [{ "action": "allow", "os": { "name": "osx" } }]
            },
            {
                "name": "com.example:legacy:1.0",
                "url": "https://maven.example.com/"
            }
        ],
        "arguments": {
            "game": [
                "--username",
                "player",
                { "rules": [{ "action": "allow", "os": { "name": "windows" } }], "value": ["--win-only"] },
                { "rules": [{ "action": "allow", "features": { "has_custom_resolution": true } }], "value": "--resolution" }
            ],
            "jvm": [
                "-Djava.library.path=natives",
                { "rules": [{ "action": "allow", "os": { "arch": "x86_64" } }], "value": "-XX:+UseG1GC" }
            ]
        }
    }"#;

    #[test]
    fn parse_version_manifest_v2() {
        let manifest: VersionManifestV2 =
            serde_json::from_str(MANIFEST_JSON).expect("版本清单应可解析");

        assert_eq!(manifest.latest.release, "1.21.4");
        assert_eq!(manifest.latest.snapshot, "25w02a");
        assert_eq!(manifest.versions.len(), 2);

        let release = manifest.latest_release().expect("应能定位 latest.release");
        assert_eq!(release.id, "1.21.4");
        assert_eq!(release.version_type, Some(VersionType::Release));
        assert_eq!(release.compliance_level, Some(1));
        assert!(manifest.latest_snapshot().is_some());
        assert_eq!(manifest.releases().count(), 1);
        assert!(manifest.find("1.21.4").is_some());
        assert!(manifest.find("missing").is_none());
    }

    #[test]
    fn parse_version_info_with_arguments_and_libraries() {
        let info: VersionInfo = serde_json::from_str(VERSION_JSON).expect("版本 JSON 应可解析");

        assert_eq!(info.id, "1.21.4");
        assert_eq!(info.main_class, "net.minecraft.client.main.Main");
        assert_eq!(info.required_java_major(), Some(21));
        assert_eq!(info.asset_index_id(), "17");
        assert_eq!(
            info.asset_index.as_ref().map(|index| index.id.as_str()),
            Some("17")
        );
        assert_eq!(
            info.asset_index.as_ref().and_then(|index| index.total_size),
            Some(987654)
        );
        assert!(info.client_download().is_some());
        assert_eq!(info.libraries.len(), 3);

        let arguments = info.arguments.as_ref().expect("应解析出 arguments");
        assert_eq!(arguments.game.len(), 4);
        assert_eq!(arguments.jvm.len(), 2);

        let environment = windows();
        assert_eq!(
            info.game_arguments(&environment),
            vec![
                "--username".to_string(),
                "player".to_string(),
                "--win-only".to_string()
            ]
        );
        assert_eq!(
            info.jvm_arguments(&environment),
            vec![
                "-Djava.library.path=natives".to_string(),
                "-XX:+UseG1GC".to_string()
            ]
        );

        let with_resolution = environment
            .clone()
            .with_feature("has_custom_resolution", true);
        assert!(info
            .game_arguments(&with_resolution)
            .contains(&"--resolution".to_string()));

        let mac = macos();
        assert_eq!(info.game_arguments(&mac).len(), 2);
        assert_eq!(
            info.jvm_arguments(&mac),
            vec!["-Djava.library.path=natives"]
        );
    }

    #[test]
    fn library_rules_filter_by_os() {
        let info: VersionInfo = serde_json::from_str(VERSION_JSON).expect("版本 JSON 应可解析");
        let allowed_on_windows = info.allowed_libraries(&windows());

        assert!(allowed_on_windows
            .iter()
            .all(|library| !library.name.ends_with("natives-macos")));
        assert!(!allowed_on_windows
            .iter()
            .any(|library| library.name.ends_with("natives-macos")));
        assert!(info
            .allowed_libraries(&macos())
            .iter()
            .any(|library| library.name.ends_with("natives-macos")));
    }

    #[test]
    fn library_native_classifier_and_downloads() {
        let info: VersionInfo = serde_json::from_str(VERSION_JSON).expect("版本 JSON 应可解析");
        let lwjgl = info
            .libraries
            .iter()
            .find(|library| library.name == "org.lwjgl:lwjgl:3.3.3")
            .expect("应存在 lwjgl 库");

        assert!(lwjgl.is_allowed(&windows()));
        assert_eq!(
            lwjgl.native_classifier(&windows()).as_deref(),
            Some("natives-windows")
        );
        assert!(lwjgl.native_artifact(&macos()).is_none());
        assert_eq!(
            lwjgl.artifact_url().as_deref(),
            Some("https://libraries.minecraft.net/org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3.jar")
        );
        let coordinate = lwjgl.coordinate().expect("lwjgl 坐标应可解析");
        assert_eq!(coordinate.path(), "org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3.jar");

        let legacy = info
            .libraries
            .iter()
            .find(|library| library.name == "com.example:legacy:1.0")
            .expect("应存在旧式库");
        assert_eq!(
            legacy.artifact_url().as_deref(),
            Some("https://maven.example.com/com/example/legacy/1.0/legacy-1.0.jar")
        );
    }

    #[test]
    fn natives_arch_placeholder_is_replaced() {
        let library: Library = serde_json::from_value(serde_json::json!({
            "name": "org.example:native:1.0",
            "natives": {
                "windows": format!("natives-windows-{}", NATIVES_ARCH_PLACEHOLDER)
            }
        }))
        .expect("natives 库应可解析");

        assert_eq!(
            library.native_classifier(&windows()).as_deref(),
            Some("natives-windows-64")
        );
        assert_eq!(
            library
                .native_classifier(&OsEnvironment::new(OsName::Windows, Arch::X86))
                .as_deref(),
            Some("natives-windows-32")
        );
        assert_eq!(
            library
                .native_classifier(&OsEnvironment::new(OsName::Windows, Arch::Aarch64))
                .as_deref(),
            Some("natives-windows-64")
        );
    }

    #[test]
    fn arguments_bare_array_is_treated_as_game() {
        let arguments: Arguments =
            serde_json::from_str(r#"["--demo", "--quickPlay"]"#).expect("数组写法应兼容");

        assert_eq!(arguments.game.len(), 2);
        assert!(arguments.jvm.is_empty());
        assert_eq!(
            arguments.game_args(&windows()),
            vec!["--demo".to_string(), "--quickPlay".to_string()]
        );
    }

    #[test]
    fn legacy_minecraft_arguments_are_split() {
        let info: VersionInfo = serde_json::from_str(
            r#"{"id":"1.5.2","minecraftArguments":"--username player --gameDir . --assetsDir assets"}"#,
        )
        .expect("旧版版本 JSON 应可解析");

        assert_eq!(
            info.game_arguments(&windows()),
            vec![
                "--username".to_string(),
                "player".to_string(),
                "--gameDir".to_string(),
                ".".to_string(),
                "--assetsDir".to_string(),
                "assets".to_string()
            ]
        );
        assert!(info.jvm_arguments(&windows()).is_empty());
    }

    #[test]
    fn structured_arguments_win_over_legacy_string() {
        let info: VersionInfo = serde_json::from_str(
            r#"{"arguments":{"game":["--from-arguments"]},"minecraftArguments":"--legacy"}"#,
        )
        .expect("混合写法应可解析");

        assert_eq!(
            info.game_arguments(&windows()),
            vec!["--from-arguments".to_string()]
        );
    }

    #[test]
    fn maven_coordinates() {
        let plain = MavenCoordinate::parse("org.lwjgl:lwjgl:3.3.3").expect("合法坐标");
        assert_eq!(plain.path(), "org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3.jar");

        let native =
            MavenCoordinate::parse("org.lwjgl:lwjgl:3.3.3:natives-windows").expect("合法坐标");
        assert_eq!(
            native.path(),
            "org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3-natives-windows.jar"
        );

        let forge = MavenCoordinate::parse("net.minecraftforge:forge:1.20.1-47.2.0:universal")
            .expect("合法坐标");
        assert_eq!(
            forge.path(),
            "net/minecraftforge/forge/1.20.1-47.2.0/forge-1.20.1-47.2.0-universal.jar"
        );

        let zipped = MavenCoordinate::parse("com.example:mod:1.0@zip").expect("合法坐标");
        assert_eq!(zipped.path(), "com/example/mod/1.0/mod-1.0.zip");

        assert!(MavenCoordinate::parse("bad").is_err());
        assert!(MavenCoordinate::parse("a::b").is_err());
        assert!(MavenCoordinate::parse("   ").is_err());
    }

    #[test]
    fn missing_fields_do_not_break_parsing() {
        let info: VersionInfo = serde_json::from_str("{}").expect("空对象应可解析");
        assert!(info.id.is_empty());
        assert!(info.libraries.is_empty());
        assert!(info.arguments.is_none());
        assert_eq!(info.asset_index_id(), "legacy");
        assert_eq!(info.required_java_major(), None);
        assert!(info.game_arguments(&windows()).is_empty());
        assert!(info.allowed_libraries(&windows()).is_empty());
        assert!(info.downloads.client.is_none());
    }

    #[test]
    fn unknown_version_type_is_preserved() {
        let manifest: VersionManifestV2 = serde_json::from_str(
            r#"{"versions":[{"id":"custom","type":"third_party","url":"u"}]}"#,
        )
        .expect("未知类型应可解析");

        let version = manifest.find("custom").expect("应存在版本");
        assert_eq!(
            version.version_type,
            Some(VersionType::Other("third_party".to_string()))
        );
        assert_eq!(manifest.releases().count(), 0);
    }

    #[test]
    fn conflict_key_ignores_version_but_keeps_classifier() {
        let first: Library =
            serde_json::from_str(r#"{"name":"org.lwjgl:lwjgl:3.3.3"}"#).expect("库应可解析");
        let second: Library =
            serde_json::from_str(r#"{"name":"org.lwjgl:lwjgl:3.3.4"}"#).expect("库应可解析");
        let native: Library =
            serde_json::from_str(r#"{"name":"org.lwjgl:lwjgl:3.3.4:natives-windows"}"#)
                .expect("库应可解析");

        assert_eq!(first.conflict_key(), second.conflict_key());
        assert_ne!(first.conflict_key(), native.conflict_key());
        assert!(native.is_native_classifier_library());
        assert!(!first.is_native_classifier_library());
        assert_eq!(native.classifier().as_deref(), Some("natives-windows"));
    }

    #[test]
    fn classifier_url_falls_back_to_repository_base() {
        let library: Library = serde_json::from_str(
            r#"{
                "name": "org.example:native:1.0:natives-windows",
                "url": "https://maven.example.com/"
            }"#,
        )
        .expect("库应可解析");

        assert_eq!(
            library.classifier_url("natives-windows").as_deref(),
            Some("https://maven.example.com/org/example/native/1.0/native-1.0-natives-windows.jar")
        );
    }
}
