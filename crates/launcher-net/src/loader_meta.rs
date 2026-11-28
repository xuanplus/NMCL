//! Fabric Meta v2 与 Quilt Meta v3 客户端。
//!
//! 两套 API 的列表响应都是 [{ loader: { version, stable? }, ... }] 形式；
//! Quilt 的 loader 对象通常没有 stable 字段，因此按版本字符串推导稳定状态。
//! 使用 BMCLAPI 时优先请求镜像前缀，失败后自动回退官方源。

use serde_json::Value;

use crate::error::{NetError, Result};
use crate::mirror::Mirror;
use crate::transport::{collect_bytes, HttpTransport};
use launcher_core::VersionInfo;

/// 支持查询的加载器。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LoaderFlavor {
    Fabric,
    Quilt,
    Forge,
    NeoForge,
}

impl LoaderFlavor {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fabric => "fabric",
            Self::Quilt => "quilt",
            Self::Forge => "forge",
            Self::NeoForge => "neoforge",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Fabric => "Fabric",
            Self::Quilt => "Quilt",
            Self::Forge => "Forge",
            Self::NeoForge => "NeoForge",
        }
    }

    fn official_base(self) -> &'static str {
        match self {
            Self::Fabric => "https://meta.fabricmc.net/v2",
            Self::Quilt => "https://meta.quiltmc.org/v3",
            Self::Forge => "https://maven.minecraftforge.net",
            Self::NeoForge => "https://maven.neoforged.net/releases",
        }
    }
}

/// 一个可安装的加载器版本。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoaderVersion {
    pub version: String,
    pub stable: bool,
}

/// 拉取到的 loader profile 及其对应的本地版本层。
#[derive(Debug, Clone)]
pub struct LoaderProfile {
    pub id: String,
    pub loader_version: String,
    pub version: VersionInfo,
}

/// 查询加载器版本与 profile。
pub struct LoaderMetaClient<'a> {
    transport: &'a dyn HttpTransport,
    mirror: Mirror,
}

impl<'a> LoaderMetaClient<'a> {
    pub fn new(transport: &'a dyn HttpTransport, mirror: Mirror) -> Self {
        Self { transport, mirror }
    }

    /// 查询指定 Minecraft 版本的加载器列表。
    pub async fn versions(
        &self,
        flavor: LoaderFlavor,
        game_version: &str,
    ) -> Result<Vec<LoaderVersion>> {
        match flavor {
            LoaderFlavor::NeoForge => self.neoforge_versions(game_version).await,
            LoaderFlavor::Forge => self.forge_versions(game_version).await,
            LoaderFlavor::Fabric | LoaderFlavor::Quilt => {
                let official = format!("{}/versions/loader/{game_version}", flavor.official_base());
                let body = self
                    .fetch_with_fallback(flavor, &official, "loader versions")
                    .await?;
                let mut versions = parse_versions(&body).map_err(|error| {
                    NetError::json(
                        format!("{} 加载器列表 {}", flavor.display_name(), game_version),
                        error,
                    )
                })?;
                sort_versions_desc(&mut versions);
                Ok(versions)
            }
        }
    }

    async fn neoforge_versions(&self, game_version: &str) -> Result<Vec<LoaderVersion>> {
        let bmcl_url = format!("{}/neoforge/list/{game_version}", Mirror::BMCLAPI_BASE);
        let official_url =
            "https://maven.neoforged.net/releases/net/neoforged/neoforge/maven-metadata.xml";
        let mut versions = if matches!(self.mirror, Mirror::Bmclapi) {
            match collect_bytes(self.transport, &bmcl_url).await {
                Ok(bytes) => parse_versions(&bytes).map_err(|error| {
                    NetError::json(format!("BMCLAPI NeoForge 列表 {game_version}"), error)
                })?,
                Err(error) => {
                    tracing::warn!(%error, "BMCLAPI NeoForge 列表失败，回退官方 Maven");
                    Vec::new()
                }
            }
        } else {
            Vec::new()
        };

        if versions.is_empty() {
            let body = collect_bytes(self.transport, official_url).await?;
            versions = parse_xml_versions(&body, &neo_prefix(game_version))
                .into_iter()
                .map(|version| LoaderVersion {
                    stable: is_stable_version(&version),
                    version,
                })
                .collect();
        }
        sort_versions_desc(&mut versions);
        Ok(versions)
    }

