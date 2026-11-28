//! 版本继承合并：处理 Mojang 的 inheritsFrom 链与加载器分层。
//!
//! 加载器（Fabric / Quilt / Forge / NeoForge）的版本 JSON 通过 inheritsFrom 指向
//! 父版本。启动前必须把整条链合并成一份完整的 VersionInfo：
//! - 标量字段子版本优先；
//! - 库按 groupId:artifactId(:classifier) 去重，忽略版本号，子版本优先；
//! - 参数按顺序追加。
//!
//! 此外提供 resolve_layered：按「底层 Minecraft -> 加载器」的顺序合并已独立解析的
//! 版本层，供 mmc-pack 组件装配使用。

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::error::{CoreError, Result};
use crate::manifest::{Arguments, Library, VersionDownloads, VersionInfo};
use crate::modloader::ModLoader;

/// 允许的最大继承层级，防止损坏元数据造成无限递归。
pub const MAX_INHERITANCE_DEPTH: usize = 16;

/// 版本元数据的来源；调用方负责从磁盘或网络取得 VersionInfo。
pub trait VersionSource {
    fn load(&self, id: &str) -> Result<VersionInfo>;
}

impl VersionSource for HashMap<String, VersionInfo> {
    fn load(&self, id: &str) -> Result<VersionInfo> {
        self.get(id)
            .cloned()
            .ok_or_else(|| CoreError::invalid_metadata(format!("版本 {id} 不在本地元数据中")))
    }
}

impl VersionSource for BTreeMap<String, VersionInfo> {
    fn load(&self, id: &str) -> Result<VersionInfo> {
        self.get(id)
            .cloned()
            .ok_or_else(|| CoreError::invalid_metadata(format!("版本 {id} 不在本地元数据中")))
    }
}

/// 沿 inheritsFrom 链合并版本信息。
pub struct VersionResolver<'a, S: VersionSource> {
    source: &'a S,
}

impl<'a, S: VersionSource> VersionResolver<'a, S> {
    pub fn new(source: &'a S) -> Self {
        Self { source }
    }

    /// 解析并合并版本；返回的 inherits_from 一定为 None。
    pub fn resolve(&self, id: &str) -> Result<VersionInfo> {
        self.resolve_with_chain(id).map(|(version, _)| version)
    }

    /// 解析并合并版本，同时返回从子到父的版本 id 链（供 UI 展示与排错）。
    pub fn resolve_with_chain(&self, id: &str) -> Result<(VersionInfo, Vec<String>)> {
        let mut chain = Vec::new();
        let mut ids = Vec::new();
        let mut seen = HashSet::new();
        let mut current = id.trim().to_string();

        if current.is_empty() {
            return Err(CoreError::invalid_metadata("版本 id 为空"));
        }

        loop {
            if !seen.insert(current.clone()) {
                return Err(CoreError::invalid_metadata(format!(
                    "版本继承出现循环：{current}"
                )));
            }
            if chain.len() >= MAX_INHERITANCE_DEPTH {
                return Err(CoreError::invalid_metadata(format!(
                    "版本继承层级超过 {MAX_INHERITANCE_DEPTH} 层"
                )));
            }

            let info = self.source.load(&current)?;
            ids.push(if info.id.is_empty() {
                current.clone()
            } else {
                info.id.clone()
            });

            let parent = info
                .inherits_from
                .clone()
                .map(|parent| parent.trim().to_string())
                .filter(|parent| !parent.is_empty());

            chain.push(info);
            match parent {
                Some(parent) => current = parent,
                None => break,
            }
        }

        let merged = merge_chain(chain)?;
        Ok((merged, ids))
    }

    /// 合并多个已安装的版本层：ids[0] 为底层，后者覆盖前者。
    ///
    /// 除第一层外，其余层只取自身声明的内容（不展开它们的 inheritsFrom），
    /// 因此调用方应保证 ids[0] 是这些层的共同父版本。
    pub fn resolve_layered(&self, ids: &[String]) -> Result<VersionInfo> {
        let mut iterator = ids.iter();
        let base_id = iterator
            .next()
            .ok_or_else(|| CoreError::invalid_metadata("版本层列表为空"))?;

        let mut merged = self.resolve(base_id)?;
        for id in iterator {
            let layer = self.source.load(id)?;
            merge_into(&mut merged, layer);
        }
        Ok(merged)
    }

