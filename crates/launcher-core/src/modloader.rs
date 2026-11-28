//! 模组加载器抽象。
//!
//! 加载器在本地 versions 目录中的版本 JSON 命名遵循 Prism 习惯，例如
//! fabric-loader-0.16.9-1.21.4、1.21.4-forge-47.2.0。这里把「实例的加载器组件」
//! 转换为需要合并的版本 id 序列，再交给 VersionResolver 合并。

use crate::instance::{Instance, ModLoaderKind};

/// 可参与版本合并的加载器。
pub trait ModLoader {
    /// 加载器种类。
    fn kind(&self) -> ModLoaderKind;

    /// 加载器版本，Vanilla 为 None。
    fn loader_version(&self) -> Option<&str>;

    /// 按应用顺序返回版本 id（底层 Minecraft 在前，加载器在上层）。
    ///
    /// 未提供加载器版本时退化为只含 Minecraft 的单层，避免拼出错误的版本 id。
    fn version_ids(&self, minecraft_version: &str) -> Vec<String>;
}

/// ModLoader 的通用实现；后续新增加载器时按 kind 扩展命名即可。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loader {
    kind: ModLoaderKind,
    version: Option<String>,
}

impl Loader {
    /// 用显式种类与版本构造。
    pub fn new(kind: ModLoaderKind, version: Option<String>) -> Self {
        Self { kind, version }
    }

    /// 从实例的 mmc-pack 组件构造；加载器版本缺失时按 Vanilla 处理。
    pub fn from_instance(instance: &Instance) -> Self {
        Self {
            kind: instance.loader(),
            version: instance.loader_version().map(str::to_string),
        }
    }

    /// 加载器版本字符串（去空白后非空才返回）。
    fn normalized_version(&self) -> Option<&str> {
        self.version
            .as_deref()
            .map(str::trim)
            .filter(|version| !version.is_empty())
    }
}

impl ModLoader for Loader {
    fn kind(&self) -> ModLoaderKind {
        self.kind
    }

    fn loader_version(&self) -> Option<&str> {
        self.normalized_version()
    }

    fn version_ids(&self, minecraft_version: &str) -> Vec<String> {
        let minecraft_version = minecraft_version.trim();
        let Some(loader_version) = self.normalized_version() else {
            return vec![minecraft_version.to_string()];
        };

        let loader_id = match self.kind {
            ModLoaderKind::Vanilla => return vec![minecraft_version.to_string()],
            ModLoaderKind::Fabric => {
                format!("fabric-loader-{loader_version}-{minecraft_version}")
            }
            ModLoaderKind::Quilt => {
                format!("quilt-loader-{loader_version}-{minecraft_version}")
            }
            ModLoaderKind::Forge => format!("{minecraft_version}-forge-{loader_version}"),
            ModLoaderKind::NeoForge => format!("neoforge-{loader_version}"),
            ModLoaderKind::LegacyFabric => {
                format!("legacy-fabric-loader-{loader_version}-{minecraft_version}")
            }
            ModLoaderKind::LiteLoader => format!("{minecraft_version}-liteloader-{loader_version}"),
        };

        vec![minecraft_version.to_string(), loader_id]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn vanilla_has_single_layer() {
        let loader = Loader::new(ModLoaderKind::Vanilla, None);
        assert_eq!(loader.version_ids("1.21.4"), vec!["1.21.4"]);
        assert_eq!(loader.version_ids("1.21.4").len(), 1);
        assert!(loader.loader_version().is_none());
    }

    #[test]
    fn loader_naming_conventions() {
        let cases = [
            (ModLoaderKind::Fabric, "fabric-loader-0.16.9-1.21.4"),
            (ModLoaderKind::Quilt, "quilt-loader-0.24.0-1.21.4"),
            (ModLoaderKind::Forge, "1.21.4-forge-47.2.0"),
            (ModLoaderKind::NeoForge, "neoforge-21.1.80"),
            (
                ModLoaderKind::LegacyFabric,
                "legacy-fabric-loader-0.14.0-1.21.4",
            ),
            (ModLoaderKind::LiteLoader, "1.21.4-liteloader-1.12.2"),
        ];

        for (kind, expected) in cases {
            let version = expected
                .strip_prefix("fabric-loader-")
                .or_else(|| expected.strip_prefix("quilt-loader-"))
                .or_else(|| expected.strip_prefix("legacy-fabric-loader-"))
                .or_else(|| expected.strip_prefix("neoforge-"))
                .or_else(|| expected.strip_prefix("1.21.4-forge-"))
                .or_else(|| expected.strip_prefix("1.21.4-liteloader-"))
                .map(|rest| rest.split('-').next().unwrap_or(rest))
                .expect("测试用例应可解析版本号");

            let loader = Loader::new(kind, Some(version.to_string()));
            let ids = loader.version_ids("1.21.4");
            assert_eq!(ids.len(), 2, "{kind:?} 应有两层");
            assert_eq!(ids[0], "1.21.4");
            assert_eq!(ids[1], expected, "{kind:?} 的版本命名不符合预期");
        }
    }

    #[test]
    fn missing_loader_version_falls_back_to_vanilla_layer() {
        let loader = Loader::new(ModLoaderKind::Fabric, Some("   ".to_string()));
        assert_eq!(loader.version_ids("1.21.4"), vec!["1.21.4"]);

        let loader = Loader::new(ModLoaderKind::Fabric, None);
        assert!(loader.loader_version().is_none());
    }

    #[test]
    fn builds_from_instance_pack() {
        let temp = tempdir().expect("临时目录");
        let instance = Instance::create_with_loader(
            temp.path(),
            "Fabric 实例",
            "1.21.4",
            ModLoaderKind::Fabric,
            "0.16.9",
        )
        .expect("创建实例");

        let loader = Loader::from_instance(&instance);
        assert_eq!(loader.kind(), ModLoaderKind::Fabric);
        assert_eq!(loader.loader_version(), Some("0.16.9"));
        assert_eq!(
            loader.version_ids("1.21.4"),
            vec!["1.21.4", "fabric-loader-0.16.9-1.21.4"]
        );
    }
}
