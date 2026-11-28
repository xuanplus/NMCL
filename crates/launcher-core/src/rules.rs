//! Mojang 规则引擎：allow / disallow 匹配。
//!
//! 求值语义与官方启动器保持一致：
//! 1. 规则列表为空时一律允许；
//! 2. 否则从「不允许」开始，按声明顺序遍历，每条命中的规则用其 action 覆盖结果；
//! 3. 规则内未声明的字段表示「不限制」，全部声明的条件都满足才算命中。
//!
//! 支持的操作系统：windows、osx（macOS）、linux；
//! 支持的架构：x86、x86_64、arm、aarch64（含 arm64 别名）。

use std::collections::HashMap;
use std::fmt;

use regex::Regex;
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// 操作系统名称。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OsName {
    Windows,
    Osx,
    Linux,
    /// 无法识别或不受支持的系统；规则中出现时永不与已知系统相等。
    Unknown,
}

impl OsName {
    /// 转为 Mojang 元数据中的拼写。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Osx => "osx",
            Self::Linux => "linux",
            Self::Unknown => "unknown",
        }
    }

    /// 解析元数据中的系统名，兼容 macos / darwin 等别名。
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "windows" | "win32" => Self::Windows,
            "osx" | "macos" | "mac" | "darwin" => Self::Osx,
            "linux" => Self::Linux,
            _ => Self::Unknown,
        }
    }

    /// 当前进程所在系统。
    pub fn current() -> Self {
        Self::parse(std::env::consts::OS)
    }
}

impl fmt::Display for OsName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl Serialize for OsName {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for OsName {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct OsNameVisitor;

        impl Visitor<'_> for OsNameVisitor {
            type Value = OsName;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("操作系统名称字符串")
            }

            fn visit_str<E>(self, value: &str) -> std::result::Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(OsName::parse(value))
            }
        }

        deserializer.deserialize_str(OsNameVisitor)
    }
}

/// CPU 架构。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Arch {
    X86,
    X86_64,
    Arm,
    Aarch64,
    Unknown,
}

impl Arch {
    /// 转为 Mojang 元数据中的拼写。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::X86 => "x86",
            Self::X86_64 => "x86_64",
            Self::Arm => "arm",
            Self::Aarch64 => "aarch64",
            Self::Unknown => "unknown",
        }
    }

    /// 解析元数据中的架构名，兼容 amd64 / arm64 / aarch64 等写法。
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "x86" | "i386" | "i486" | "i586" | "i686" | "x86_32" => Self::X86,
            "x86_64" | "x86-64" | "amd64" | "x64" => Self::X86_64,
            "arm" | "armv6" | "armv7" | "armhf" | "arm32" => Self::Arm,
            "aarch64" | "arm64" | "armv8" => Self::Aarch64,
            _ => Self::Unknown,
        }
    }

    /// 当前进程所在架构。
    pub fn current() -> Self {
        Self::parse(std::env::consts::ARCH)
    }

    /// 是否为 64 位架构，用于 natives 占位符替换（64 / 32）。
    pub const fn is_64bit(self) -> bool {
        matches!(self, Self::X86_64 | Self::Aarch64)
    }
}

impl fmt::Display for Arch {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl Serialize for Arch {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Arch {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct ArchVisitor;

        impl Visitor<'_> for ArchVisitor {
            type Value = Arch;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("CPU 架构字符串")
            }

            fn visit_str<E>(self, value: &str) -> std::result::Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(Arch::parse(value))
            }
        }

        deserializer.deserialize_str(ArchVisitor)
    }
}

/// 规则动作。未知动作按 disallow 处理（fail-closed），避免把第三方元数据中的
/// 拼写错误当作放行。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleAction {
    Allow,
    Disallow,
}

impl RuleAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Disallow => "disallow",
        }
    }
}

impl Serialize for RuleAction {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for RuleAction {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct RuleActionVisitor;

        impl Visitor<'_> for RuleActionVisitor {
            type Value = RuleAction;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("allow 或 disallow")
            }

            fn visit_str<E>(self, value: &str) -> std::result::Result<Self::Value, E>
            where
                E: de::Error,
            {
                match value.trim().to_ascii_lowercase().as_str() {
                    "allow" => Ok(RuleAction::Allow),
                    "disallow" => Ok(RuleAction::Disallow),
                    other => {
                        tracing::warn!(action = other, "未知的规则动作，按 disallow 处理");
                        Ok(RuleAction::Disallow)
                    }
                }
            }
        }

        deserializer.deserialize_str(RuleActionVisitor)
    }
}