    /// 按加载器的分层顺序解析实例版本。
    pub fn resolve_with_loader(
        &self,
        minecraft_version: &str,
        loader: &dyn ModLoader,
    ) -> Result<VersionInfo> {
        let ids = loader.version_ids(minecraft_version);
        self.resolve_layered(&ids)
    }
}

fn merge_chain(chain: Vec<VersionInfo>) -> Result<VersionInfo> {
    let mut iterator = chain.into_iter().rev();
    let mut merged = iterator
        .next()
        .ok_or_else(|| CoreError::invalid_metadata("版本继承链为空"))?;
    merged.inherits_from = None;

    for child in iterator {
        merge_into(&mut merged, child);
    }

    Ok(merged)
}

fn merge_into(base: &mut VersionInfo, child: VersionInfo) {
    if !child.id.is_empty() {
        base.id = child.id;
    }
    if child.version_type.is_some() {
        base.version_type = child.version_type;
    }
    if !child.time.is_empty() {
        base.time = child.time;
    }
    if !child.release_time.is_empty() {
        base.release_time = child.release_time;
    }
    if child.sha1.is_some() {
        base.sha1 = child.sha1;
    }
    if child.compliance_level.is_some() {
        base.compliance_level = child.compliance_level;
    }
    if !child.main_class.is_empty() {
        base.main_class = child.main_class;
    }
    if child.minimum_launcher_version.is_some() {
        base.minimum_launcher_version = child.minimum_launcher_version;
    }
    if !child.assets.is_empty() {
        base.assets = child.assets;
    }
    if child.asset_index.is_some() {
        base.asset_index = child.asset_index;
    }
    merge_downloads(&mut base.downloads, child.downloads);
    if child.java_version.is_some() {
        base.java_version = child.java_version;
    }
    merge_libraries(&mut base.libraries, child.libraries);
    merge_arguments(&mut base.arguments, child.arguments);
    if child.minecraft_arguments.is_some() {
        base.minecraft_arguments = child.minecraft_arguments;
    }
    if child.logging.is_some() {
        base.logging = child.logging;
    }
    if child.jar.is_some() {
        base.jar = child.jar;
    }
    if child.priority.is_some() {
        base.priority = child.priority;
    }
    if let Some(child_data) = child.data {
        base.data = Some(match base.data.take() {
            Some(serde_json::Value::Object(mut merged)) => {
                if let serde_json::Value::Object(child_map) = child_data {
                    merged.extend(child_map);
                }
                serde_json::Value::Object(merged)
            }
            _ => child_data,
        });
    }
    base.inherits_from = None;
}

fn merge_downloads(base: &mut VersionDownloads, child: VersionDownloads) {
    if child.client.is_some() {
        base.client = child.client;
    }
    if child.server.is_some() {
        base.server = child.server;
    }
    if child.client_mappings.is_some() {
        base.client_mappings = child.client_mappings;
    }
    if child.server_mappings.is_some() {
        base.server_mappings = child.server_mappings;
    }
    if child.windows_server.is_some() {
        base.windows_server = child.windows_server;
    }
}

/// 子版本覆盖原版同名库：按 groupId:artifactId(:classifier) 判定冲突，忽略版本号，
/// 保证加载器声明的 ASM / Guava 等库优先进入 classpath。
fn merge_libraries(base: &mut Vec<Library>, child: Vec<Library>) {
    if child.is_empty() {
        return;
    }

    let overridden: HashSet<String> = child
        .iter()
        .map(Library::conflict_key)
        .filter(|key| !key.is_empty())
        .collect();

    if !overridden.is_empty() {
        base.retain(|library| !overridden.contains(&library.conflict_key()));
    }
    base.extend(child);
}

