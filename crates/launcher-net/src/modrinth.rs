//! Modrinth API v2 的最小客户端：搜索与版本/依赖解析。
//!
//! 只使用公开 API，不需要 API Key。搜索 facets 同时限定游戏版本与加载器；
//! 版本选择优先取 primary 文件，并保留 required 依赖的 project_id 供上层递归安装。

use serde::Deserialize;

use crate::error::{NetError, Result};
use crate::loader_meta::LoaderFlavor;
use crate::transport::{collect_bytes, HttpTransport};

const API_BASE: &str = "https://api.modrinth.com/v2";

/// 搜索结果中的一个项目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModrinthSearchHit {
    pub project_id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub downloads: u64,
    pub categories: Vec<String>,
}

/// 版本依赖。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModrinthDependency {
    pub project_id: Option<String>,
    pub version_id: Option<String>,
    pub dependency_type: String,
}

impl ModrinthDependency {
    pub fn is_required(&self) -> bool {
        self.dependency_type.eq_ignore_ascii_case("required")
    }
}

/// 版本中的一个下载文件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModrinthFile {
    pub url: String,
    pub filename: String,
    pub size: u64,
    pub sha1: Option<String>,
    pub primary: bool,
}

/// 一个具体版本。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModrinthVersion {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub version_number: String,
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
    pub dependencies: Vec<ModrinthDependency>,
    pub file: ModrinthFile,
}

impl ModrinthVersion {
    /// 必需依赖的项目 id（不含自身）。
    pub fn required_project_ids(&self) -> Vec<String> {
        let mut ids = Vec::new();
        for dependency in &self.dependencies {
            if !dependency.is_required() {
                continue;
            }
            if let Some(project_id) = &dependency.project_id {
                if !project_id.is_empty() && !ids.contains(project_id) {
                    ids.push(project_id.clone());
                }
            }
        }
        ids
    }

    /// required 且只给出 version_id 的依赖。
    pub fn required_version_ids(&self) -> Vec<String> {
        let mut ids = Vec::new();
        for dependency in &self.dependencies {
            if !dependency.is_required() || dependency.project_id.is_some() {
                continue;
            }
            if let Some(version_id) = &dependency.version_id {
                if !version_id.is_empty() && !ids.contains(version_id) {
                    ids.push(version_id.clone());
                }
            }
        }
        ids
    }
}

/// Modrinth 客户端。
pub struct ModrinthClient<'a> {
    transport: &'a dyn HttpTransport,
    game_version: String,
    loader: Option<LoaderFlavor>,
}

impl<'a> ModrinthClient<'a> {
    pub fn new(
        transport: &'a dyn HttpTransport,
        game_version: impl Into<String>,
        loader: Option<LoaderFlavor>,
    ) -> Self {
        Self {
            transport,
            game_version: game_version.into(),
            loader,
        }
    }

    /// 关键词搜索，自动限定当前 MC 版本与加载器。
    pub async fn search(&self, query: &str, limit: usize) -> Result<Vec<ModrinthSearchHit>> {
        let mut facets = vec![format!("versions:{}", self.game_version)];
        if let Some(loader) = self.loader {
            facets.push(format!("categories:{}", loader.as_str()));
        }
        let facets = to_json(&[facets])?;
        let url = format!(
            "{API_BASE}/search?query={}&limit={}&facets={}",
            encode_component(query.trim()),
            limit.clamp(1, 50),
            encode_component(&facets)
        );
        let bytes = collect_bytes(self.transport, &url).await?;
        let response: SearchResponse = serde_json::from_slice(&bytes)
            .map_err(|error| NetError::json("Modrinth 搜索", error))?;
        Ok(response
            .hits
            .into_iter()
            .filter(|hit| !hit.project_id.trim().is_empty())
            .map(|hit| ModrinthSearchHit {
                project_id: hit.project_id,
                slug: hit.slug,
                title: hit.title,
                description: hit.description,
                downloads: hit.downloads,
                categories: hit.categories,
            })
            .collect())
    }

