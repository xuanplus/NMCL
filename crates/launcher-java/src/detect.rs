//! Java 安装探测：环境变量、PATH、注册表、标准目录与本地 JRE。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::error::{JavaError, Result};
use crate::version::{parse_version_output, JavaVersion};

/// Java 来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JavaSource {
    JavaHome,
    Path,
    Registry,
    SystemDirectory,
    MacOsJvm,
    LinuxJvm,
    LocalRuntime,
    Explicit,
}

impl JavaSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::JavaHome => "JAVA_HOME",
            Self::Path => "PATH",
            Self::Registry => "注册表",
            Self::SystemDirectory => "系统安装目录",
            Self::MacOsJvm => "/Library/Java",
            Self::LinuxJvm => "/usr/lib/jvm",
            Self::LocalRuntime => "本地运行时",
            Self::Explicit => "手动指定",
        }
    }
}

/// 一个可用的 Java 运行时。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaInstallation {
    /// Java Home（bin 的上一级）。
    pub home: PathBuf,
    /// 探测使用的 java 可执行文件。
    pub executable: PathBuf,
    /// 主版本号。
    pub major: u32,
    /// 完整版本字符串。
    pub version: String,
    pub vendor: Option<String>,
    pub source: JavaSource,
}

impl JavaInstallation {
    /// 实际启动游戏使用的可执行文件；Windows 上优先 javaw.exe 以避免控制台窗口。
    pub fn launch_executable(&self) -> PathBuf {
        #[cfg(windows)]
        {
            let javaw = self.executable.with_file_name("javaw.exe");
            if javaw.is_file() {
                return javaw;
            }
        }
        self.executable.clone()
    }
}

/// Java Home 下的 java 可执行文件位置。
pub fn java_executable_for_home(home: &Path) -> PathBuf {
    let binary = if cfg!(windows) { "java.exe" } else { "java" };
    home.join("bin").join(binary)
}

/// 目录是否为 Java Home（存在 bin/java 可执行文件）。
pub fn is_java_home(home: &Path) -> bool {
    java_executable_for_home(home).is_file()
}

/// 探测单个可执行文件，返回解析结果；source 由调用方覆盖。
pub fn probe(executable: &Path) -> Result<JavaInstallation> {
    let output = std::process::Command::new(executable)
        .arg("-version")
        .output()
        .map_err(|error| JavaError::io(executable, error))?;

    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&String::from_utf8_lossy(&output.stderr));

    let parsed: JavaVersion =
        parse_version_output(&text).ok_or_else(|| JavaError::UnrecognizedVersion {
            path: executable.to_path_buf(),
            output: text.clone(),
        })?;

    let home = executable
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_default();

    Ok(JavaInstallation {
        home,
        executable: executable.to_path_buf(),
        major: parsed.major,
        version: parsed.version,
        vendor: parsed.vendor,
        source: JavaSource::Explicit,
    })
}

/// 列出 root 下一层的 Java Home，兼容 macOS 的 Contents/Home 布局。
pub fn homes_under(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };

    let mut homes = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        if is_java_home(&path) {
            homes.push(path);
            continue;
        }
        let nested = path.join("Contents").join("Home");
        if is_java_home(&nested) {
            homes.push(nested);
        }
    }
    homes.sort();
    homes
}