fn merge_arguments(base: &mut Option<Arguments>, child: Option<Arguments>) {
    match (base.as_mut(), child) {
        (Some(existing), Some(child)) => {
            existing.game.extend(child.game);
            existing.jvm.extend(child.jvm);
        }
        (None, Some(child)) => *base = Some(child),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modloader::Loader;

    fn version(
        id: &str,
        parent: Option<&str>,
        main_class: &str,
        library_names: &[&str],
    ) -> VersionInfo {
        let libraries: Vec<serde_json::Value> = library_names
            .iter()
            .map(|name| serde_json::json!({ "name": name }))
            .collect();

        let mut value = serde_json::json!({
            "id": id,
            "mainClass": main_class,
            "libraries": libraries,
        });
        if let Some(parent) = parent {
            value["inheritsFrom"] = serde_json::Value::String(parent.to_string());
        }
        serde_json::from_value(value).expect("测试版本 JSON 应可解析")
    }

    fn windows() -> crate::OsEnvironment {
        crate::OsEnvironment::new(crate::OsName::Windows, crate::Arch::X86_64)
    }

    fn fixtures() -> HashMap<String, VersionInfo> {
        let mut source = HashMap::new();

        let mut vanilla = version(
            "1.21.4",
            None,
            "net.minecraft.client.main.Main",
            &[
                "com.example:a:1.0",
                "com.example:b:1.0",
                "com.example:asm:9.6",
            ],
        );
        vanilla.version_type = Some(crate::manifest::VersionType::Release);
        vanilla.assets = "19".to_string();
        vanilla.arguments = Some(
            serde_json::from_value(serde_json::json!({
                "game": ["--vanilla"],
                "jvm": ["-Djava.library.path=x", "-cp", "x"]
            }))
            .expect("参数应可解析"),
        );
        vanilla.downloads.client = Some(
            serde_json::from_value(serde_json::json!({
                "sha1": "client-sha1",
                "size": 100,
                "url": "https://example.invalid/client.jar"
            }))
            .expect("客户端下载项应可解析"),
        );
        vanilla.java_version = Some(
            serde_json::from_value(serde_json::json!({
                "component": "java-runtime-delta",
                "majorVersion": 21
            }))
            .expect("Java 版本应可解析"),
        );
        source.insert("1.21.4".to_string(), vanilla);

        let mut fabric = version(
            "fabric-loader-0.16.9-1.21.4",
            Some("1.21.4"),
            "net.fabricmc.loader.impl.launch.knot.KnotClient",
            &[
                "com.example:b:2.0",
                "com.example:asm:9.7",
                "net.fabricmc:fabric-loader:0.16.9",
            ],
        );
        fabric.arguments = Some(
            serde_json::from_value(serde_json::json!({
                "game": ["--fabric"],
                "jvm": ["-Dfabric=true"]
            }))
            .expect("参数应可解析"),
        );
        source.insert("fabric-loader-0.16.9-1.21.4".to_string(), fabric);

        source
    }

    #[test]
    fn merges_parent_and_child() {
        let source = fixtures();
        let resolver = VersionResolver::new(&source);
        let (merged, chain) = resolver
            .resolve_with_chain("fabric-loader-0.16.9-1.21.4")
            .expect("合并应成功");

        assert_eq!(chain.len(), 2);
        assert_eq!(chain[0], "fabric-loader-0.16.9-1.21.4");
        assert_eq!(chain[1], "1.21.4");

        assert_eq!(merged.id, "fabric-loader-0.16.9-1.21.4");
        assert_eq!(
            merged.main_class,
            "net.fabricmc.loader.impl.launch.knot.KnotClient"
        );
        assert_eq!(merged.assets, "19");
        assert!(merged.inherits_from.is_none());
        assert_eq!(
            merged.java_version.map(|version| version.major_version),
            Some(21)
        );
        assert!(merged.downloads.client.is_some());

        let names: Vec<&str> = merged
            .libraries
            .iter()
            .map(|library| library.name.as_str())
            .collect();
        assert_eq!(
            names,
            vec![
                "com.example:a:1.0",
                "com.example:b:2.0",
                "com.example:asm:9.7",
                "net.fabricmc:fabric-loader:0.16.9"
            ]
        );
    }

    #[test]
    fn loader_libraries_win_over_vanilla_versions() {
        let source = fixtures();
        let resolver = VersionResolver::new(&source);
        let merged = resolver
            .resolve("fabric-loader-0.16.9-1.21.4")
            .expect("合并应成功");

        let asm: Vec<&str> = merged
            .libraries
            .iter()
            .filter(|library| library.conflict_key().starts_with("com.example:asm"))
            .map(|library| library.name.as_str())
            .collect();
        assert_eq!(asm, vec!["com.example:asm:9.7"]);

        let b: Vec<&str> = merged
            .libraries
            .iter()
            .filter(|library| library.conflict_key().starts_with("com.example:b"))
            .map(|library| library.name.as_str())
            .collect();
        assert_eq!(b, vec!["com.example:b:2.0"]);
    }

    #[test]
    fn merges_three_levels_with_child_override() {
        let mut source = fixtures();
        let mut child = version(
            "fabric-loader-0.16.9-1.21.4-custom",
            Some("fabric-loader-0.16.9-1.21.4"),
            "com.example.CustomMain",
            &["net.fabricmc:fabric-loader:0.16.9"],
        );
        child.arguments = Some(
            serde_json::from_value(serde_json::json!({ "game": ["--custom"] }))
                .expect("参数应可解析"),
        );
        source.insert("fabric-loader-0.16.9-1.21.4-custom".to_string(), child);

        let resolver = VersionResolver::new(&source);
        let merged = resolver
            .resolve("fabric-loader-0.16.9-1.21.4-custom")
            .expect("三级合并应成功");

        assert_eq!(merged.main_class, "com.example.CustomMain");
        assert_eq!(
            merged.java_version.map(|version| version.major_version),
            Some(21)
        );
        let names: Vec<&str> = merged
            .libraries
            .iter()
            .map(|library| library.name.as_str())
            .collect();
        assert_eq!(
            names,
            vec![
                "com.example:a:1.0",
                "com.example:b:2.0",
                "com.example:asm:9.7",
                "net.fabricmc:fabric-loader:0.16.9"
            ]
        );
        let arguments = merged.arguments.expect("应有合并后的参数");
        assert_eq!(
            arguments.game_args(&windows()),
            vec![
                "--vanilla".to_string(),
                "--fabric".to_string(),
                "--custom".to_string()
            ]
        );
    }

    #[test]
    fn resolve_layered_uses_raw_component_content() {
        let source = fixtures();
        let resolver = VersionResolver::new(&source);
        let merged = resolver
            .resolve_layered(&[
                "1.21.4".to_string(),
                "fabric-loader-0.16.9-1.21.4".to_string(),
            ])
            .expect("分层合并应成功");

        assert_eq!(merged.id, "fabric-loader-0.16.9-1.21.4");
        assert_eq!(
            merged.main_class,
            "net.fabricmc.loader.impl.launch.knot.KnotClient"
        );

        let names: Vec<&str> = merged
            .libraries
            .iter()
            .map(|library| library.name.as_str())
            .collect();
        assert_eq!(
            names,
            vec![
                "com.example:a:1.0",
                "com.example:b:2.0",
                "com.example:asm:9.7",
                "net.fabricmc:fabric-loader:0.16.9"
            ]
        );

        let arguments = merged.arguments.expect("应有参数");
        assert_eq!(
            arguments.game_args(&windows()),
            vec!["--vanilla".to_string(), "--fabric".to_string()]
        );
    }

    #[test]
    fn resolve_with_loader_uses_loader_naming() {
        let source = fixtures();
        let resolver = VersionResolver::new(&source);
        let loader = Loader::new(crate::ModLoaderKind::Fabric, Some("0.16.9".to_string()));
        let merged = resolver
            .resolve_with_loader("1.21.4", &loader)
            .expect("按加载器解析应成功");

        assert_eq!(merged.id, "fabric-loader-0.16.9-1.21.4");
        assert_eq!(
            merged.main_class,
            "net.fabricmc.loader.impl.launch.knot.KnotClient"
        );
    }

    #[test]
    fn detects_inheritance_cycles() {
        let mut source = HashMap::new();
        source.insert("a".to_string(), version("a", Some("b"), "A", &[]));
        source.insert("b".to_string(), version("b", Some("a"), "B", &[]));

        let resolver = VersionResolver::new(&source);
        let error = resolver.resolve("a").expect_err("循环应失败");
        assert!(error.to_string().contains("循环"));
    }

    #[test]
    fn detects_excessive_depth() {
        let mut source = HashMap::new();
        source.insert("v0".to_string(), version("v0", None, "Main", &[]));
        for index in 1..=MAX_INHERITANCE_DEPTH {
            source.insert(
                format!("v{index}"),
                version(
                    &format!("v{index}"),
                    Some(&format!("v{}", index - 1)),
                    "Main",
                    &[],
                ),
            );
        }

        let resolver = VersionResolver::new(&source);
        let error = resolver
            .resolve(&format!("v{MAX_INHERITANCE_DEPTH}"))
            .expect_err("超深继承应失败");
        assert!(error.to_string().contains("层级"));
    }

    #[test]
    fn missing_parent_reports_error() {
        let source = fixtures();
        let resolver = VersionResolver::new(&source);
        let error = resolver
            .resolve("not-installed")
            .expect_err("缺失版本应失败");
        assert!(error.to_string().contains("not-installed"));
    }

    #[test]
    fn empty_id_is_rejected() {
        let source = fixtures();
        let resolver = VersionResolver::new(&source);
        assert!(resolver.resolve("   ").is_err());
        assert!(resolver.resolve_layered(&[]).is_err());
    }
}
