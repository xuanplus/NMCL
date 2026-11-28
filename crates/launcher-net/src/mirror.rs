//! 下载源（镜像）抽象。
//!
//! 官方源在部分网络下访问 resources.download.minecraft.net 会挂起，因此提供
//! BMCLAPI 国内镜像。经实测可用：
//! - 清单：/mc/game/version_manifest_v2.json
//! - 版本 JSON：/v1/packages/<sha1>/<version>.json
//! - 库：/maven/<groupId 路径>
//! - 资源对象：/assets/<hash 前两位>/<hash>
//!
//! 资源索引与日志配置仍走官方 piston-meta / piston-data（镜像会回落到文档页）。

/// 下载源。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Mirror {
    #[default]
    Official,
    Bmclapi,
}

impl Mirror {
    /// BMCLAPI 网关地址。
    pub const BMCLAPI_BASE: &'static str = "https://bmclapi2.bangbang93.com";
    /// 官方清单地址。
    pub const OFFICIAL_MANIFEST: &'static str =
        "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
    /// BMCLAPI 清单地址。
    pub const BMCLAPI_MANIFEST: &'static str =
        "https://bmclapi2.bangbang93.com/mc/game/version_manifest_v2.json";

    /// 展示名称。
    pub fn label(&self) -> &'static str {
        match self {
            Self::Official => "官方源",
            Self::Bmclapi => "BMCLAPI（国内镜像）",
        }
    }

    /// 解析配置值。
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "" | "official" | "mojang" => Some(Self::Official),
            "bmclapi" | "bmcl" => Some(Self::Bmclapi),
            _ => None,
        }
    }

    /// 从环境变量 NMCL_MIRROR 读取，默认官方源。
    pub fn from_env() -> Self {
        match std::env::var("NMCL_MIRROR") {
            Ok(value) => Self::from_name(&value).unwrap_or(Self::Official),
            Err(_) => Self::Official,
        }
    }

    /// 版本清单地址。
    pub fn manifest_url(&self) -> &'static str {
        match self {
            Self::Official => Self::OFFICIAL_MANIFEST,
            Self::Bmclapi => Self::BMCLAPI_MANIFEST,
        }
    }

    /// 重写库与资源对象的下载地址；未识别的地址原样返回。
    pub fn rewrite(&self, url: &str) -> String {
        if matches!(self, Self::Official) {
            return url.to_string();
        }

        let base = Self::BMCLAPI_BASE;
        if let Some(rest) = url.strip_prefix("https://libraries.minecraft.net/") {
            return format!("{base}/maven/{rest}");
        }
        if let Some(rest) = url.strip_prefix("https://resources.download.minecraft.net/") {
            return format!("{base}/assets/{rest}");
        }
        url.to_string()
    }

    /// 重写 Fabric Meta 地址；BMCLAPI 提供 /fabric-meta 前缀。
    pub fn rewrite_fabric_meta(&self, url: &str) -> String {
        if matches!(self, Self::Official) {
            return url.to_string();
        }
        match url.strip_prefix("https://meta.fabricmc.net/v2") {
            Some(rest) => format!("{}/fabric-meta/v2{rest}", Self::BMCLAPI_BASE),
            None => url.to_string(),
        }
    }

    /// 重写 Quilt Meta 地址；BMCLAPI 目前可能不提供该前缀，调用方必须保留官方回退。
    pub fn rewrite_quilt_meta(&self, url: &str) -> String {
        if matches!(self, Self::Official) {
            return url.to_string();
        }
        match url.strip_prefix("https://meta.quiltmc.org/v3") {
            Some(rest) => format!("{}/quilt-meta/v3{rest}", Self::BMCLAPI_BASE),
            None => url.to_string(),
        }
    }

    /// 重写版本 JSON 地址（只用于 MetadataClient，资源索引不经过它）。
    pub fn rewrite_version_json(&self, url: &str) -> String {
        if matches!(self, Self::Official) {
            return url.to_string();
        }

        let base = Self::BMCLAPI_BASE;
        for host in [
            "https://piston-meta.mojang.com",
            "https://launchermeta.mojang.com",
        ] {
            if let Some(rest) = url.strip_prefix(host) {
                return format!("{base}{rest}");
            }
        }
        url.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn official_keeps_urls() {
        let mirror = Mirror::Official;
        let url = "https://libraries.minecraft.net/org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3.jar";
        assert_eq!(mirror.rewrite(url), url);
        assert_eq!(
            mirror.rewrite_version_json("https://piston-meta.mojang.com/x"),
            "https://piston-meta.mojang.com/x"
        );
        assert_eq!(mirror.manifest_url(), Mirror::OFFICIAL_MANIFEST);
    }

    #[test]
    fn bmclapi_rewrites_libraries() {
        let mirror = Mirror::Bmclapi;
        assert_eq!(
            mirror.rewrite("https://libraries.minecraft.net/org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3.jar"),
            "https://bmclapi2.bangbang93.com/maven/org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3.jar"
        );
    }

    #[test]
    fn bmclapi_rewrites_asset_objects() {
        let mirror = Mirror::Bmclapi;
        let hash = "b62ca8ec10d07e6bf5ac8dae0c8c1d2e6a1e3356";
        assert_eq!(
            mirror.rewrite(&format!(
                "https://resources.download.minecraft.net/b6/{hash}"
            )),
            format!("https://bmclapi2.bangbang93.com/assets/b6/{hash}")
        );
    }

    #[test]
    fn rewrites_loader_meta_for_mirror() {
        let mirror = Mirror::Bmclapi;
        assert_eq!(
            mirror.rewrite_fabric_meta("https://meta.fabricmc.net/v2/versions/loader/1.21.4"),
            "https://bmclapi2.bangbang93.com/fabric-meta/v2/versions/loader/1.21.4"
        );
        assert_eq!(
            mirror.rewrite_quilt_meta("https://meta.quiltmc.org/v3/versions/loader/1.21.4"),
            "https://bmclapi2.bangbang93.com/quilt-meta/v3/versions/loader/1.21.4"
        );
        assert_eq!(
            Mirror::Official
                .rewrite_fabric_meta("https://meta.fabricmc.net/v2/versions/loader/1.21.4"),
            "https://meta.fabricmc.net/v2/versions/loader/1.21.4"
        );
    }

    #[test]
    fn bmclapi_rewrites_version_json_only() {
        let mirror = Mirror::Bmclapi;
        assert_eq!(
            mirror.rewrite_version_json(
                "https://piston-meta.mojang.com/v1/packages/sha1/1.21.4.json"
            ),
            "https://bmclapi2.bangbang93.com/v1/packages/sha1/1.21.4.json"
        );
        // 资源索引不经过 rewrite_version_json，保持官方地址。
        assert_eq!(
            mirror.rewrite("https://piston-meta.mojang.com/v1/packages/sha1/19.json"),
            "https://piston-meta.mojang.com/v1/packages/sha1/19.json"
        );
        assert_eq!(mirror.manifest_url(), Mirror::BMCLAPI_MANIFEST);
    }

    #[test]
    fn unknown_hosts_are_unchanged() {
        let mirror = Mirror::Bmclapi;
        let url = "https://example.invalid/file.jar";
        assert_eq!(mirror.rewrite(url), url);
        assert_eq!(mirror.rewrite_version_json(url), url);
    }

    #[test]
    fn parses_names_and_defaults() {
        assert_eq!(Mirror::from_name("bmclapi"), Some(Mirror::Bmclapi));
        assert_eq!(Mirror::from_name("BMCL"), Some(Mirror::Bmclapi));
        assert_eq!(Mirror::from_name("official"), Some(Mirror::Official));
        assert_eq!(Mirror::from_name("unknown"), None);
        assert_eq!(Mirror::default(), Mirror::Official);
    }
}