impl fmt::Display for RuleAction {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// 规则的操作系统约束。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OsRule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// 系统版本正则，例如 ^10\\. 匹配 Windows 10/11。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arch: Option<String>,
}

/// 单条 allow / disallow 规则。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Rule {
    pub action: RuleAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os: Option<OsRule>,
    /// 特性开关要求；未开启的特性一律视为 false。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub features: Option<HashMap<String, bool>>,
}

impl Rule {
    /// 构造只约束系统的规则。
    pub fn os(action: RuleAction, os: OsRule) -> Self {
        Self {
            action,
            os: Some(os),
            features: None,
        }
    }

    /// 构造只约束特性的规则。
    pub fn features(action: RuleAction, features: HashMap<String, bool>) -> Self {
        Self {
            action,
            os: None,
            features: Some(features),
        }
    }
}

/// 运行环境快照，规则求值的唯一输入。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OsEnvironment {
    pub name: OsName,
    pub arch: Arch,
    /// 系统版本字符串，例如 Windows 的 10.0.22631；无法探测时为 None。
    pub version: Option<String>,
    /// 启动器特性，例如 is_demo_user、has_custom_resolution。
    pub features: HashMap<String, bool>,
}

impl Default for OsEnvironment {
    fn default() -> Self {
        Self::current()
    }
}

impl OsEnvironment {
    /// 用显式系统与架构构造（测试、模拟其他平台时使用）。
    pub fn new(name: OsName, arch: Arch) -> Self {
        Self {
            name,
            arch,
            version: None,
            features: HashMap::new(),
        }
    }

    /// 追加系统版本。
    pub fn with_version(mut self, version: impl Into<String>) -> Self {
        self.version = Some(version.into());
        self
    }

    /// 追加一个特性开关。
    pub fn with_feature(mut self, feature: impl Into<String>, enabled: bool) -> Self {
        self.features.insert(feature.into(), enabled);
        self
    }

    /// 运行时修改特性开关。
    pub fn set_feature(&mut self, feature: impl Into<String>, enabled: bool) {
        self.features.insert(feature.into(), enabled);
    }

    /// 读取特性开关，未声明的特性视为关闭。
    pub fn feature_enabled(&self, feature: &str) -> bool {
        self.features.get(feature).copied().unwrap_or(false)
    }

    /// 探测当前进程的运行环境。系统版本探测失败时返回 None，不影响其余匹配。
    pub fn current() -> Self {
        Self {
            name: OsName::current(),
            arch: Arch::current(),
            version: detect_os_version(),
            features: HashMap::new(),
        }
    }

    /// 判断单条规则是否命中当前环境。
    pub fn matches(&self, rule: &Rule) -> bool {
        if let Some(os) = &rule.os {
            if let Some(name) = &os.name {
                if OsName::parse(name) != self.name {
                    return false;
                }
            }
            if let Some(arch) = &os.arch {
                if Arch::parse(arch) != self.arch {
                    return false;
                }
            }
            if let Some(pattern) = &os.version {
                match &self.version {
                    Some(version) => {
                        if !version_matches(pattern, version) {
                            return false;
                        }
                    }
                    // 无法确知系统版本时不应用该规则，避免误杀。
                    None => return false,
                }
            }
        }

        if let Some(features) = &rule.features {
            for (feature, expected) in features {
                if self.feature_enabled(feature) != *expected {
                    return false;
                }
            }
        }

        true
    }
}

/// 求值一组规则：空列表放行，否则拒绝优先、按顺序覆盖。
pub fn is_allowed(rules: &[Rule], environment: &OsEnvironment) -> bool {
    if rules.is_empty() {
        return true;
    }

    let mut allowed = false;
    for rule in rules {
        if environment.matches(rule) {
            allowed = matches!(rule.action, RuleAction::Allow);
        }
    }
    allowed
}

/// 可复用的规则集合，序列化形式与 Mojang 的规则数组完全一致。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RuleSet {
    rules: Vec<Rule>,
}

impl RuleSet {
    pub fn new(rules: Vec<Rule>) -> Self {
        Self { rules }
    }

