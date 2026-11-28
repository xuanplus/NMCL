//! Forge / NeoForge 安装器描述与 Processor 参数解析。
//!
//! 安装器 JSON 的 data 值有两种形态：普通字符串，或 { client, server } 对象；
//! Processor 参数里既可能引用 {DATA_KEY}，也可能直接写 [maven:...] 坐标。
//! 这里只负责纯解析/替换，实际下载与 java 进程执行由 launcher-app 完成。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer};
use serde_json::Value;

use crate::error::{CoreError, Result};
use crate::manifest::{Library, MavenCoordinate};
use crate::ModLoaderKind;

/// data 字典中的一个值。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallDataValue {
    Single(String),
    Sided {
        client: Option<String>,
        server: Option<String>,
    },
}

impl InstallDataValue {
    pub fn for_side(&self, side: &str) -> Option<&str> {
        match self {
            Self::Single(value) => Some(value.as_str()),
            Self::Sided { client, server } => {
                if side.eq_ignore_ascii_case("client") {
                    client.as_deref()
                } else {
                    server.as_deref()
                }
            }
        }
    }
}

impl<'de> Deserialize<'de> for InstallDataValue {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        match value {
            Value::String(text) => Ok(Self::Single(text)),
            Value::Object(map) => Ok(Self::Sided {
                client: map
                    .get("client")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                server: map
                    .get("server")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            }),
            other => Err(serde::de::Error::custom(format!(
                "安装器 data 值不是字符串或 side 对象：{other}"
            ))),
        }
    }
}

/// install_profile.json。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallProfile {
    #[serde(default)]
    pub spec: u32,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub minecraft: Option<String>,
    #[serde(default)]
    pub data: BTreeMap<String, InstallDataValue>,
    #[serde(default)]
    pub processors: Vec<Processor>,
    #[serde(default)]
    pub libraries: Vec<Library>,
}

/// 一个 Processor 任务。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Processor {
    #[serde(default)]
    pub sides: Vec<String>,
    #[serde(default)]
    pub jar: String,
    #[serde(default)]
    pub classpath: Vec<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub outputs: BTreeMap<String, String>,
}

impl Processor {
    /// 未指定 sides 表示两端都执行；否则只执行包含当前 side 的任务。
    pub fn runs_for(&self, side: &str) -> bool {
        self.sides.is_empty()
            || self
                .sides
                .iter()
                .any(|value| value.eq_ignore_ascii_case(side))
    }
}

/// 安装时使用的绝对路径上下文。
#[derive(Debug, Clone)]
pub struct InstallerPaths {
    pub root: PathBuf,
    pub libraries: PathBuf,
    pub installer: PathBuf,
    pub extracted: PathBuf,
    pub minecraft_jar: PathBuf,
    pub minecraft_version: String,
}

impl InstallerPaths {
    pub fn new(
        root: impl Into<PathBuf>,
        installer: impl Into<PathBuf>,
        extracted: impl Into<PathBuf>,
        minecraft_jar: impl Into<PathBuf>,
        minecraft_version: impl Into<String>,
    ) -> Self {
        let root = root.into();
        Self {
            libraries: root.join("libraries"),
            root,
            installer: installer.into(),
            extracted: extracted.into(),
            minecraft_jar: minecraft_jar.into(),
            minecraft_version: minecraft_version.into(),
        }
    }
}

/// 解析 data 字典为当前 side 的绝对路径/字面量。
pub fn resolve_data(
    profile: &InstallProfile,
    side: &str,
    paths: &InstallerPaths,
) -> Result<BTreeMap<String, String>> {
    let mut resolved = BTreeMap::new();
    for (key, value) in &profile.data {
        let Some(raw) = value.for_side(side) else {
            continue;
        };
        resolved.insert(
            key.clone(),
            resolve_token(raw, paths).map_err(|error| {
                CoreError::invalid_config(
                    "install_profile.json",
                    format!("data[{key}] 解析失败：{error}"),
                )
            })?,
        );
    }
    Ok(resolved)
}

/// 解析单个 [maven:...] 或 /data/... 或普通字面量。
pub fn resolve_token(raw: &str, paths: &InstallerPaths) -> Result<String> {
    let trimmed = raw.trim();
    if let Some(inner) = trimmed
        .strip_prefix('[')
        .and_then(|value| value.strip_suffix(']'))
    {
        let inner = inner.strip_prefix("maven:").unwrap_or(inner);
        if inner.matches(':').count() >= 2 {
            let coordinate = MavenCoordinate::parse(inner)?;
            return Ok(paths
                .libraries
                .join(coordinate.path())
                .to_string_lossy()
                .into_owned());
        }
    }
    if let Some(relative) = trimmed.strip_prefix("/data/") {
        return Ok(paths
            .extracted
            .join(relative)
            .to_string_lossy()
            .into_owned());
    }
    Ok(raw.to_string())
}

