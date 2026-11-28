//! 离线 UUID 生成。
//!
//! Minecraft 官方离线模式算法：
//! 1. 对 UTF-8 字节串 "OfflinePlayer:<username>" 计算 MD5（16 字节）；
//! 2. 按 RFC 4122 Version 3 设置版本位（byte6 高四位 = 0011）；
//! 3. 设置变体位（byte8 高两位 = 10）；
//! 4. 以 8-4-4-4-12 的带连字符形式输出。
//!
//! 该 UUID 与局域网联机、白名单服务器使用的离线身份保持一致。

use md5::{Digest, Md5};

/// 计算离线 UUID 的 16 字节结果（已设置版本位与变体位）。
pub fn offline_uuid_bytes(username: &str) -> [u8; 16] {
    let mut hasher = Md5::new();
    hasher.update(b"OfflinePlayer:");
    hasher.update(username.as_bytes());
    let digest = hasher.finalize();

    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest);
    bytes[6] = (bytes[6] & 0x0f) | 0x30;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    bytes
}

/// 带连字符的离线 UUID（8-4-4-4-12）。
pub fn offline_uuid(username: &str) -> String {
    let bytes = offline_uuid_bytes(username);
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

/// 无连字符的离线 UUID（启动参数与部分 API 使用）。
pub fn offline_uuid_simple(username: &str) -> String {
    offline_uuid(username).replace('-', "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_known_reference_vectors() {
        // 参考值由独立的 .NET MD5 实现计算，Notch 与社区已知离线 UUID 一致。
        assert_eq!(
            offline_uuid("Notch"),
            "b50ad385-829d-3141-a216-7e7d7539ba7f"
        );
        assert_eq!(
            offline_uuid("Player"),
            "a01e3843-e521-3998-958a-f459800e4d11"
        );
        assert_eq!(
            offline_uuid("Steve"),
            "5627dd98-e6be-3c21-b8a8-e92344183641"
        );
    }

    #[test]
    fn sets_rfc4122_version_three_and_variant_bits() {
        let uuid = offline_uuid("Player");
        let chars: Vec<char> = uuid.chars().collect();
        assert_eq!(chars.len(), 36);
        assert_eq!(chars[8], '-');
        assert_eq!(chars[13], '-');
        assert_eq!(chars[18], '-');
        assert_eq!(chars[23], '-');
        assert_eq!(chars[14], '3', "版本位必须为 3");
        assert!(
            matches!(chars[19], '8' | '9' | 'a' | 'b'),
            "变体位必须为 10xx，实际 {}",
            chars[19]
        );
    }

    #[test]
    fn is_deterministic_and_case_sensitive() {
        assert_eq!(offline_uuid("Steve"), offline_uuid("Steve"));
        assert_eq!(
            offline_uuid_simple("Steve"),
            "5627dd98e6be3c21b8a8e92344183641"
        );
        assert_ne!(offline_uuid("Steve"), offline_uuid("steve"));
        assert_ne!(offline_uuid("Steve"), offline_uuid("Steve "));
    }

    #[test]
    fn supports_unicode_names() {
        let uuid = offline_uuid("玩家一号");
        let chars: Vec<char> = uuid.chars().collect();
        assert_eq!(chars.len(), 36);
        assert_eq!(chars[14], '3');
        assert_eq!(uuid, offline_uuid("玩家一号"));
    }

    #[test]
    fn simple_form_has_no_hyphens() {
        let simple = offline_uuid_simple("Player");
        assert_eq!(simple.len(), 32);
        assert!(!simple.contains('-'));
        assert_eq!(simple, offline_uuid("Player").replace('-', ""));
    }
}
