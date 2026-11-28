//! Modrinth 整合包索引解析、客户端文件筛选与 overrides 安全解压。
//!
//! 本模块只做本地、可单测的纯逻辑；下载、事件与实例创建由 launcher-app 负责。

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use sha2::Sha512;
use zip::ZipArchive;

use crate::error::{CoreError, Result};
use crate::instance::ModLoaderKind;

/// 整合包根目录下的索引文件名。
pub const MRPACK_INDEX: &str = "modrinth.index.json";

/// 一个 mrpack 的文件索引。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MrpackIndex {
    pub format_version: u32,
    #[serde(default = "default_game")]
    pub game: String,
    #[serde(default)]
    pub version_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub files: Vec<MrpackFile>,
    #[serde(default)]
    pub dependencies: BTreeMap<String, String>,
}

fn default_game() -> String {
    "minecraft".to_string()
}

/// 整合包声明的加载器与版本。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MrpackLoader {
    pub kind: ModLoaderKind,
    pub version: String,
}

impl MrpackIndex {
    /// 校验格式版本与依赖，并返回下载文件列表。
    pub fn validate(&self) -> Result<()> {
        if self.format_version != 1 {
            return Err(CoreError::invalid_metadata(format!(
                "不支持的 mrpack formatVersion：{}",
                self.format_version
            )));
        }
        if self.game != "minecraft" {
            return Err(CoreError::invalid_metadata(format!(
                "不支持的整合包游戏类型：{}",
                self.game
            )));
        }
        if self.minecraft_version().is_none() {
            return Err(CoreError::invalid_metadata(
                "整合包 dependencies 缺少 minecraft 版本".to_string(),
            ));
        }
        for file in &self.files {
            validate_relative_path(&file.path)?;
        }
        Ok(())
    }

    pub fn minecraft_version(&self) -> Option<&str> {
        self.dependencies
            .get("minecraft")
            .map(String::as_str)
            .filter(|value| !value.trim().is_empty())
    }

    /// 从 dependencies 推导加载器；无加载器时返回 None（纯原版整合包）。
    pub fn loader(&self) -> Option<MrpackLoader> {
        let candidates = [
            ("fabric-loader", ModLoaderKind::Fabric),
            ("quilt-loader", ModLoaderKind::Quilt),
            ("neoforge", ModLoaderKind::NeoForge),
            ("forge", ModLoaderKind::Forge),
        ];
        for (key, kind) in candidates {
            if let Some(version) = self
                .dependencies
                .get(key)
                .map(|value| value.trim())
                .filter(|value| !value.is_empty())
            {
                return Some(MrpackLoader {
                    kind,
                    version: version.to_string(),
                });
            }
        }
        None
    }

    /// 仅客户端需要或允许的文件；纯服务端文件被过滤。
    pub fn client_files(&self) -> Vec<&MrpackFile> {
        self.files
            .iter()
            .filter(|file| file.client_supported())
            .collect()
    }

    pub fn display_name(&self) -> String {
        if self.name.trim().is_empty() {
            "Modrinth 整合包".to_string()
        } else {
            self.name.trim().to_string()
        }
    }
}

/// 整合包中的一个下载条目。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MrpackFile {
    pub path: String,
    #[serde(default)]
    pub hashes: BTreeMap<String, String>,
    #[serde(default)]
    pub env: MrpackEnv,
    #[serde(default)]
    pub downloads: Vec<String>,
    #[serde(default)]
    pub file_size: u64,
}

impl MrpackFile {
    /// env.client 缺省视为 required；只有显式 unsupported 才跳过。
    pub fn client_supported(&self) -> bool {
        !matches!(
            self.env.client.as_deref(),
            Some(value) if value.eq_ignore_ascii_case("unsupported")
        )
    }

    pub fn download_url(&self) -> Option<&str> {
        self.downloads
            .first()
            .map(String::as_str)
            .filter(|url| url.starts_with("https://") || url.starts_with("http://"))
    }

    pub fn sha1(&self) -> Option<&str> {
        self.hashes.get("sha1").map(String::as_str)
    }

    pub fn sha512(&self) -> Option<&str> {
        self.hashes.get("sha512").map(String::as_str)
    }
}

/// 客户端/服务端支持信息。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct MrpackEnv {
    #[serde(default)]
    pub client: Option<String>,
    #[serde(default)]
    pub server: Option<String>,
}

