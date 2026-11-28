//! java -version 输出解析。
//!
//! 兼容 Oracle / OpenJDK / Adoptium 等常见输出：
//! - openjdk version "21.0.1" 2023-10-17
//! - java version "1.8.0_392"
//! - openjdk version "17-ea" 2021-09-14

/// 解析出的 Java 版本信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaVersion {
    /// 主版本号：8 / 11 / 17 / 21。
    pub major: u32,
    /// 完整版本字符串。
    pub version: String,
    /// 发行商标识（openjdk、Adoptium 等）；无法识别时为 None。
    pub vendor: Option<String>,
}

/// 从 java -version 的 stdout/stderr 文本中提取版本。
pub fn parse_version_output(text: &str) -> Option<JavaVersion> {
    for line in text.lines() {
        let line = line.trim();
        let Some(index) = line.find("version \"") else {
            continue;
        };

        let start = index + "version \"".len();
        let rest = &line[start..];
        let end = rest.find('"')?;
        let version = rest[..end].to_string();
        let major = parse_major(&version)?;

        let vendor_part = line[..index].trim().trim_end_matches(" version").trim();
        let vendor = if vendor_part.is_empty() || vendor_part.eq_ignore_ascii_case("java") {
            None
        } else {
            Some(vendor_part.to_string())
        };

        return Some(JavaVersion {
            major,
            version,
            vendor,
        });
    }
    None
}

/// 从版本字符串解析主版本号，兼容 1.8.0_392 与 21.0.1 两种风格。
pub fn parse_major(version: &str) -> Option<u32> {
    let mut parts = version.split(|character: char| {
        character == '.' || character == '_' || character == '-' || character == '+'
    });

    let first = parts.next()?.trim();
    if first.is_empty() {
        return None;
    }
    let first: u32 = first.parse().ok()?;

    if first == 1 {
        parts.next()?.trim().parse().ok()
    } else {
        Some(first)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_openjdk_21() {
        let parsed = parse_version_output(
            "openjdk version \"21.0.1\" 2023-10-17\nOpenJDK Runtime Environment (build 21.0.1+12)",
        )
        .expect("应解析出 JDK 21");
        assert_eq!(parsed.major, 21);
        assert_eq!(parsed.version, "21.0.1");
        assert_eq!(parsed.vendor.as_deref(), Some("openjdk"));
    }

    #[test]
    fn parses_oracle_java_8() {
        let parsed = parse_version_output("java version \"1.8.0_392\"").expect("应解析出 JDK 8");
        assert_eq!(parsed.major, 8);
        assert_eq!(parsed.version, "1.8.0_392");
        assert_eq!(parsed.vendor, None);
    }

    #[test]
    fn parses_early_access_and_vendor() {
        let parsed = parse_version_output(
            "Adoptium Temurin version \"17-ea\" 2021-09-14\nOpenJDK Runtime Environment",
        )
        .expect("应解析出 JDK 17");
        assert_eq!(parsed.major, 17);
        assert_eq!(parsed.vendor.as_deref(), Some("Adoptium Temurin"));
    }

    #[test]
    fn rejects_unrelated_output() {
        assert!(parse_version_output("hello world").is_none());
        assert!(parse_version_output("version \"abc\"").is_none());
        assert!(parse_version_output("").is_none());
    }

    #[test]
    fn major_version_table() {
        assert_eq!(parse_major("1.8.0_392"), Some(8));
        assert_eq!(parse_major("1.7.0_80"), Some(7));
        assert_eq!(parse_major("9-ea"), Some(9));
        assert_eq!(parse_major("17.0.9"), Some(17));
        assert_eq!(parse_major("21"), Some(21));
        assert_eq!(parse_major(""), None);
        assert_eq!(parse_major("abc"), None);
    }
}