/// 替换 Processor 参数中的占位符、Maven 坐标与内嵌 data 路径。
pub fn resolve_processor_args(
    processor: &Processor,
    data: &BTreeMap<String, String>,
    side: &str,
    paths: &InstallerPaths,
) -> Result<Vec<String>> {
    let mut resolved = Vec::with_capacity(processor.args.len());
    for arg in &processor.args {
        let mut value = arg.clone();
        for (key, replacement) in data {
            value = value.replace(&format!("{{{key}}}"), replacement);
        }
        value = value
            .replace("{ROOT}", &paths.root.to_string_lossy())
            .replace("{INSTALLER}", &paths.installer.to_string_lossy())
            .replace("{MINECRAFT_JAR}", &paths.minecraft_jar.to_string_lossy())
            .replace("{SIDE}", side)
            .replace("{MINECRAFT_VERSION}", &paths.minecraft_version)
            .replace("{LIBRARY_DIR}", &paths.libraries.to_string_lossy());
        value = replace_maven_tokens(&value, paths)?;
        resolved.push(value);
    }
    Ok(resolved)
}

fn replace_maven_tokens(value: &str, paths: &InstallerPaths) -> Result<String> {
    let mut output = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(start) = rest.find('[') {
        output.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find(']') else {
            output.push_str(&rest[start..]);
            return Ok(output);
        };
        let inner = &after[..end];
        let coordinate_text = inner.strip_prefix("maven:").unwrap_or(inner);
        if coordinate_text.matches(':').count() >= 2 {
            match MavenCoordinate::parse(coordinate_text) {
                Ok(coordinate) => {
                    output.push_str(&paths.libraries.join(coordinate.path()).to_string_lossy());
                }
                Err(_) => output.push_str(&rest[start..start + end + 2]),
            }
        } else {
            output.push_str(&rest[start..start + end + 2]);
        }
        rest = &after[end + 1..];
    }
    output.push_str(rest);
    Ok(output)
}

/// Processor classpath 中的文件绝对路径；processor.jar 未出现在 classpath 时补到最前。
pub fn processor_classpath(processor: &Processor, libraries: &Path) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    if !processor.jar.trim().is_empty() {
        let coordinate = MavenCoordinate::parse(&processor.jar)?;
        paths.push(libraries.join(coordinate.path()));
    }
    for entry in &processor.classpath {
        let coordinate = MavenCoordinate::parse(entry)?;
        let path = libraries.join(coordinate.path());
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    Ok(paths)
}