/// 读取压缩包中的索引。
pub fn read_index(archive: &Path) -> Result<MrpackIndex> {
    let file = fs::File::open(archive).map_err(|error| CoreError::io(archive, error))?;
    let mut zip = ZipArchive::new(file)
        .map_err(|error| CoreError::invalid_metadata(format!("读取整合包失败：{error}")))?;
    let mut entry = zip
        .by_name(MRPACK_INDEX)
        .map_err(|_| CoreError::invalid_metadata(format!("整合包缺少根目录 {MRPACK_INDEX}")))?;
    let mut bytes = Vec::new();
    entry.read_to_end(&mut bytes).map_err(|error| {
        CoreError::invalid_metadata(format!("读取 {MRPACK_INDEX} 失败：{error}"))
    })?;
    parse_index(&bytes)
}

/// 解析索引 JSON 并校验格式。
pub fn parse_index(bytes: &[u8]) -> Result<MrpackIndex> {
    let index: MrpackIndex = serde_json::from_slice(bytes).map_err(|error| {
        CoreError::invalid_metadata(format!("解析 {MRPACK_INDEX} 失败：{error}"))
    })?;
    index.validate()?;
    Ok(index)
}

/// 只允许相对、无父目录穿越的路径。
pub fn validate_relative_path(value: &str) -> Result<PathBuf> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(CoreError::invalid_metadata(
            "整合包文件路径为空".to_string(),
        ));
    }
    if trimmed.contains('\\') {
        return Err(CoreError::invalid_metadata(format!(
            "整合包路径包含反斜杠：{value}"
        )));
    }
    let path = Path::new(trimmed);
    for component in path.components() {
        match component {
            Component::Normal(_) | Component::CurDir => {}
            _ => {
                return Err(CoreError::invalid_metadata(format!(
                    "不安全的整合包路径：{value}"
                )))
            }
        }
    }
    Ok(path.to_path_buf())
}

fn validate_path_components(path: &Path) -> Result<PathBuf> {
    for component in path.components() {
        match component {
            Component::Normal(_) | Component::CurDir => {}
            _ => {
                return Err(CoreError::invalid_metadata(format!(
                    "不安全的整合包路径：{}",
                    path.display()
                )))
            }
        }
    }
    Ok(path.to_path_buf())
}

/// 校验文件 SHA1 / SHA512；缺失的哈希视为通过。
pub fn verify_file_hashes(path: &Path, file: &MrpackFile) -> Result<bool> {
    let mut reader = fs::File::open(path).map_err(|error| CoreError::io(path, error))?;
    let mut sha1 = Sha1::new();
    let mut sha512 = Sha512::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = std::io::Read::read(&mut reader, &mut buffer)
            .map_err(|error| CoreError::io(path, error))?;
        if read == 0 {
            break;
        }
        sha1.update(&buffer[..read]);
        sha512.update(&buffer[..read]);
    }
    let sha1_actual = to_hex(&sha1.finalize());
    let sha512_actual = to_hex(&sha512.finalize());
    if let Some(expected) = file.sha1() {
        if !expected.eq_ignore_ascii_case(&sha1_actual) {
            return Ok(false);
        }
    }
    if let Some(expected) = file.sha512() {
        if !expected.eq_ignore_ascii_case(&sha512_actual) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// 递归解压 overrides/ 与 client-overrides/ 到游戏目录；client 覆盖优先生效。
pub fn extract_overrides(archive: &Path, game_dir: &Path) -> Result<usize> {
    let file = fs::File::open(archive).map_err(|error| CoreError::io(archive, error))?;
    let mut zip = ZipArchive::new(file)
        .map_err(|error| CoreError::invalid_metadata(format!("读取整合包失败：{error}")))?;
    let mut written = 0usize;
    for pass in ["overrides", "client-overrides"] {
        for index in 0..zip.len() {
            let mut entry = zip.by_index(index).map_err(|error| {
                CoreError::invalid_metadata(format!("读取整合包条目失败：{error}"))
            })?;
            if entry.is_dir() {
                continue;
            }
            let Some(path) = entry.enclosed_name() else {
                continue;
            };
            let Some(relative) = path.strip_prefix(pass).ok() else {
                continue;
            };
            let relative = validate_path_components(relative)?;
            if relative.as_os_str().is_empty() {
                continue;
            }
            let destination = game_dir.join(&relative);
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent).map_err(|error| CoreError::io(parent, error))?;
            }
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).map_err(|error| {
                CoreError::invalid_metadata(format!("读取 overrides 失败：{error}"))
            })?;
            fs::write(&destination, bytes).map_err(|error| CoreError::io(&destination, error))?;
            written += 1;
        }
    }
    Ok(written)
}

