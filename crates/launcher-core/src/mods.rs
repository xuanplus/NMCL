//! 本地模组扫描、启用/禁用与删除。
//!
//! 只读取 JAR 内的声明式元数据：Fabric 使用 fabric.mod.json，
//! Quilt 使用 quilt.mod.json 的 quilt_loader.metadata。Forge 等其他格式
//! 会退回文件名展示，不影响扫描与启停。

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::Value;
use sha1::{Digest, Sha1};

use crate::error::{CoreError, Result};

/// 模组平台；CurseForge 仅保留扩展位，不发起任何需要 API Key 的请求。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModPlatform {
    Modrinth,
    CurseForge,
}

impl ModPlatform {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Modrinth => "Modrinth",
            Self::CurseForge => "CurseForge（暂未启用）",
        }
    }

    /// 当前阶段允许联网的平台。
    pub fn enabled(self) -> bool {
        matches!(self, Self::Modrinth)
    }
}

/// 从 JAR 中读出的模组元数据。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModMetadata {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
}

/// 本地 mods 目录中的一个模组文件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalMod {
    pub path: PathBuf,
    pub file_name: String,
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub enabled: bool,
    pub sha1: Option<String>,
}

impl LocalMod {
    /// 是否由 Fabric/Quilt 元数据解析而来；false 表示仅有文件名回退信息。
    pub fn has_metadata(&self) -> bool {
        self.id != self.file_stem()
    }

    fn file_stem(&self) -> String {
        strip_mod_suffix(&self.file_name)
    }
}

/// 扫描 mods 目录；目录不存在时返回空列表，损坏的 JAR 只回退文件名。
pub fn scan_local_mods(mods_dir: &Path) -> Result<Vec<LocalMod>> {
    if !mods_dir.exists() {
        return Ok(Vec::new());
    }

    let entries = fs::read_dir(mods_dir).map_err(|error| CoreError::io(mods_dir, error))?;
    let mut mods = Vec::new();
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                tracing::warn!(%error, "读取 mods 目录项失败，已跳过");
                continue;
            }
        };
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(file_name) = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
        else {
            continue;
        };
        let enabled = file_name.ends_with(".jar");
        let disabled = file_name.ends_with(".jar.disabled");
        if !enabled && !disabled {
            continue;
        }

        let stem = strip_mod_suffix(&file_name);
        let metadata = read_mod_metadata(&path).unwrap_or_default();
        let name = if metadata.name.trim().is_empty() {
            stem.clone()
        } else {
            metadata.name
        };
        let id = if metadata.id.trim().is_empty() {
            stem.clone()
        } else {
            metadata.id
        };
        let version = if metadata.version.trim().is_empty() {
            "未知".to_string()
        } else {
            metadata.version
        };

        let sha1 = file_sha1(&path);
        mods.push(LocalMod {
            path,
            file_name,
            id,
            name,
            version,
            description: metadata.description,
            enabled,
            sha1,
        });
    }

    mods.sort_by(|left, right| {
        left.name
            .to_ascii_lowercase()
            .cmp(&right.name.to_ascii_lowercase())
            .then_with(|| left.file_name.cmp(&right.file_name))
    });
    Ok(mods)
}

/// 计算文件 SHA1；读取失败时返回 None。
pub fn file_sha1(path: &Path) -> Option<String> {
    let mut file = fs::File::open(path).ok()?;
    let mut hasher = Sha1::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).ok()?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let digest = hasher.finalize();
    Some(
        digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>(),
    )
}

/// 读取单个 JAR 的 Fabric/Quilt/Forge/NeoForge 元数据；损坏或缺失时返回 None。
pub fn read_mod_metadata(path: &Path) -> Option<ModMetadata> {
    let file = fs::File::open(path).ok()?;
    let mut archive = zip::ZipArchive::new(file).ok()?;

    if let Some(json) = read_archive_json(&mut archive, "fabric.mod.json") {
        return Some(parse_fabric_metadata(&json));
    }
    if let Some(json) = read_archive_json(&mut archive, "quilt.mod.json") {
        return Some(parse_quilt_metadata(&json));
    }
    if let Some(text) = read_archive_text(&mut archive, "META-INF/neoforge.mods.toml") {
        return parse_toml_metadata(&text);
    }
    if let Some(text) = read_archive_text(&mut archive, "META-INF/mods.toml") {
        return parse_toml_metadata(&text);
    }
    None
}