/// Processor 主类：从 processor jar 的 MANIFEST.MF 读取 Main-Class。
pub fn main_class_from_manifest(manifest: &str) -> Option<String> {
    for line in manifest.lines() {
        let trimmed = line.trim_end_matches('\r');
        if let Some(rest) = trimmed.strip_prefix("Main-Class:") {
            let value = rest.trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

/// Forge/NeoForge 安装后的实际版本 id。
pub fn loader_profile_id(
    kind: ModLoaderKind,
    minecraft_version: &str,
    loader_version: &str,
) -> Result<String> {
    let loader = loader_version.trim();
    if loader.is_empty() {
        return Err(CoreError::invalid_config("loader", "加载器版本不能为空"));
    }
    match kind {
        ModLoaderKind::Forge => {
            let loader = loader
                .strip_prefix(&format!("{minecraft_version}-"))
                .unwrap_or(loader);
            Ok(format!("{minecraft_version}-forge-{loader}"))
        }
        ModLoaderKind::NeoForge => Ok(format!("neoforge-{loader}")),
        other => Err(CoreError::invalid_config(
            "loader",
            format!("{} 不需要 Forge 安装器", other.display_name()),
        )),
    }
}

/// 下载后的 profile/version 打包结果。
#[derive(Debug, Clone)]
pub struct InstallerBundle {
    pub profile: InstallProfile,
    pub version: crate::manifest::VersionInfo,
    pub version_id: String,
}

/// 校验安装器元数据是否完整。
pub fn validate_bundle(bundle: &InstallerBundle) -> Result<()> {
    if bundle.profile.version.trim().is_empty() {
        return Err(CoreError::invalid_metadata("安装器 profile 缺少 version"));
    }
    if bundle.version.id.trim().is_empty() {
        return Err(CoreError::invalid_metadata("安装器 version.json 缺少 id"));
    }
    if bundle.version.main_class.trim().is_empty() {
        return Err(CoreError::invalid_metadata(
            "安装器 version.json 缺少 mainClass",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths() -> InstallerPaths {
        InstallerPaths::new(
            "C:/nmcl/.p2-data",
            "C:/cache/neoforge-installer.jar",
            "C:/cache/installer-data/neoforge",
            "C:/nmcl/.p2-data/versions/1.21.4/1.21.4.jar",
            "1.21.4",
        )
    }

    #[test]
    fn parses_sided_data_and_filters_sides() {
        let profile: InstallProfile = serde_json::from_value(serde_json::json!({
            "spec": 1,
            "version": "neoforge-21.4.161",
            "data": {
                "BINPATCH": {"client": "/data/client.lzma", "server": "/data/server.lzma"},
                "MAPPINGS": {"client": "[net.neoforged:neoform:1.21.4:mappings@txt]", "server": "[x:y:1]"},
                "MCP_VERSION": "1.21.4-20241203.161809"
            },
            "processors": [
                {"sides":["server"],"jar":"a:b:1","args":["client"]},
                {"sides":["client"],"jar":"a:b:1","args":["client"]},
                {"jar":"a:b:1","args":["both"]}
            ],
            "libraries": []
        }))
        .expect("profile");
        let data = resolve_data(&profile, "client", &paths()).expect("data");
        assert!(Path::new(data.get("BINPATCH").unwrap()).ends_with("client.lzma"));
        assert!(data["MAPPINGS"].ends_with("neoform-1.21.4-mappings.txt"));
        let active: Vec<_> = profile
            .processors
            .iter()
            .filter(|processor| processor.runs_for("client"))
            .collect();
        assert_eq!(active.len(), 2);
        assert_eq!(active[0].args, vec!["client"]);
        assert_eq!(active[1].args, vec!["both"]);
    }

    #[test]
    fn replaces_placeholders_and_inline_maven_coordinates() {
        let paths = paths();
        let processor = Processor {
            sides: vec![],
            jar: "net.neoforged.installertools:installertools:2.1.2".into(),
            classpath: vec!["net.neoforged.installertools:installertools:2.1.2".into()],
            args: vec![
                "--input".into(),
                "[maven:net.minecraft:client:1.21.4:unpacked]".into(),
                "--output".into(),
                "{ROOT}/libraries/out.jar".into(),
                "--side".into(),
                "{SIDE}".into(),
                "--mc".into(),
                "{MINECRAFT_JAR}".into(),
                "--installer".into(),
                "{INSTALLER}".into(),
            ],
            outputs: BTreeMap::new(),
        };
        let args =
            resolve_processor_args(&processor, &BTreeMap::new(), "client", &paths).expect("args");
        assert!(args[1].ends_with("client-1.21.4-unpacked.jar"));
        assert!(args[3].ends_with("out.jar"));
        assert_eq!(args[5], "client");
        assert!(args[7].ends_with("1.21.4.jar"));
        assert!(args[9].ends_with("neoforge-installer.jar"));
    }

    #[test]
    fn maven_and_profile_helpers() {
        let coordinate = MavenCoordinate::parse("net.neoforged:neoform:1.21.4@zip").expect("coord");
        assert_eq!(coordinate.extension, "zip");
        assert_eq!(
            coordinate.path(),
            "net/neoforged/neoform/1.21.4/neoform-1.21.4.zip"
        );
        assert_eq!(
            loader_profile_id(ModLoaderKind::Forge, "1.21.4", "54.1.22").unwrap(),
            "1.21.4-forge-54.1.22"
        );
        assert_eq!(
            loader_profile_id(ModLoaderKind::Forge, "1.21.4", "1.21.4-54.1.22").unwrap(),
            "1.21.4-forge-54.1.22"
        );
        assert_eq!(
            loader_profile_id(ModLoaderKind::NeoForge, "1.21.4", "21.4.161").unwrap(),
            "neoforge-21.4.161"
        );
        assert!(loader_profile_id(ModLoaderKind::Fabric, "1.21.4", "0.20.1").is_err());
    }

    #[test]
    fn reads_main_class_from_manifest() {
        let manifest =
            "Manifest-Version: 1.0\r\nMain-Class: net.neoforged.installertools.Main\r\n\r\n";
        assert_eq!(
            main_class_from_manifest(manifest).as_deref(),
            Some("net.neoforged.installertools.Main")
        );
        assert!(main_class_from_manifest("Manifest-Version: 1.0").is_none());
    }
}