/// 生成实例导出为 mrpack 所需的依赖表。
pub fn dependencies_for(
    minecraft_version: &str,
    loader: ModLoaderKind,
    loader_version: Option<&str>,
) -> BTreeMap<String, String> {
    let mut dependencies = BTreeMap::new();
    dependencies.insert("minecraft".to_string(), minecraft_version.to_string());
    if let Some(version) = loader_version.filter(|value| !value.trim().is_empty()) {
        let key = match loader {
            ModLoaderKind::Fabric => Some("fabric-loader"),
            ModLoaderKind::Quilt => Some("quilt-loader"),
            ModLoaderKind::Forge => Some("forge"),
            ModLoaderKind::NeoForge => Some("neoforge"),
            _ => None,
        };
        if let Some(key) = key {
            dependencies.insert(key.to_string(), version.to_string());
        }
    }
    dependencies
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn sample() -> MrpackIndex {
        parse_index(
            br#"{
                "formatVersion": 1,
                "game": "minecraft",
                "versionId": "1.0.0",
                "name": "Test Pack",
                "summary": "demo",
                "files": [
                    {"path":"mods/a.jar","hashes":{"sha1":"aa","sha512":"bb"},"downloads":["https://cdn.example/a.jar"],"fileSize":10},
                    {"path":"mods/server.jar","env":{"client":"unsupported"},"downloads":["https://cdn.example/server.jar"]},
                    {"path":"resourcepacks/opt.jar","env":{"client":"optional"},"downloads":["https://cdn.example/opt.jar"]}
                ],
                "dependencies":{"minecraft":"1.21.4","fabric-loader":"0.16.0"}
            }"#,
        )
        .expect("解析")
    }

    #[test]
    fn derives_loader_and_filters_server_only_files() {
        let index = sample();
        assert_eq!(index.minecraft_version(), Some("1.21.4"));
        let loader = index.loader().expect("加载器");
        assert_eq!(loader.kind, ModLoaderKind::Fabric);
        assert_eq!(loader.version, "0.16.0");
        assert_eq!(index.client_files().len(), 2);
        assert_eq!(index.display_name(), "Test Pack");
        assert!(index.files[0].sha1().is_some());
    }

    #[test]
    fn rejects_path_traversal_and_bad_format() {
        assert!(validate_relative_path("../evil.jar").is_err());
        assert!(validate_relative_path("C:/evil.jar").is_err());
        assert!(validate_relative_path("/evil.jar").is_err());
        assert!(validate_relative_path("mods/ok.jar").is_ok());
        let bad = parse_index(br#"{"formatVersion": 99, "dependencies":{"minecraft":"1.21.4"}}"#);
        assert!(bad.is_err());
    }

    #[test]
    fn extracts_overrides_with_client_priority() {
        let temp = tempfile::tempdir().expect("临时目录");
        let archive = temp.path().join("pack.mrpack");
        let file = std::fs::File::create(&archive).expect("创建");
        let mut zip = ZipWriter::new(file);
        let options = SimpleFileOptions::default();
        zip.start_file("overrides/config/a.txt", options)
            .expect("base");
        zip.write_all(b"base").expect("写");
        zip.start_file("client-overrides/config/a.txt", options)
            .expect("client");
        zip.write_all(b"client").expect("写");
        zip.start_file("server-overrides/config/b.txt", options)
            .expect("server");
        zip.write_all(b"server").expect("写");
        zip.finish().expect("完成");
        let game = temp.path().join("game");
        let count = extract_overrides(&archive, &game).expect("解压");
        assert_eq!(count, 2);
        assert_eq!(
            std::fs::read_to_string(game.join("config/a.txt")).expect("读"),
            "client"
        );
        assert!(!game.join("config/b.txt").exists());
    }

    #[test]
    fn builds_dependencies_for_all_loaders() {
        let deps = dependencies_for("1.21.4", ModLoaderKind::NeoForge, Some("21.4.161"));
        assert_eq!(deps["minecraft"], "1.21.4");
        assert_eq!(deps["neoforge"], "21.4.161");
        let deps = dependencies_for("1.21.4", ModLoaderKind::Vanilla, None);
        assert_eq!(deps.len(), 1);
    }
}
