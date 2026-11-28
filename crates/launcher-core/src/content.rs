//! 光影包与资源包扫描、启停和 pack.mcmeta 读取。

use std::collections::hash_map::DefaultHasher;
use std::fs::File;
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::error::{CoreError, Result};

/// 可管理的内容包类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackKind {
    Shader,
    ResourcePack,
}

impl PackKind {
    pub fn directory(self) -> &'static str {
        match self {
            Self::Shader => "shaderpacks",
            Self::ResourcePack => "resourcepacks",
        }
    }

    pub fn project_type(self) -> &'static str {
        match self {
            Self::Shader => "shader",
            Self::ResourcePack => "resourcepack",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Shader => "光影",
            Self::ResourcePack => "资源包",
        }
    }
}

/// 本地发现的一个内容包。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalPack {
    pub name: String,
    pub path: PathBuf,
    pub enabled: bool,
    pub is_dir: bool,
    pub description: Option<String>,
    pub icon: Option<PathBuf>,
}

impl LocalPack {
    pub fn display_name(&self) -> &str {
        &self.name
    }
}

/// 扫描实例游戏目录下的 shaderpacks 或 resourcepacks。
pub fn scan_packs(game_dir: &Path, kind: PackKind) -> Result<Vec<LocalPack>> {
    let directory = game_dir.join(kind.directory());
    if !directory.is_dir() {
        return Ok(Vec::new());
    }
    let mut packs = Vec::new();
    let entries = std::fs::read_dir(&directory)
        .map_err(|error| CoreError::io(format!("读取 {} 目录", kind.directory()), error))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let raw_name = entry.file_name().to_string_lossy().into_owned();
        if raw_name.starts_with('.') {
            continue;
        }
        let is_dir = path.is_dir();
        if is_dir {
            let enabled = !raw_name.ends_with(".disabled");
            let name = raw_name
                .strip_suffix(".disabled")
                .unwrap_or(&raw_name)
                .to_string();
            let (description, icon) = if enabled {
                folder_metadata(&path)
            } else {
                (None, None)
            };
            packs.push(LocalPack {
                name,
                path,
                enabled,
                is_dir: true,
                description,
                icon,
            });
            continue;
        }
        if !path.is_file() {
            continue;
        }
        let enabled = raw_name.to_ascii_lowercase().ends_with(".zip");
        if !enabled && !raw_name.to_ascii_lowercase().ends_with(".zip.disabled") {
            continue;
        }
        let stripped = raw_name
            .strip_suffix(".disabled")
            .unwrap_or(&raw_name)
            .to_string();
        let name = stripped
            .strip_suffix(".zip")
            .or_else(|| stripped.strip_suffix(".ZIP"))
            .unwrap_or(&stripped)
            .to_string();
        let (description, icon) = if enabled {
            zip_metadata(&path, game_dir)
        } else {
            (None, None)
        };
        packs.push(LocalPack {
            name,
            path,
            enabled,
            is_dir: false,
            description,
            icon,
        });
    }
    packs.sort_by_key(|pack| pack.name.to_lowercase());
    Ok(packs)
}

/// 启用/禁用内容包，返回新路径。
pub fn toggle_pack(path: &Path) -> Result<PathBuf> {
    let filename = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .ok_or_else(|| CoreError::invalid_metadata("内容包路径没有文件名"))?;
    let target = if let Some(stem) = filename.strip_suffix(".disabled") {
        path.with_file_name(stem)
    } else {
        path.with_file_name(format!("{filename}.disabled"))
    };
    std::fs::rename(path, &target)
        .map_err(|error| CoreError::io(format!("切换内容包状态 {}", path.display()), error))?;
    Ok(target)
}

/// 删除内容包文件或目录。
pub fn remove_pack(path: &Path) -> Result<()> {
    if path.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
    .map_err(|error| CoreError::io(format!("删除内容包 {}", path.display()), error))
}

fn folder_metadata(path: &Path) -> (Option<String>, Option<PathBuf>) {
    let description = read_description(&path.join("pack.mcmeta"));
    let icon = path
        .join("pack.png")
        .is_file()
        .then(|| path.join("pack.png"));
    (description, icon)
}

fn zip_metadata(path: &Path, game_dir: &Path) -> (Option<String>, Option<PathBuf>) {
    let Ok(file) = File::open(path) else {
        return (None, None);
    };
    let Ok(mut archive) = zip::ZipArchive::new(file) else {
        return (None, None);
    };
    let description = archive.by_name("pack.mcmeta").ok().and_then(|mut entry| {
        if entry.size() > 64 * 1024 {
            return None;
        }
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).ok()?;
        parse_description(&bytes)
    });
    let icon = extract_zip_icon(&mut archive, path, game_dir);
    (description, icon)
}

fn read_description(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    parse_description(&bytes)
}

fn parse_description(bytes: &[u8]) -> Option<String> {
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let description = value.get("pack")?.get("description")?;
    if let Some(text) = description.as_str() {
        return clean_description(text);
    }
    if let Some(text) = description.get("text").and_then(|text| text.as_str()) {
        return clean_description(text);
    }
    None
}

