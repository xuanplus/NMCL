//! 账号模型。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::{AuthError, Result};
use crate::uuid::offline_uuid;

/// 账号类型。Microsoft 目前只保留扩展位，不实现正版登录。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountKind {
    #[default]
    Offline,
    Microsoft,
}

impl AccountKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Offline => "离线账号",
            Self::Microsoft => "微软账号",
        }
    }
}

/// 一个本地账号。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    /// 账号 id：离线账号等于无连字符 UUID，改名后随之变化。
    pub id: String,
    pub username: String,
    pub kind: AccountKind,
    /// 带连字符的 UUID。
    pub uuid: String,
    /// 可选本地皮肤（PNG）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skin: Option<PathBuf>,
    /// 可选本地披风（PNG）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cape: Option<PathBuf>,
    /// 预留给 authlib-injector / CustomSkinLoader 等外置登录服务。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_login: Option<String>,
}

impl Account {
    /// 按用户名创建离线账号（不落盘）。
    pub fn offline(username: &str) -> Result<Self> {
        let username = validate_username(username)?;
        let uuid = offline_uuid(&username);
        let id = uuid.replace('-', "");
        Ok(Self {
            id,
            username,
            kind: AccountKind::Offline,
            uuid,
            skin: None,
            cape: None,
            external_login: None,
        })
    }

    /// 无连字符 UUID。
    pub fn uuid_simple(&self) -> String {
        self.uuid.replace('-', "")
    }

    pub fn is_offline(&self) -> bool {
        self.kind == AccountKind::Offline
    }

    pub fn with_skin(mut self, skin: Option<PathBuf>) -> Self {
        self.skin = skin;
        self
    }
}

/// 校验并规范化用户名。
///
/// 离线模式允许 Unicode 名称；这里只做必要约束，避免控制字符与超长名称。
pub fn validate_username(username: &str) -> Result<String> {
    let username = username.trim();
    if username.is_empty() {
        return Err(AuthError::InvalidUsername("名称不能为空".to_string()));
    }
    if username.chars().count() > 32 {
        return Err(AuthError::InvalidUsername(
            "名称不能超过 32 个字符".to_string(),
        ));
    }
    if username.chars().any(char::is_control) {
        return Err(AuthError::InvalidUsername(
            "名称不能包含控制字符".to_string(),
        ));
    }
    Ok(username.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_offline_account() {
        let account = Account::offline("  Steve  ").expect("应创建账号");
        assert_eq!(account.username, "Steve");
        assert_eq!(account.kind, AccountKind::Offline);
        assert!(account.is_offline());
        assert_eq!(account.uuid, "5627dd98-e6be-3c21-b8a8-e92344183641");
        assert_eq!(account.id, account.uuid.replace('-', ""));
        assert_eq!(account.uuid_simple(), account.id);
        assert!(account.skin.is_none());
        assert!(account.external_login.is_none());
    }

    #[test]
    fn rejects_invalid_usernames() {
        assert!(Account::offline("").is_err());
        assert!(Account::offline("   ").is_err());
        assert!(Account::offline(&"a".repeat(33)).is_err());
        assert!(Account::offline("bad\u{0007}name").is_err());
        assert!(validate_username("玩家一号").is_ok());
    }

    #[test]
    fn serializes_camel_case_and_skips_empty_optionals() {
        let account = Account::offline("Notch").expect("应创建账号");
        let value = serde_json::to_value(&account).expect("序列化");
        assert_eq!(value["kind"], "offline");
        assert_eq!(value["uuid"], "b50ad385-829d-3141-a216-7e7d7539ba7f");
        assert!(value.get("skin").is_none());
        assert!(value.get("externalLogin").is_none());
    }
}