    pub fn empty() -> Self {
        Self::default()
    }

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    pub fn push(&mut self, rule: Rule) {
        self.rules.push(rule);
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// 按当前环境求值。
    pub fn allows(&self, environment: &OsEnvironment) -> bool {
        is_allowed(&self.rules, environment)
    }
}

impl From<Vec<Rule>> for RuleSet {
    fn from(rules: Vec<Rule>) -> Self {
        Self::new(rules)
    }
}

impl FromIterator<Rule> for RuleSet {
    fn from_iter<T: IntoIterator<Item = Rule>>(iter: T) -> Self {
        Self::new(iter.into_iter().collect())
    }
}

/// 系统版本正则匹配；非法正则退化为前缀比较并记录警告，绝不 panic。
fn version_matches(pattern: &str, actual: &str) -> bool {
    if pattern.trim().is_empty() {
        return true;
    }

    match Regex::new(pattern) {
        Ok(regex) => regex.is_match(actual),
        Err(error) => {
            tracing::warn!(pattern, error = %error, "os.version 不是合法正则，退化为前缀比较");
            let prefix = pattern.trim_end_matches(['^', '$', '.']);
            actual.starts_with(prefix)
        }
    }
}

fn detect_os_version() -> Option<String> {
    if let Ok(value) = std::env::var("NMCL_OS_VERSION") {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }

    platform_os_version()
}

#[cfg(windows)]
fn platform_os_version() -> Option<String> {
    windows_version()
}

#[cfg(target_os = "macos")]
fn platform_os_version() -> Option<String> {
    macos_version()
}

#[cfg(target_os = "linux")]
fn platform_os_version() -> Option<String> {
    linux_version()
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
fn platform_os_version() -> Option<String> {
    None
}

/// 通过 ntdll 的 RtlGetVersion 读取真实系统版本，避免 GetVersionEx 的兼容层谎言。
#[cfg(windows)]
fn windows_version() -> Option<String> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;

    type RtlGetVersionFn = unsafe extern "system" fn(*mut OSVERSIONINFOW) -> i32;

    let module_name: Vec<u16> = "ntdll.dll"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let proc_name = b"RtlGetVersion\0";

    // SAFETY: ntdll.dll 在每个 Windows 进程中均已加载；这里只把
    // GetProcAddress 返回的函数指针转换为 WDK 文档声明的签名后调用，
    // 并保证传入的结构体尺寸字段正确。
    unsafe {
        let module = GetModuleHandleW(module_name.as_ptr());
        if module.is_null() {
            return None;
        }

        let raw = GetProcAddress(module, proc_name.as_ptr())?;
        let rtl_get_version: RtlGetVersionFn = std::mem::transmute(raw);

        let mut info: OSVERSIONINFOW = std::mem::zeroed();
        info.dwOSVersionInfoSize = std::mem::size_of::<OSVERSIONINFOW>() as u32;
        if rtl_get_version(&mut info) != 0 {
            return None;
        }

        Some(format!(
            "{}.{}.{}",
            info.dwMajorVersion, info.dwMinorVersion, info.dwBuildNumber
        ))
    }
}

#[cfg(target_os = "macos")]
fn macos_version() -> Option<String> {
    let text = std::fs::read_to_string("/System/Library/CoreServices/SystemVersion.plist").ok()?;
    extract_plist_string(&text, "ProductVersion")
}

#[cfg(target_os = "macos")]
fn extract_plist_string(text: &str, key: &str) -> Option<String> {
    let key_tag = format!("<key>{key}</key>");
    let start = text.find(&key_tag)? + key_tag.len();
    let rest = &text[start..];
    let value_start = rest.find("<string>")? + "<string>".len();
    let rest = &rest[value_start..];
    let value_end = rest.find("</string>")?;
    let value = rest[..value_end].trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

#[cfg(target_os = "linux")]
fn linux_version() -> Option<String> {
    if let Ok(text) = std::fs::read_to_string("/etc/os-release") {
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("VERSION_ID=") {
                let value = rest.trim().trim_matches('"').trim_matches('\'');
                if !value.is_empty() {
                    return Some(value.to_string());
                }
            }
        }
    }

    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").ok()?;
    let kernel = kernel.trim();
    if kernel.is_empty() {
        None
    } else {
        Some(kernel.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_rule(json: &str) -> Rule {
        serde_json::from_str(json).expect("测试规则应可解析")
    }

    fn windows() -> OsEnvironment {
        OsEnvironment::new(OsName::Windows, Arch::X86_64).with_version("10.0.22631")
    }

    fn linux() -> OsEnvironment {
        OsEnvironment::new(OsName::Linux, Arch::X86_64).with_version("6.8.0")
    }

    fn macos() -> OsEnvironment {
        OsEnvironment::new(OsName::Osx, Arch::Aarch64).with_version("14.5")
    }

    #[test]
    fn empty_rules_allow_everything() {
        assert!(is_allowed(&[], &windows()));
        assert!(is_allowed(&[], &linux()));
    }

    #[test]
    fn allow_all_then_disallow_osx() {
        let rules = vec![
            parse_rule(r#"{"action":"allow"}"#),
            parse_rule(r#"{"action":"disallow","os":{"name":"osx"}}"#),
        ];

        assert!(is_allowed(&rules, &windows()));
        assert!(is_allowed(&rules, &linux()));
        assert!(!is_allowed(&rules, &macos()));
    }

    #[test]
    fn only_allow_windows_excludes_linux() {
        let rules = vec![parse_rule(r#"{"action":"allow","os":{"name":"windows"}}"#)];

        assert!(is_allowed(&rules, &windows()));
        assert!(!is_allowed(&rules, &linux()));
    }

    #[test]
    fn last_matching_rule_wins() {
        let rules = vec![
            parse_rule(r#"{"action":"allow"}"#),
            parse_rule(r#"{"action":"disallow"}"#),
            parse_rule(r#"{"action":"allow","os":{"name":"linux"}}"#),
        ];

        assert!(!is_allowed(&rules, &windows()));
        assert!(is_allowed(&rules, &linux()));
    }

    #[test]
    fn architecture_filtering() {
        let rules = vec![parse_rule(r#"{"action":"allow","os":{"arch":"x86_64"}}"#)];

        assert!(is_allowed(&rules, &windows()));
        assert!(!is_allowed(
            &rules,
            &OsEnvironment::new(OsName::Windows, Arch::X86)
        ));
        assert_eq!(Arch::parse("arm64"), Arch::Aarch64);
        assert_eq!(Arch::parse("amd64"), Arch::X86_64);
    }

    #[test]
    fn feature_filtering_uses_false_for_missing_features() {
        let rules = vec![parse_rule(
            r#"{"action":"allow","features":{"is_demo_user":true}}"#,
        )];

        assert!(!is_allowed(&rules, &windows()));
        assert!(is_allowed(
            &rules,
            &windows().with_feature("is_demo_user", true)
        ));
        assert!(!is_allowed(
            &rules,
            &windows().with_feature("is_demo_user", false)
        ));
    }

    #[test]
    fn os_version_regex() {
        let rules = vec![parse_rule(
            r#"{"action":"allow","os":{"name":"windows","version":"^10\\."}}"#,
        )];

        assert!(is_allowed(&rules, &windows()));
        assert!(!is_allowed(
            &rules,
            &OsEnvironment::new(OsName::Windows, Arch::X86_64).with_version("6.1.7601")
        ));
        assert!(!is_allowed(
            &rules,
            &OsEnvironment::new(OsName::Windows, Arch::X86_64)
        ));
    }

    #[test]
    fn version_regex_and_invalid_pattern_fallback() {
        assert!(version_matches("10.", "10.0.22631"));
        assert!(!version_matches("10.", "6.1.7601"));
        assert!(version_matches("^10$", "10"));
        assert!(!version_matches("(", "10.0.22631"));
    }

    #[test]
    fn unknown_action_is_treated_as_disallow() {
        let rules = vec![
            parse_rule(r#"{"action":"allow"}"#),
            parse_rule(r#"{"action":"maybe"}"#),
        ];

        assert!(!is_allowed(&rules, &windows()));
    }

    #[test]
    fn rule_set_serializes_as_plain_array() {
        let rules = vec![parse_rule(r#"{"action":"allow"}"#)];
        let set = RuleSet::from(rules);

        let json = serde_json::to_string(&set).expect("规则集合应可序列化");
        assert_eq!(json, r#"[{"action":"allow"}]"#);

        let parsed: RuleSet = serde_json::from_str(&json).expect("规则集合应可反序列化");
        assert!(parsed.allows(&windows()));
    }

    #[test]
    fn current_environment_is_detected() {
        let environment = OsEnvironment::current();
        assert_ne!(environment.name, OsName::Unknown);
        assert_ne!(environment.arch, Arch::Unknown);
        assert_eq!(OsName::current(), environment.name);
    }
}
