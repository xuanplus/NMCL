//! 资源索引（asset index）模型与对象路径推导。
//!
//! Mojang 的 assets/indexes/<index>.json 把逻辑资源名映射到内容哈希，内容本身按
//! assets/objects/<哈希前两位>/<完整哈希> 存放，天然支持跨版本共享与去重。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, Result};

/// 资源索引文件名所在的子目录（相对 assets 根）。
pub const ASSET_INDEXES_DIR: &str = "indexes";
/// 资源对象所在子目录（相对 assets 根）。
pub const ASSET_OBJECTS_DIR: &str = "objects";
/// 旧版资源目录（virtual 索引会展开到这里）。
pub const ASSET_VIRTUAL_DIR: &str = "virtual";
/// 旧版 resources 目录（pre-1.6 索引使用）。
pub const ASSET_RESOURCES_DIR: &str = "resources";

/// 一个资源索引文件。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct AssetIndexFile {
    #[serde(default)]
    pub objects: HashMap<String, AssetObject>,
    /// 旧版索引需要展开到 resources 目录。
    #[serde(default)]
    pub map_to_resources: Option<bool>,
    /// 旧版索引需要展开到 virtual/<id> 目录。
    #[serde(default, rename = "virtual")]
    pub virtual_assets: Option<bool>,
}

impl AssetIndexFile {
    /// 资源条目数量。
    pub fn len(&self) -> usize {
        self.objects.len()
    }

    /// 是否为空索引。
    pub fn is_empty(&self) -> bool {
        self.objects.is_empty()
    }

    /// 全部对象的字节总数。
    pub fn total_size(&self) -> u64 {
        self.objects.values().map(|object| object.size).sum()
    }

    /// 某个对象的落盘位置。
    pub fn object_path(&self, assets_root: &Path, object: &AssetObject) -> Result<PathBuf> {
        asset_object_path(assets_root, &object.hash)
    }

    /// 索引 JSON 自身的落盘位置。
    pub fn index_path(&self, assets_root: &Path, index_id: &str) -> PathBuf {
        assets_index_path(assets_root, index_id)
    }
}

/// 索引 JSON 的落盘位置：assets/indexes/<id>.json。
pub fn assets_index_path(assets_root: &Path, index_id: &str) -> PathBuf {
    assets_root
        .join(ASSET_INDEXES_DIR)
        .join(format!("{index_id}.json"))
}

/// 索引中的一个资源对象。
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct AssetObject {
    #[serde(default)]
    pub hash: String,
    #[serde(default)]
    pub size: u64,
}

/// 由哈希推导资源对象路径：assets/objects/<前两位>/<完整哈希>。
pub fn asset_object_path(assets_root: &Path, hash: &str) -> Result<PathBuf> {
    let hash = hash.trim();
    if hash.len() < 2 || !hash.chars().all(|character| character.is_ascii_hexdigit()) {
        return Err(CoreError::invalid_metadata(format!(
            "资源哈希不合法：{hash:?}"
        )));
    }
    let prefix = &hash[..2];
    Ok(assets_root.join(ASSET_OBJECTS_DIR).join(prefix).join(hash))
}

#[cfg(test)]
mod tests {
    use super::*;

    const INDEX_JSON: &str = r#"{
        "objects": {
            "minecraft/lang/en_us.json": {
                "hash": "0123456789abcdef0123456789abcdef01234567",
                "size": 42
            },
            "minecraft/sounds/click.ogg": {
                "hash": "89abcdef0123456789abcdef0123456789abcdef",
                "size": 8
            }
        },
        "virtual": false
    }"#;

    #[test]
    fn parses_index_and_paths() {
        let index: AssetIndexFile = serde_json::from_str(INDEX_JSON).expect("索引应可解析");
        assert_eq!(index.len(), 2);
        assert!(!index.is_empty());
        assert_eq!(index.total_size(), 50);
        assert_eq!(index.virtual_assets, Some(false));

        let object = index
            .objects
            .get("minecraft/lang/en_us.json")
            .expect("应存在语言文件");
        let path = index
            .object_path(Path::new("C:/data/assets"), object)
            .expect("路径应可推导");
        assert_eq!(
            path,
            Path::new("C:/data/assets/objects/01/0123456789abcdef0123456789abcdef01234567")
        );
        assert_eq!(
            index.index_path(Path::new("C:/data/assets"), "19"),
            Path::new("C:/data/assets/indexes/19.json")
        );
        assert_eq!(
            assets_index_path(Path::new("C:/data/assets"), "1.21.4"),
            Path::new("C:/data/assets/indexes/1.21.4.json")
        );
    }

    #[test]
    fn rejects_invalid_hashes() {
        assert!(asset_object_path(Path::new("assets"), "x").is_err());
        assert!(asset_object_path(Path::new("assets"), "not-hex").is_err());
        assert!(asset_object_path(Path::new("assets"), "../escape").is_err());
        assert!(asset_object_path(Path::new("assets"), "").is_err());
    }

    #[test]
    fn empty_index_has_no_objects() {
        let index: AssetIndexFile = serde_json::from_str("{}").expect("空索引应可解析");
        assert!(index.is_empty());
        assert_eq!(index.total_size(), 0);
    }
}