/// 枚举所有候选 Java Home（尚未执行 java -version）。
pub fn candidate_homes() -> Vec<(PathBuf, JavaSource)> {
    let mut candidates: Vec<(PathBuf, JavaSource)> = Vec::new();

    if let Some(home) = std::env::var_os("JAVA_HOME") {
        let home = PathBuf::from(home);
        if is_java_home(&home) {
            candidates.push((home, JavaSource::JavaHome));
        }
    }

    if let Some(path_value) = std::env::var_os("PATH") {
        for entry in std::env::split_paths(&path_value) {
            if !entry.join(java_binary_name()).is_file() {
                continue;
            }
            if let Some(home) = entry.parent() {
                if is_java_home(home) {
                    candidates.push((home.to_path_buf(), JavaSource::Path));
                }
            }
        }
    }

    #[cfg(windows)]
    {
        for home in registry_homes() {
            candidates.push((home, JavaSource::Registry));
        }
        for root in windows_roots() {
            for home in homes_under(&root) {
                candidates.push((home, JavaSource::SystemDirectory));
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        for home in homes_under(Path::new("/Library/Java/JavaVirtualMachines")) {
            candidates.push((home, JavaSource::MacOsJvm));
        }
        for home in homes_under(Path::new("/System/Library/Java/JavaVirtualMachines")) {
            candidates.push((home, JavaSource::MacOsJvm));
        }
    }

    #[cfg(target_os = "linux")]
    {
        for root in [
            Path::new("/usr/lib/jvm"),
            Path::new("/usr/java"),
            Path::new("/opt/java"),
        ] {
            for home in homes_under(root) {
                candidates.push((home, JavaSource::LinuxJvm));
            }
        }
    }

    let mut seen = HashSet::new();
    candidates.retain(|(home, _)| seen.insert(normalize(home)));
    candidates
}

fn java_binary_name() -> &'static str {
    if cfg!(windows) {
        "java.exe"
    } else {
        "java"
    }
}

fn normalize(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// PATH 中所有可直接执行的 java（包括 javapath 这类转发器）。
pub fn path_java_executables() -> Vec<PathBuf> {
    let mut executables = Vec::new();
    if let Some(path_value) = std::env::var_os("PATH") {
        for entry in std::env::split_paths(&path_value) {
            let executable = entry.join(java_binary_name());
            if executable.is_file() {
                executables.push(executable);
            }
        }
    }
    executables
}

fn try_home(home: &Path, source: JavaSource) -> Option<JavaInstallation> {
    let executable = java_executable_for_home(home);
    if !executable.is_file() {
        return None;
    }

    match probe(&executable) {
        Ok(mut installation) => {
            installation.home = home.to_path_buf();
            installation.source = source;
            Some(installation)
        }
        Err(error) => {
            tracing::debug!(path = %executable.display(), %error, "探测 Java 失败，已跳过");
            None
        }
    }
}

/// 探测全部 Java；extra_roots 用于本地隔离 JRE（例如 data/java/21）。
pub fn detect(extra_roots: &[PathBuf]) -> Vec<JavaInstallation> {
    let mut installations = Vec::new();
    let mut seen = HashSet::new();

    for (home, source) in candidate_homes() {
        if let Some(installation) = try_home(&home, source) {
            if seen.insert(normalize(&installation.executable)) {
                installations.push(installation);
            }
        }
    }

    // PATH 里的转发器（例如 Oracle javapath）不是 Java Home，但可执行文件有效。
    for executable in path_java_executables() {
        if !seen.insert(normalize(&executable)) {
            continue;
        }
        match probe(&executable) {
            Ok(mut installation) => {
                installation.source = JavaSource::Path;
                installations.push(installation);
            }
            Err(error) => {
                tracing::debug!(path = %executable.display(), %error, "探测 PATH 中的 Java 失败");
            }
        }
    }

    for root in extra_roots {
        for home in homes_under(root) {
            if let Some(installation) = try_home(&home, JavaSource::LocalRuntime) {
                if seen.insert(normalize(&installation.executable)) {
                    installations.push(installation);
                }
            }
        }
    }

    installations.sort_by(|left, right| {
        right
            .major
            .cmp(&left.major)
            .then_with(|| left.executable.cmp(&right.executable))
    });
    installations
}

/// 探测全部 Java（不含额外目录）。
pub fn detect_all() -> Vec<JavaInstallation> {
    detect(&[])
}

/// 选择满足要求的运行时：优先精确主版本，其次最小的高版本。
pub fn select_for(installations: &[JavaInstallation], required: u32) -> Option<&JavaInstallation> {
    if let Some(exact) = installations
        .iter()
        .find(|installation| installation.major == required)
    {
        return Some(exact);
    }

    installations
        .iter()
        .filter(|installation| installation.major > required)
        .min_by_key(|installation| installation.major)
}

/// 探测并选择满足要求的运行时。
pub fn find_for(required: u32) -> Result<JavaInstallation> {
    let installations = detect_all();
    select_for(&installations, required)
        .cloned()
        .ok_or(JavaError::NoCompatibleRuntime { required })
}

/// 解析 reg query 输出的 JavaHome 值。
pub fn parse_registry_output(text: &str) -> Vec<PathBuf> {
    let mut homes = Vec::new();

    for line in text.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("JavaHome") else {
            continue;
        };
        let rest = rest.trim_start();
        let value = if let Some(value) = rest.strip_prefix("REG_SZ") {
            value
        } else if let Some(value) = rest.strip_prefix("REG_EXPAND_SZ") {
            value
        } else {
            continue;
        };
        let value = value.trim();
        if !value.is_empty() {
            homes.push(PathBuf::from(value));
        }
    }

    homes
}

/// Windows 常见 JDK 安装根目录（独立安装版通常不写注册表）。
#[cfg(windows)]
fn windows_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();

    for key in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(base) = std::env::var_os(key) {
            let base = PathBuf::from(base);
            for vendor in [
                "Java",
                "Eclipse Adoptium",
                "Microsoft",
                "Zulu",
                "BellSoft",
                "Amazon Corretto",
                "Semeru",
                "RedHat",
            ] {
                roots.push(base.join(vendor));
            }
        }
    }

    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let local = PathBuf::from(local).join("Programs");
        roots.push(local.join("Eclipse Adoptium"));
        roots.push(local.join("Java"));
    }

    if let Some(profile) = std::env::var_os("USERPROFILE") {
        roots.push(PathBuf::from(profile).join(".jdks"));
    }

    roots
}