    /// 拉取项目在指定版本/加载器下可用的版本列表。
    pub async fn project_versions(&self, project_id: &str) -> Result<Vec<ModrinthVersion>> {
        let game_versions = to_json(std::slice::from_ref(&self.game_version))?;
        let mut url = format!(
            "{API_BASE}/project/{project_id}/version?game_versions={}",
            encode_component(&game_versions)
        );
        if let Some(loader) = self.loader {
            let loaders = to_json(&[loader.as_str()])?;
            url.push_str(&format!("&loaders={}", encode_component(&loaders)));
        }
        let bytes = collect_bytes(self.transport, &url).await?;
        parse_versions(&bytes)
    }

    /// 选择项目的第一个可用版本；没有 primary 文件时退回第一个文件。
    pub async fn best_version(&self, project_id: &str) -> Result<ModrinthVersion> {
        let versions = self.project_versions(project_id).await?;
        versions.into_iter().next().ok_or_else(|| {
            NetError::InvalidResponse(format!(
                "Modrinth 项目 {project_id} 没有适配 {} 的版本",
                self.game_version
            ))
        })
    }

    /// 按版本 id 拉取单个版本（用于只带 version_id 的必需依赖）。
    pub async fn version_by_id(&self, version_id: &str) -> Result<ModrinthVersion> {
        let url = format!("{API_BASE}/version/{version_id}");
        let bytes = collect_bytes(self.transport, &url).await?;
        let raw: RawVersion = serde_json::from_slice(&bytes)
            .map_err(|error| NetError::json("Modrinth 版本", error))?;
        raw.into_version().map_err(NetError::InvalidResponse)
    }
}

fn parse_versions(bytes: &[u8]) -> Result<Vec<ModrinthVersion>> {
    let raw: Vec<RawVersion> = serde_json::from_slice(bytes)
        .map_err(|error| NetError::json("Modrinth 版本列表", error))?;
    let mut versions = Vec::new();
    for version in raw {
        match version.into_version() {
            Ok(version) => versions.push(version),
            Err(error) => tracing::warn!(%error, "跳过无效的 Modrinth 版本记录"),
        }
    }
    Ok(versions)
}

fn to_json<T: serde::Serialize + ?Sized>(value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(|error| NetError::json("Modrinth 请求参数", error))
}

fn encode_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[derive(Debug, Deserialize, Default)]
struct SearchResponse {
    #[serde(default)]
    hits: Vec<RawHit>,
}

#[derive(Debug, Deserialize, Default)]
struct RawHit {
    #[serde(default)]
    project_id: String,
    #[serde(default)]
    slug: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    downloads: u64,
    #[serde(default)]
    categories: Vec<String>,
}

#[derive(Debug, Deserialize, Default)]
struct RawVersion {
    #[serde(default)]
    id: String,
    #[serde(default)]
    project_id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    version_number: String,
    #[serde(default)]
    game_versions: Vec<String>,
    #[serde(default)]
    loaders: Vec<String>,
    #[serde(default)]
    dependencies: Vec<RawDependency>,
    #[serde(default)]
    files: Vec<RawFile>,
}

impl RawVersion {
    fn into_version(self) -> std::result::Result<ModrinthVersion, String> {
        let file = self
            .files
            .iter()
            .find(|file| file.primary)
            .or_else(|| self.files.first())
            .ok_or_else(|| format!("版本 {} 没有下载文件", self.id))?;
        if file.url.trim().is_empty() || file.filename.trim().is_empty() {
            return Err(format!("版本 {} 的下载文件无效", self.id));
        }
        Ok(ModrinthVersion {
            id: self.id,
            project_id: self.project_id,
            name: self.name,
            version_number: self.version_number,
            game_versions: self.game_versions,
            loaders: self.loaders,
            dependencies: self
                .dependencies
                .into_iter()
                .map(|dependency| ModrinthDependency {
                    project_id: dependency.project_id,
                    version_id: dependency.version_id,
                    dependency_type: dependency.dependency_type,
                })
                .collect(),
            file: ModrinthFile {
                url: file.url.clone(),
                filename: file.filename.clone(),
                size: file.size,
                sha1: file.hashes.sha1.clone(),
                primary: file.primary,
            },
        })
    }
}