    async fn forge_versions(&self, game_version: &str) -> Result<Vec<LoaderVersion>> {
        let bmcl_url = format!("{}/forge/minecraft/{game_version}", Mirror::BMCLAPI_BASE);
        let official_url =
            "https://maven.minecraftforge.net/net/minecraftforge/forge/maven-metadata.xml";
        let mut versions = if matches!(self.mirror, Mirror::Bmclapi) {
            match collect_bytes(self.transport, &bmcl_url).await {
                Ok(bytes) => {
                    let mut parsed = parse_versions(&bytes).map_err(|error| {
                        NetError::json(format!("BMCLAPI Forge 列表 {game_version}"), error)
                    })?;
                    for version in &mut parsed {
                        if !version.version.starts_with(game_version) {
                            version.version = format!("{game_version}-{}", version.version);
                        }
                    }
                    parsed
                }
                Err(error) => {
                    tracing::warn!(%error, "BMCLAPI Forge 列表失败，回退官方 Maven");
                    Vec::new()
                }
            }
        } else {
            Vec::new()
        };

        if versions.is_empty() {
            let body = collect_bytes(self.transport, official_url).await?;
            versions = parse_xml_versions(&body, &format!("{game_version}-"))
                .into_iter()
                .map(|version| LoaderVersion {
                    stable: is_stable_version(&version),
                    version,
                })
                .collect();
        }
        sort_versions_desc(&mut versions);
        Ok(versions)
    }

    /// 拉取 loader profile JSON 并解析成 VersionInfo 补丁层。
    pub async fn profile(
        &self,
        flavor: LoaderFlavor,
        game_version: &str,
        loader_version: &str,
    ) -> Result<LoaderProfile> {
        if matches!(flavor, LoaderFlavor::Forge | LoaderFlavor::NeoForge) {
            return Err(NetError::InvalidResponse(
                "Forge/NeoForge 通过安装器生成版本层，不使用 loader profile".to_string(),
            ));
        }
        let official = format!(
            "{}/versions/loader/{game_version}/{loader_version}/profile/json",
            flavor.official_base()
        );
        let context = format!("{} loader {loader_version} profile", flavor.display_name());
        let body = self
            .fetch_with_fallback(flavor, &official, &context)
            .await?;
        let version: VersionInfo = serde_json::from_slice(&body)
            .map_err(|error| NetError::json(context.clone(), error))?;
        if version.id.trim().is_empty() || version.main_class.trim().is_empty() {
            return Err(NetError::InvalidResponse(format!(
                "{context} 缺少 id 或 mainClass"
            )));
        }
        Ok(LoaderProfile {
            id: version.id.clone(),
            loader_version: loader_version.to_string(),
            version,
        })
    }

    async fn fetch_with_fallback(
        &self,
        flavor: LoaderFlavor,
        official: &str,
        context: &str,
    ) -> Result<Vec<u8>> {
        let mirror_url = match flavor {
            LoaderFlavor::Fabric => self.mirror.rewrite_fabric_meta(official),
            LoaderFlavor::Quilt => self.mirror.rewrite_quilt_meta(official),
            LoaderFlavor::Forge | LoaderFlavor::NeoForge => official.to_string(),
        };

        let mut urls = Vec::new();
        if mirror_url != official {
            urls.push(mirror_url);
        }
        urls.push(official.to_string());

        let mut last_error = None;
        for (index, url) in urls.iter().enumerate() {
            match collect_bytes(self.transport, url).await {
                Ok(bytes) => return Ok(bytes),
                Err(error) => {
                    tracing::warn!(%error, url = %url, context, "加载器元数据请求失败");
                    last_error = Some(error);
                    if index + 1 < urls.len() {
                        tracing::warn!(context, "回退官方加载器元数据源");
                    }
                }
            }
        }
        Err(last_error
            .unwrap_or_else(|| NetError::InvalidResponse(format!("{context} 没有可用的元数据源"))))
    }
}