fn read_archive_text(archive: &mut zip::ZipArchive<fs::File>, target: &str) -> Option<String> {
    const MAX_METADATA_BYTES: u64 = 2 * 1024 * 1024;
    let target_name = target.to_string();
    let name = {
        let names = archive.file_names();
        names
            .filter_map(|entry| entry.ok())
            .find(|name| {
                name.as_ref() == target_name.as_str()
                    || name.ends_with(format!("/{target_name}").as_str())
            })?
            .into_owned()
    };
    let mut file = archive.by_name(&name).ok()?;
    if file.size() > MAX_METADATA_BYTES {
        return None;
    }
    let mut text = String::new();
    file.read_to_string(&mut text).ok()?;
    Some(text)
}

fn read_archive_json(archive: &mut zip::ZipArchive<fs::File>, target: &str) -> Option<Value> {
    let text = read_archive_text(archive, target)?;
    serde_json::from_str(&text).ok()
}

fn parse_toml_metadata(text: &str) -> Option<ModMetadata> {
    let value: toml::Value = text.parse().ok()?;
    let first = value.get("mods")?.as_array()?.first()?;
    let id = toml_string(first, "modId");
    if id.is_empty() {
        return None;
    }
    let version = toml_string(first, "version");
    Some(ModMetadata {
        name: {
            let display = toml_string(first, "displayName");
            if display.is_empty() {
                id.clone()
            } else {
                display
            }
        },
        id,
        version: if version.starts_with('$') {
            String::new()
        } else {
            version
        },
        description: toml_string(first, "description"),
    })
}