#[derive(Debug, Deserialize, Default)]
struct RawDependency {
    #[serde(default)]
    project_id: Option<String>,
    #[serde(default)]
    version_id: Option<String>,
    #[serde(default)]
    dependency_type: String,
}

#[derive(Debug, Deserialize, Default)]
struct RawFile {
    #[serde(default)]
    url: String,
    #[serde(default)]
    filename: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    primary: bool,
    #[serde(default)]
    hashes: RawHashes,
}

#[derive(Debug, Deserialize, Default)]
struct RawHashes {
    #[serde(default)]
    sha1: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::MockTransport;

    const SEARCH: &str = r#"{"hits":[
        {"project_id":"AANobbMI","slug":"sodium","title":"Sodium","description":"渲染优化","downloads":123,"categories":["fabric","optimization"]},
        {"project_id":"","slug":"broken"}
    ]}"#;

    const VERSIONS: &str = r#"[
        {"id":"v2","project_id":"AANobbMI","name":"Sodium 2","version_number":"2.0","game_versions":["1.21.4"],"loaders":["fabric"],"dependencies":[{"project_id":"P7dR8mSH","dependency_type":"required"}],"files":[
            {"url":"https://cdn.modrinth.com/data/x/secondary.jar","filename":"secondary.jar","size":2,"primary":false,"hashes":{"sha1":"bb"}},
            {"url":"https://cdn.modrinth.com/data/x/sodium.jar","filename":"sodium.jar","size":10,"primary":true,"hashes":{"sha1":"aa"}}
        ]},
        {"id":"v1","project_id":"AANobbMI","files":[]}
    ]"#;

    #[tokio::test]
    async fn searches_with_game_and_loader_facets() {
        let transport = MockTransport::new();
        transport.push_json(&serde_json::from_str::<serde_json::Value>(SEARCH).expect("JSON"));
        let client = ModrinthClient::new(&transport, "1.21.4", Some(LoaderFlavor::Fabric));
        let hits = client.search("sodium", 10).await.expect("搜索");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].project_id, "AANobbMI");

        let url = &transport.urls()[0];
        assert!(url.contains("versions%3A1.21.4"));
        assert!(url.contains("categories%3Afabric"));
        assert!(url.contains("query=sodium"));
    }

    #[tokio::test]
    async fn parses_versions_and_required_dependencies() {
        let transport = MockTransport::new();
        transport.push_json(&serde_json::from_str::<serde_json::Value>(VERSIONS).expect("JSON"));
        let client = ModrinthClient::new(&transport, "1.21.4", Some(LoaderFlavor::Fabric));
        let versions = client.project_versions("AANobbMI").await.expect("版本");
        assert_eq!(versions.len(), 1);
        assert_eq!(versions[0].file.filename, "sodium.jar");
        assert_eq!(versions[0].file.sha1.as_deref(), Some("aa"));
        assert_eq!(versions[0].required_project_ids(), vec!["P7dR8mSH"]);
        assert!(versions[0].required_version_ids().is_empty());
    }

    #[tokio::test]
    async fn version_by_id_parses_single_record() {
        let transport = MockTransport::new();
        transport.push_json(&serde_json::json!({
            "id": "abc",
            "project_id": "P7dR8mSH",
            "name": "Fabric API",
            "files": [{"url": "https://cdn.modrinth.com/a.jar", "filename": "a.jar", "size": 1, "primary": true, "hashes": {"sha1": "cc"}}]
        }));
        let client = ModrinthClient::new(&transport, "1.21.4", Some(LoaderFlavor::Fabric));
        let version = client.version_by_id("abc").await.expect("版本");
        assert_eq!(version.project_id, "P7dR8mSH");
        assert_eq!(version.file.filename, "a.jar");
    }

    #[test]
    fn encodes_query_components() {
        assert_eq!(encode_component("1.21.4"), "1.21.4");
        assert_eq!(encode_component("[\"fabric\"]"), "%5B%22fabric%22%5D");
        assert_eq!(encode_component("a b"), "a%20b");
    }
}