fn parse_versions(body: &[u8]) -> std::result::Result<Vec<LoaderVersion>, serde_json::Error> {
    let value: Value = serde_json::from_slice(body)?;
    let array = value.as_array().cloned().unwrap_or_default();
    let mut versions = Vec::new();
    for item in array {
        let loader = item.get("loader").unwrap_or(&item);
        let Some(version) = loader
            .get("version")
            .or_else(|| item.get("version"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|version| !version.is_empty())
        else {
            continue;
        };
        let stable = loader
            .get("stable")
            .and_then(Value::as_bool)
            .or_else(|| item.get("stable").and_then(Value::as_bool))
            .unwrap_or_else(|| is_stable_version(version));
        if versions
            .iter()
            .any(|existing: &LoaderVersion| existing.version == version)
        {
            continue;
        }
        versions.push(LoaderVersion {
            version: version.to_string(),
            stable,
        });
    }
    Ok(versions)
}

/// 判断加载器版本字符串是否稳定（无 alpha/beta/rc/pre 等预发布标记）。
pub fn is_stable_version(version: &str) -> bool {
    let lower = version.to_ascii_lowercase();
    !["alpha", "beta", "rc", "pre", "snapshot"]
        .iter()
        .any(|marker| lower.contains(marker))
}

/// NeoForge 版本的官方 Maven 前缀：1.21.4 -> 21.4.
fn neo_prefix(game_version: &str) -> String {
    let trimmed = game_version.strip_prefix("1.").unwrap_or(game_version);
    format!("{trimmed}.")
}

fn parse_xml_versions(body: &[u8], prefix: &str) -> Vec<String> {
    let text = String::from_utf8_lossy(body);
    let mut versions = Vec::new();
    for part in text.split("<version>").skip(1) {
        let Some(end) = part.find("</version>") else {
            continue;
        };
        let version = part[..end].trim();
        if version.starts_with(prefix) && !versions.iter().any(|item| item == version) {
            versions.push(version.to_string());
        }
    }
    versions
}

fn sort_versions_desc(versions: &mut [LoaderVersion]) {
    versions.sort_by_key(|left| std::cmp::Reverse(version_key(&left.version)));
}

fn version_key(version: &str) -> Vec<u64> {
    version
        .split(|character: char| !character.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse::<u64>().ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{MockResponse, MockTransport};

    const FABRIC_VERSIONS: &str = r#"[
        {"loader":{"version":"0.20.1","stable":true}},
        {"loader":{"version":"0.20.0-beta.1","stable":false}},
        {"loader":{"version":"0.20.1","stable":true}}
    ]"#;

    const QUILT_VERSIONS: &str = r#"[
        {"loader":{"version":"0.24.0"}},
        {"loader":{"version":"0.20.0-beta.9"}}
    ]"#;

    #[test]
    fn parses_nested_loader_versions_defensively() {
        let versions = parse_versions(FABRIC_VERSIONS.as_bytes()).expect("解析");
        assert_eq!(versions.len(), 2);
        assert_eq!(versions[0].version, "0.20.1");
        assert!(versions[0].stable);
        assert!(!versions[1].stable);

        let quilt = parse_versions(QUILT_VERSIONS.as_bytes()).expect("解析");
        assert!(quilt[0].stable);
        assert!(!quilt[1].stable);
    }

    #[test]
    fn stable_version_detection() {
        assert!(is_stable_version("0.24.0"));
        assert!(!is_stable_version("0.20.0-beta.9"));
        assert!(!is_stable_version("0.19.0-rc.1"));
    }

    #[tokio::test]
    async fn fabric_versions_fall_back_to_official() {
        let transport = MockTransport::new();
        transport.push(MockResponse {
            status: 404,
            content_length: Some(0),
            chunks: Vec::new(),
        });
        transport.push_json(&serde_json::from_str::<Value>(FABRIC_VERSIONS).expect("JSON"));

        let client = LoaderMetaClient::new(&transport, Mirror::Bmclapi);
        let versions = client
            .versions(LoaderFlavor::Fabric, "1.21.4")
            .await
            .expect("回退成功");
        assert_eq!(versions[0].version, "0.20.1");
        assert_eq!(transport.urls().len(), 2);
        assert!(transport.urls()[0].contains("/fabric-meta/v2/"));
        assert_eq!(
            transport.urls()[1],
            "https://meta.fabricmc.net/v2/versions/loader/1.21.4"
        );
    }

    #[tokio::test]
    async fn quilt_versions_fall_back_to_official() {
        let transport = MockTransport::new();
        transport.push(MockResponse {
            status: 404,
            content_length: Some(0),
            chunks: Vec::new(),
        });
        transport.push_json(&serde_json::from_str::<Value>(QUILT_VERSIONS).expect("JSON"));

        let client = LoaderMetaClient::new(&transport, Mirror::Bmclapi);
        let versions = client
            .versions(LoaderFlavor::Quilt, "1.21.4")
            .await
            .expect("回退成功");
        assert_eq!(versions[0].version, "0.24.0");
        assert!(transport.urls()[0].contains("/quilt-meta/v3/"));
        assert_eq!(
            transport.urls()[1],
            "https://meta.quiltmc.org/v3/versions/loader/1.21.4"
        );
    }

    #[tokio::test]
    async fn parses_loader_profile() {
        let transport = MockTransport::new();
        transport.push_json(&serde_json::json!({
            "id": "fabric-loader-0.16.10-1.21.4",
            "inheritsFrom": "1.21.4",
            "mainClass": "net.fabricmc.loader.impl.launch.knot.KnotClient",
            "libraries": []
        }));

        let client = LoaderMetaClient::new(&transport, Mirror::Official);
        let profile = client
            .profile(LoaderFlavor::Fabric, "1.21.4", "0.16.10")
            .await
            .expect("profile");
        assert_eq!(profile.id, "fabric-loader-0.16.10-1.21.4");
        assert_eq!(profile.loader_version, "0.16.10");
        assert_eq!(
            profile.version.main_class,
            "net.fabricmc.loader.impl.launch.knot.KnotClient"
        );
    }

    #[tokio::test]
    async fn neoforge_versions_fall_back_to_official_xml() {
        let transport = MockTransport::new();
        transport.push(MockResponse {
            status: 404,
            content_length: Some(0),
            chunks: Vec::new(),
        });
        transport.push_bytes(
            200,
            br#"<metadata><versioning><versions>
                <version>21.4.0-beta</version>
                <version>21.4.161</version>
                <version>21.3.1</version>
            </versions></versioning></metadata>"#,
        );
        let client = LoaderMetaClient::new(&transport, Mirror::Bmclapi);
        let versions = client
            .versions(LoaderFlavor::NeoForge, "1.21.4")
            .await
            .expect("NeoForge 回退");
        assert_eq!(versions[0].version, "21.4.161");
        assert!(versions[0].stable);
        assert!(versions
            .iter()
            .any(|item| item.version == "21.4.0-beta" && !item.stable));
        assert!(transport.urls()[0].contains("/neoforge/list/1.21.4"));
        assert!(transport.urls()[1].contains("maven-metadata.xml"));
    }

    #[tokio::test]
    async fn forge_versions_fall_back_to_official_xml() {
        let transport = MockTransport::new();
        transport.push(MockResponse {
            status: 500,
            content_length: Some(0),
            chunks: Vec::new(),
        });
        transport.push_bytes(
            200,
            br#"<metadata><versioning><versions>
                <version>1.21.4-54.1.20</version>
                <version>1.21.4-54.1.22</version>
                <version>1.21.3-54.0.1</version>
            </versions></versioning></metadata>"#,
        );
        let client = LoaderMetaClient::new(&transport, Mirror::Bmclapi);
        let versions = client
            .versions(LoaderFlavor::Forge, "1.21.4")
            .await
            .expect("Forge 回退");
        assert_eq!(versions[0].version, "1.21.4-54.1.22");
        assert_eq!(versions.len(), 2);
        assert!(transport.urls()[0].contains("/forge/minecraft/1.21.4"));
        assert!(transport.urls()[1].contains("maven-metadata.xml"));
    }
}