fn toml_string(table: &toml::Value, key: &str) -> String {
    table
        .get(key)
        .and_then(toml::Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn parse_fabric_metadata(json: &Value) -> ModMetadata {
    ModMetadata {
        id: string_value(json.get("id")),
        name: string_value(json.get("name")),
        version: string_value(json.get("version")),
        description: string_value(json.get("description")),
    }
}

fn parse_quilt_metadata(json: &Value) -> ModMetadata {
    let loader = json.get("quilt_loader").unwrap_or(json);
    let metadata = loader.get("metadata").unwrap_or(loader);
    ModMetadata {
        id: string_value(loader.get("id")),
        name: string_value(metadata.get("name")),
        version: string_value(loader.get("version")),
        description: string_value(metadata.get("description")),
    }
}

fn string_value(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        _ => String::new(),
    }
}

fn strip_mod_suffix(file_name: &str) -> String {
    let trimmed = file_name.strip_suffix(".disabled").unwrap_or(file_name);
    trimmed.strip_suffix(".jar").unwrap_or(trimmed).to_string()
}

/// 启用或禁用模组：.jar 与 .jar.disabled 互转。
pub fn set_mod_enabled(path: &Path, enabled: bool) -> Result<PathBuf> {
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .ok_or_else(|| CoreError::invalid_config("mods", "模组路径缺少文件名"))?;

    if enabled {
        if !file_name.ends_with(".jar.disabled") {
            return Ok(path.to_path_buf());
        }
        let target_name = file_name.trim_end_matches(".disabled");
        let target = path.with_file_name(target_name);
        if target.exists() {
            return Err(CoreError::invalid_config(
                "mods",
                format!("目标文件已存在：{}", target.display()),
            ));
        }
        fs::rename(path, &target).map_err(|error| CoreError::io(path, error))?;
        Ok(target)
    } else {
        if file_name.ends_with(".jar.disabled") || !file_name.ends_with(".jar") {
            return Ok(path.to_path_buf());
        }
        let target = path.with_file_name(format!("{file_name}.disabled"));
        if target.exists() {
            return Err(CoreError::invalid_config(
                "mods",
                format!("禁用目标已存在：{}", target.display()),
            ));
        }
        fs::rename(path, &target).map_err(|error| CoreError::io(path, error))?;
        Ok(target)
    }
}

/// 从磁盘删除一个模组文件。
pub fn remove_mod(path: &Path) -> Result<()> {
    if !path.is_file() {
        return Err(CoreError::invalid_config(
            "mods",
            format!("模组文件不存在：{}", path.display()),
        ));
    }
    fs::remove_file(path).map_err(|error| CoreError::io(path, error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;

    fn write_jar(path: &Path, entries: &[(&str, &str)]) {
        let file = fs::File::create(path).expect("创建 JAR");
        let mut writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        for (name, content) in entries {
            writer.start_file(*name, options).expect("写入条目");
            writer.write_all(content.as_bytes()).expect("写入内容");
        }
        writer.finish().expect("完成 JAR");
    }

    #[test]
    fn scans_fabric_and_quilt_jars() {
        let temp = tempdir().expect("临时目录");
        let mods_dir = temp.path().join("mods");
        fs::create_dir_all(&mods_dir).expect("目录");

        write_jar(
            &mods_dir.join("sodium.jar"),
            &[(
                "fabric.mod.json",
                r#"{"id":"sodium","name":"Sodium","version":"0.6.13","description":"渲染优化"}"#,
            )],
        );
        write_jar(
            &mods_dir.join("quilted.jar"),
            &[(
                "quilt.mod.json",
                r#"{"quilt_loader":{"id":"quilted","version":"2.0.0","metadata":{"name":"Quilted","description":"Quilt 模组"}}}"#,
            )],
        );

        let mods = scan_local_mods(&mods_dir).expect("扫描");
        assert_eq!(mods.len(), 2);
        let sodium = mods
            .iter()
            .find(|item| item.id == "sodium")
            .expect("sodium");
        assert_eq!(sodium.name, "Sodium");
        assert_eq!(sodium.version, "0.6.13");
        assert!(sodium.enabled);
        let quilted = mods
            .iter()
            .find(|item| item.id == "quilted")
            .expect("quilt");
        assert_eq!(quilted.name, "Quilted");
        assert_eq!(quilted.description, "Quilt 模组");
    }

    #[test]
    fn scans_forge_and_neoforge_toml_metadata() {
        let temp = tempdir().expect("临时目录");
        let mods_dir = temp.path().join("mods");
        fs::create_dir_all(&mods_dir).expect("目录");
        write_jar(
            &mods_dir.join("jei.jar"),
            &[(
                "META-INF/neoforge.mods.toml",
                r#"modLoader="javafml"
license="MIT"
[[mods]]
modId="jei"
version="19.21.0.247"
displayName="Just Enough Items"
description="JEI 物品查询"
"#,
            )],
        );
        write_jar(
            &mods_dir.join("forge-old.jar"),
            &[(
                "META-INF/mods.toml",
                r#"modLoader="javafml"
[[mods]]
modId="oldmod"
version="1.0.0"
displayName="Old Mod"
description="旧版 Forge 模组"
"#,
            )],
        );
        let mods = scan_local_mods(&mods_dir).expect("扫描");
        let jei = mods.iter().find(|item| item.id == "jei").expect("jei");
        assert_eq!(jei.name, "Just Enough Items");
        assert_eq!(jei.version, "19.21.0.247");
        assert_eq!(jei.description, "JEI 物品查询");
        let old = mods.iter().find(|item| item.id == "oldmod").expect("old");
        assert_eq!(old.name, "Old Mod");
        assert!(old.has_metadata());
    }

    #[test]
    fn toggles_mod_file_names() {
        let temp = tempdir().expect("临时目录");
        let path = temp.path().join("example.jar");
        write_jar(&path, &[("fabric.mod.json", "{\"id\":\"example\"}")]);

        let disabled = set_mod_enabled(&path, false).expect("禁用");
        assert!(disabled.ends_with("example.jar.disabled"));
        assert!(!path.exists());
        let scan = scan_local_mods(temp.path()).expect("扫描");
        assert!(!scan[0].enabled);

        let enabled = set_mod_enabled(&disabled, true).expect("启用");
        assert_eq!(enabled, path);
        assert!(path.exists());
    }

    #[test]
    fn corrupted_jar_falls_back_to_file_name() {
        let temp = tempdir().expect("临时目录");
        let path = temp.path().join("broken.jar");
        fs::write(&path, b"not a zip").expect("写入");
        let mods = scan_local_mods(temp.path()).expect("扫描");
        assert_eq!(mods.len(), 1);
        assert_eq!(mods[0].name, "broken");
        assert_eq!(mods[0].version, "未知");
        assert!(!mods[0].has_metadata());
    }

    #[test]
    fn removes_mod_and_handles_missing_directory() {
        let temp = tempdir().expect("临时目录");
        let path = temp.path().join("remove.jar");
        fs::write(&path, b"x").expect("写入");
        remove_mod(&path).expect("删除");
        assert!(!path.exists());
        assert!(remove_mod(&path).is_err());

        let empty = scan_local_mods(&temp.path().join("missing")).expect("空目录");
        assert!(empty.is_empty());
    }

    #[test]
    fn curseforge_placeholder_is_disabled() {
        assert!(ModPlatform::Modrinth.enabled());
        assert!(!ModPlatform::CurseForge.enabled());
    }
}