fn clean_description(text: &str) -> Option<String> {
    let mut cleaned = String::with_capacity(text.len());
    let mut skip_format = false;
    for character in text.chars() {
        if skip_format {
            skip_format = false;
            continue;
        }
        match character {
            '§' => skip_format = true,
            '■' => cleaned.push('•'),
            '\n' | '\r' => cleaned.push(' '),
            character if character.is_control() => {}
            character => cleaned.push(character),
        }
    }
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    (!cleaned.is_empty()).then_some(cleaned)
}

fn extract_zip_icon(
    archive: &mut zip::ZipArchive<File>,
    path: &Path,
    game_dir: &Path,
) -> Option<PathBuf> {
    let mut entry = archive.by_name("pack.png").ok()?;
    if entry.size() > 1024 * 1024 {
        return None;
    }
    let mut bytes = Vec::new();
    entry.read_to_end(&mut bytes).ok()?;
    let mut hasher = DefaultHasher::new();
    path.hash(&mut hasher);
    let name = format!("{:016x}.png", hasher.finish());
    let directory = game_dir.join(".nmcl-cache").join("pack-icons");
    std::fs::create_dir_all(&directory).ok()?;
    let target = directory.join(name);
    std::fs::write(&target, bytes).ok()?;
    Some(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn make_folder_pack(directory: &Path, name: &str) {
        let pack = directory.join(name);
        std::fs::create_dir_all(&pack).expect("目录");
        std::fs::write(
            pack.join("pack.mcmeta"),
            r#"{"pack":{"pack_format":15,"description":"Folder Shader"}}"#,
        )
        .expect("mcmeta");
        std::fs::write(pack.join("pack.png"), b"png").expect("icon");
    }

    fn make_zip_pack(directory: &Path, name: &str, description: &str) {
        let file = File::create(directory.join(name)).expect("zip");
        let mut zip = zip::ZipWriter::new(file);
        let options = SimpleFileOptions::default();
        zip.start_file("pack.mcmeta", options).expect("entry");
        zip.write_all(
            format!(r#"{{"pack":{{"pack_format":15,"description":"{description}"}}}}"#).as_bytes(),
        )
        .expect("write");
        zip.start_file("pack.png", options).expect("icon");
        zip.write_all(b"png").expect("write");
        zip.finish().expect("finish");
    }

    #[test]
    fn scans_folders_zips_and_disabled_packs() {
        let temp = tempfile::tempdir().expect("临时目录");
        let game = temp.path();
        let shaders = game.join("shaderpacks");
        std::fs::create_dir_all(&shaders).expect("目录");
        make_folder_pack(&shaders, "BSL");
        make_zip_pack(&shaders, "Complementary.zip", "Zip Shader");
        make_zip_pack(&shaders, "Off.zip", "Off Shader");
        std::fs::rename(shaders.join("Off.zip"), shaders.join("Off.zip.disabled"))
            .expect("disable");
        std::fs::rename(shaders.join("BSL"), shaders.join("BSL.disabled")).expect("disable folder");

        let packs = scan_packs(game, PackKind::Shader).expect("扫描");
        assert_eq!(packs.len(), 3);
        let bsl = packs.iter().find(|pack| pack.name == "BSL").expect("BSL");
        assert!(!bsl.enabled);
        assert!(bsl.is_dir);
        let complementary = packs
            .iter()
            .find(|pack| pack.name == "Complementary")
            .expect("zip");
        assert!(complementary.enabled);
        assert_eq!(complementary.description.as_deref(), Some("Zip Shader"));
        assert!(complementary
            .icon
            .as_ref()
            .is_some_and(|icon| icon.is_file()));
        let off = packs.iter().find(|pack| pack.name == "Off").expect("off");
        assert!(!off.enabled);
    }

    #[test]
    fn strips_minecraft_formatting_from_description() {
        let temp = tempfile::tempdir().expect("临时目录");
        let directory = temp.path().join("resourcepacks");
        std::fs::create_dir_all(&directory).expect("目录");
        make_zip_pack(
            &directory,
            "Formatted.zip",
            "§a■ 1.11.2 BASE§8\\n■ By FreshLX",
        );
        let packs = scan_packs(temp.path(), PackKind::ResourcePack).expect("扫描");
        assert_eq!(
            packs[0].description.as_deref(),
            Some("• 1.11.2 BASE • By FreshLX")
        );
    }

    #[test]
    fn toggles_and_removes_pack() {
        let temp = tempfile::tempdir().expect("临时目录");
        let game = temp.path();
        let directory = game.join("resourcepacks");
        std::fs::create_dir_all(&directory).expect("目录");
        make_zip_pack(&directory, "Pack.zip", "Resource");
        let disabled = toggle_pack(&directory.join("Pack.zip")).expect("禁用");
        assert!(disabled.ends_with("Pack.zip.disabled"));
        let enabled = toggle_pack(&disabled).expect("启用");
        assert!(enabled.ends_with("Pack.zip"));
        remove_pack(&enabled).expect("删除");
        assert!(!enabled.exists());
    }
}