#[cfg(windows)]
fn registry_homes() -> Vec<PathBuf> {
    const KEYS: [&str; 6] = [
        r"HKLM\SOFTWARE\JavaSoft\Java Development Kit",
        r"HKLM\SOFTWARE\JavaSoft\Java Runtime Environment",
        r"HKLM\SOFTWARE\WOW6432Node\JavaSoft\Java Development Kit",
        r"HKLM\SOFTWARE\WOW6432Node\JavaSoft\Java Runtime Environment",
        r"HKCU\SOFTWARE\JavaSoft\Java Development Kit",
        r"HKCU\SOFTWARE\JavaSoft\Java Runtime Environment",
    ];

    let mut homes = Vec::new();
    for key in KEYS {
        let output = std::process::Command::new("reg")
            .args(["query", key, "/s", "/v", "JavaHome"])
            .output();

        if let Ok(output) = output {
            if output.status.success() {
                homes.extend(parse_registry_output(&String::from_utf8_lossy(
                    &output.stdout,
                )));
            }
        }
    }
    homes
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn make_home(root: &Path, relative: &str) -> PathBuf {
        let home = root.join(relative);
        let executable = java_executable_for_home(&home);
        if let Some(parent) = executable.parent() {
            std::fs::create_dir_all(parent).expect("创建 bin");
        }
        std::fs::write(&executable, b"").expect("写入 java 占位");
        home
    }

    fn fake(major: u32) -> JavaInstallation {
        JavaInstallation {
            home: PathBuf::from(format!("C:/Java/{major}")),
            executable: PathBuf::from(format!("C:/Java/{major}/bin/java.exe")),
            major,
            version: format!("{major}.0.0"),
            vendor: Some("test".to_string()),
            source: JavaSource::Explicit,
        }
    }

    #[test]
    fn selects_exact_then_nearest_higher() {
        let installations = vec![fake(8), fake(17), fake(21)];

        assert_eq!(
            select_for(&installations, 17).map(|java| java.major),
            Some(17)
        );
        assert_eq!(
            select_for(&installations, 11).map(|java| java.major),
            Some(17)
        );
        assert_eq!(
            select_for(&installations, 21).map(|java| java.major),
            Some(21)
        );
        assert!(select_for(&installations, 25).is_none());
        assert_eq!(select_for(&[fake(8)], 8).map(|java| java.major), Some(8));
    }

    #[test]
    fn finds_homes_in_flat_and_macos_layouts() {
        let temp = tempdir().expect("临时目录");
        let root = temp.path();

        let flat = make_home(root, "jdk-17");
        let mac = make_home(root, "zulu-21");
        let mac_home = mac.join("Contents").join("Home");
        let mac_executable = java_executable_for_home(&mac_home);
        std::fs::create_dir_all(mac_executable.parent().expect("bin")).expect("创建 macOS 布局");
        std::fs::write(&mac_executable, b"").expect("写入 java");
        std::fs::remove_file(java_executable_for_home(&mac)).expect("移除扁平布局");

        let homes = homes_under(root);
        assert!(homes.contains(&flat), "应发现扁平布局");
        assert!(homes.contains(&mac_home), "应发现 macOS 布局");
    }

    #[test]
    fn parses_registry_output() {
        let text = "\r\nHKEY_LOCAL_MACHINE\\SOFTWARE\\JavaSoft\\Java Development Kit\\21\r\n    JavaHome    REG_SZ    C:\\Program Files\\Java\\jdk-21\r\n\r\nHKEY_LOCAL_MACHINE\\SOFTWARE\\JavaSoft\\Java Runtime Environment\\1.8\r\n    JavaHome    REG_EXPAND_SZ    C:\\Program Files\\Java\\jre1.8\r\n";
        let homes = parse_registry_output(text);

        assert_eq!(homes.len(), 2);
        assert_eq!(homes[0], Path::new(r"C:\Program Files\Java\jdk-21"));
        assert_eq!(homes[1], Path::new(r"C:\Program Files\Java\jre1.8"));
    }

    #[test]
    fn missing_executable_is_rejected() {
        let temp = tempdir().expect("临时目录");
        assert!(!is_java_home(temp.path()));
        assert!(probe(&temp.path().join("nope")).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn prefers_javaw_for_launch() {
        let temp = tempdir().expect("临时目录");
        let home = make_home(temp.path(), "jdk");
        let javaw = home.join("bin").join("javaw.exe");
        std::fs::write(&javaw, b"").expect("写入 javaw");

        let installation = JavaInstallation {
            home: home.clone(),
            executable: home.join("bin").join("java.exe"),
            major: 21,
            version: "21.0.1".to_string(),
            vendor: None,
            source: JavaSource::Explicit,
        };

        assert_eq!(installation.launch_executable(), javaw);
    }

    #[test]
    #[ignore = "需要本机已安装 Java"]
    fn detects_local_java() {
        let installations = detect_all();
        assert!(
            !installations.is_empty(),
            "当前机器未探测到 Java，但忽略了该断言"
        );
        assert!(installations.iter().any(|java| java.major >= 8));
    }
}
