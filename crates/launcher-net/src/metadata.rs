//! Mojang 元数据客户端：版本清单与单个版本 JSON。

use serde::de::DeserializeOwned;

use launcher_core::{VersionInfo, VersionManifestV2, VersionSummary};

use crate::error::{NetError, Result};
use crate::mirror::Mirror;
use crate::transport::{collect_bytes, HttpTransport};

/// Mojang 官方版本清单地址。
pub const MOJANG_MANIFEST_URL: &str =
    "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";

/// 元数据客户端。
pub struct MetadataClient<'a> {
    transport: &'a dyn HttpTransport,
    manifest_url: String,
    mirror: Mirror,
}

impl<'a> MetadataClient<'a> {
    /// 使用 Mojang 官方地址。
    pub fn mojang(transport: &'a dyn HttpTransport) -> Self {
        Self {
            transport,
            manifest_url: MOJANG_MANIFEST_URL.to_string(),
            mirror: Mirror::Official,
        }
    }

    /// 使用指定下载源；BMCLAPI 会同时替换清单与版本 JSON 地址。
    pub fn with_mirror(transport: &'a dyn HttpTransport, mirror: Mirror) -> Self {
        Self {
            transport,
            manifest_url: mirror.manifest_url().to_string(),
            mirror,
        }
    }

    /// 使用自定义清单地址（镜像或测试）。
    pub fn new(transport: &'a dyn HttpTransport, manifest_url: impl Into<String>) -> Self {
        Self {
            transport,
            manifest_url: manifest_url.into(),
            mirror: Mirror::Official,
        }
    }

    /// 拉取 version_manifest_v2.json；镜像失败时回退官方源。
    pub async fn fetch_manifest(&self) -> Result<VersionManifestV2> {
        let context = "version_manifest_v2.json";
        match self.fetch_json(&self.manifest_url, context).await {
            Ok(manifest) => Ok(manifest),
            Err(error) => {
                if self.mirror == Mirror::Official {
                    return Err(error);
                }
                tracing::warn!(%error, "镜像清单失败，回退官方源");
                self.fetch_json(Mirror::OFFICIAL_MANIFEST, context).await
            }
        }
    }

    /// 按清单中的摘要拉取版本 JSON；镜像失败时回退官方源。
    pub async fn fetch_version(&self, summary: &VersionSummary) -> Result<VersionInfo> {
        let context = format!("版本 {}", summary.id);
        let url = self.mirror.rewrite_version_json(&summary.url);
        match self.fetch_json(&url, &context).await {
            Ok(version) => Ok(version),
            Err(error) => {
                if url == summary.url {
                    return Err(error);
                }
                tracing::warn!(%error, "镜像版本 JSON 失败，回退官方源");
                self.fetch_json(&summary.url, &context).await
            }
        }
    }

    /// 按版本 id 拉取版本 JSON。
    pub async fn fetch_version_by_id(
        &self,
        manifest: &VersionManifestV2,
        id: &str,
    ) -> Result<VersionInfo> {
        let summary = manifest
            .find(id)
            .ok_or_else(|| NetError::VersionNotFound(id.to_string()))?;
        self.fetch_version(summary).await
    }

    async fn fetch_json<T>(&self, url: &str, context: &str) -> Result<T>
    where
        T: DeserializeOwned,
    {
        let bytes = collect_bytes(self.transport, url).await?;
        serde_json::from_slice(&bytes).map_err(|error| NetError::json(context, error))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{MockResponse, MockTransport};

    const MANIFEST: &str = r#"{
        "latest": { "release": "1.21.4", "snapshot": "25w02a" },
        "versions": [
            { "id": "1.21.4", "type": "release", "url": "https://example.invalid/1.21.4.json" }
        ]
    }"#;

    const VERSION: &str = r#"{
        "id": "1.21.4",
        "type": "release",
        "mainClass": "net.minecraft.client.main.Main",
        "assets": "19"
    }"#;

    #[tokio::test]
    async fn fetches_manifest_and_version() {
        let transport = MockTransport::new();
        transport.push_json(&serde_json::from_str::<serde_json::Value>(MANIFEST).expect("清单"));
        transport.push_json(&serde_json::from_str::<serde_json::Value>(VERSION).expect("版本"));

        let client = MetadataClient::mojang(&transport);
        let manifest = client.fetch_manifest().await.expect("拉取清单");
        assert_eq!(manifest.latest.release, "1.21.4");

        let version = client
            .fetch_version_by_id(&manifest, "1.21.4")
            .await
            .expect("拉取版本");
        assert_eq!(version.id, "1.21.4");
        assert_eq!(version.main_class, "net.minecraft.client.main.Main");
    }

    #[tokio::test]
    async fn missing_version_reports_error() {
        let transport = MockTransport::new();
        transport.push_json(&serde_json::from_str::<serde_json::Value>(MANIFEST).expect("清单"));

        let client = MetadataClient::mojang(&transport);
        let manifest = client.fetch_manifest().await.expect("拉取清单");
        let error = client
            .fetch_version_by_id(&manifest, "1.12.2")
            .await
            .expect_err("不存在的版本应失败");
        assert!(matches!(error, NetError::VersionNotFound(_)));
    }

    #[tokio::test]
    async fn manifest_falls_back_to_official_source() {
        let transport = MockTransport::new();
        transport.push(MockResponse {
            status: 500,
            content_length: Some(0),
            chunks: Vec::new(),
        });
        transport.push_json(&serde_json::from_str::<serde_json::Value>(MANIFEST).expect("清单"));

        let client = MetadataClient::with_mirror(&transport, Mirror::Bmclapi);
        let manifest = client.fetch_manifest().await.expect("应回退成功");
        assert_eq!(manifest.latest.release, "1.21.4");
        assert_eq!(transport.urls().len(), 2);
    }

    #[tokio::test]
    async fn version_json_falls_back_to_official_source() {
        let transport = MockTransport::new();
        transport.push(MockResponse {
            status: 500,
            content_length: Some(0),
            chunks: Vec::new(),
        });
        transport.push_json(&serde_json::from_str::<serde_json::Value>(VERSION).expect("版本"));

        let summary: VersionSummary = serde_json::from_value(serde_json::json!({
            "id": "1.21.4",
            "type": "release",
            "url": "https://piston-meta.mojang.com/v1/packages/sha1/1.21.4.json"
        }))
        .expect("摘要");

        let client = MetadataClient::with_mirror(&transport, Mirror::Bmclapi);
        let version = client.fetch_version(&summary).await.expect("应回退成功");
        assert_eq!(version.id, "1.21.4");
        assert_eq!(transport.urls().len(), 2);
        assert!(transport.urls()[0].starts_with("https://bmclapi2.bangbang93.com/"));
        assert!(transport.urls()[1].starts_with("https://piston-meta.mojang.com/"));
    }
}
