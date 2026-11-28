//! 多账号存储：accounts.json 的加载、修改与原子保存。

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::account::{validate_username, Account};
use crate::error::{AuthError, Result};
use crate::uuid::offline_uuid;

/// 当前 accounts.json 结构版本。
pub const ACCOUNTS_FILE_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountsFile {
    #[serde(default = "default_version")]
    version: u32,
    #[serde(default)]
    active: Option<String>,
    #[serde(default)]
    accounts: Vec<Account>,
}

fn default_version() -> u32 {
    ACCOUNTS_FILE_VERSION
}

impl Default for AccountsFile {
    fn default() -> Self {
        Self {
            version: ACCOUNTS_FILE_VERSION,
            active: None,
            accounts: Vec::new(),
        }
    }
}

/// 账号仓库。
#[derive(Debug, Clone)]
pub struct AccountStore {
    path: PathBuf,
    file: AccountsFile,
}

impl AccountStore {
    /// 从指定 accounts.json 加载；文件不存在时返回空仓库。
    pub fn load(path: impl Into<PathBuf>) -> Result<Self> {
        let path = path.into();
        let mut store = Self {
            path,
            file: AccountsFile::default(),
        };

        if store.path.is_file() {
            let text = fs::read_to_string(&store.path)
                .map_err(|error| AuthError::io(&store.path, error))?;
            store.file =
                serde_json::from_str(&text).map_err(|error| AuthError::json(&store.path, error))?;
        }

        store.normalize();
        Ok(store)
    }

    /// 在数据根目录下打开 accounts.json。
    pub fn open_at(root: impl AsRef<Path>) -> Result<Self> {
        Self::load(root.as_ref().join("accounts.json"))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn accounts(&self) -> &[Account] {
        &self.file.accounts
    }

    pub fn active_id(&self) -> Option<&str> {
        self.file.active.as_deref()
    }

    pub fn active(&self) -> Option<&Account> {
        let id = self.file.active.as_deref()?;
        self.find(id)
    }

    pub fn find(&self, id: &str) -> Option<&Account> {
        self.file.accounts.iter().find(|account| account.id == id)
    }

    /// 新建离线账号并立即持久化；首个账号自动设为默认。
    pub fn create_offline(&mut self, username: &str) -> Result<Account> {
        let account = Account::offline(username)?;
        if self
            .file
            .accounts
            .iter()
            .any(|existing| existing.username.eq_ignore_ascii_case(&account.username))
        {
            return Err(AuthError::DuplicateAccount(account.username));
        }

        self.file.accounts.push(account.clone());
        if self.file.active.is_none() {
            self.file.active = Some(account.id.clone());
        }
        self.save()?;
        Ok(account)
    }

    /// 改名并重算 UUID；若该账号是默认账号，默认 id 同步更新。
    pub fn rename(&mut self, id: &str, username: &str) -> Result<Account> {
        let index = self.index_of(id)?;
        let username = validate_username(username)?;

        if self
            .file
            .accounts
            .iter()
            .enumerate()
            .any(|(other, account)| {
                other != index && account.username.eq_ignore_ascii_case(&username)
            })
        {
            return Err(AuthError::DuplicateAccount(username));
        }

        let uuid = offline_uuid(&username);
        let new_id = uuid.replace('-', "");
        let old_id = self.file.accounts[index].id.clone();
        {
            let account = &mut self.file.accounts[index];
            account.username = username;
            account.uuid = uuid;
            account.id = new_id.clone();
        }
        if self.file.active.as_deref() == Some(old_id.as_str()) {
            self.file.active = Some(new_id);
        }
        self.save()?;
        Ok(self.file.accounts[index].clone())
    }

    /// 删除账号；删除默认账号时自动回退到剩余第一个。
    pub fn remove(&mut self, id: &str) -> Result<bool> {
        let index = self.index_of(id)?;
        let was_active = self.file.active.as_deref() == Some(id);
        self.file.accounts.remove(index);
        if was_active {
            self.file.active = self.file.accounts.first().map(|account| account.id.clone());
        }
        self.save()?;
        Ok(true)
    }

    /// 切换默认账号。
    pub fn set_active(&mut self, id: &str) -> Result<()> {
        self.index_of(id)?;
        self.file.active = Some(id.to_string());
        self.save()
    }

    /// 设置本地皮肤（PNG）；传 None 表示清除。
    pub fn set_skin(&mut self, id: &str, skin: Option<PathBuf>) -> Result<()> {
        if let Some(path) = &skin {
            validate_png("皮肤", path)?;
        }
        let index = self.index_of(id)?;
        self.file.accounts[index].skin = skin;
        self.save()
    }

    /// 设置本地披风（PNG）；传 None 表示清除。
    pub fn set_cape(&mut self, id: &str, cape: Option<PathBuf>) -> Result<()> {
        if let Some(path) = &cape {
            validate_png("披风", path)?;
        }
        let index = self.index_of(id)?;
        self.file.accounts[index].cape = cape;
        self.save()
    }

    /// 预留：authlib-injector 等外置登录服务地址。
    pub fn set_external_login(&mut self, id: &str, endpoint: Option<String>) -> Result<()> {
        let index = self.index_of(id)?;
        self.file.accounts[index].external_login = endpoint;
        self.save()
    }

    /// 原子保存（临时文件 + rename）。
    pub fn save(&self) -> Result<()> {
        let text = serde_json::to_string_pretty(&self.file)
            .map_err(|error| AuthError::json(&self.path, error))?;
        write_atomic(&self.path, &(text + "\n"))
    }

    fn index_of(&self, id: &str) -> Result<usize> {
        self.file
            .accounts
            .iter()
            .position(|account| account.id == id)
            .ok_or_else(|| AuthError::AccountNotFound(id.to_string()))
    }

    fn normalize(&mut self) {
        let active_exists = self
            .file
            .active
            .as_deref()
            .map(|id| self.find(id).is_some())
            .unwrap_or(false);
        if !active_exists {
            self.file.active = self.file.accounts.first().map(|account| account.id.clone());
        }
    }
}

fn validate_png(label: &'static str, path: &Path) -> Result<()> {
    if !path.is_file() {
        return Err(AuthError::invalid_image(label, path, "文件不存在"));
    }
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if extension != "png" {
        return Err(AuthError::invalid_image(label, path, "仅支持 PNG 文件"));
    }
    Ok(())
}

fn write_atomic(path: &Path, contents: &str) -> Result<()> {
    let parent = path.parent().ok_or_else(|| {
        AuthError::io(
            path,
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "路径缺少父目录"),
        )
    })?;
    fs::create_dir_all(parent).map_err(|error| AuthError::io(parent, error))?;

    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| {
            AuthError::io(
                path,
                std::io::Error::new(std::io::ErrorKind::InvalidInput, "文件名不是有效 UTF-8"),
            )
        })?;
    let temporary = parent.join(format!(".{file_name}.tmp"));

    {
        let mut file =
            fs::File::create(&temporary).map_err(|error| AuthError::io(&temporary, error))?;
        file.write_all(contents.as_bytes())
            .map_err(|error| AuthError::io(&temporary, error))?;
        file.sync_all()
            .map_err(|error| AuthError::io(&temporary, error))?;
    }

    fs::rename(&temporary, path).map_err(|error| AuthError::io(path, error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn store(temp: &tempfile::TempDir) -> AccountStore {
        AccountStore::load(temp.path().join("accounts.json")).expect("加载账号仓库")
    }

    #[test]
    fn first_account_becomes_active_and_persists() {
        let temp = tempdir().expect("临时目录");
        let mut store = store(&temp);

        let steve = store.create_offline("Steve").expect("创建 Steve");
        assert_eq!(
            store.active().map(|account| account.username.as_str()),
            Some("Steve")
        );
        assert_eq!(store.active_id(), Some(steve.id.as_str()));

        let alex = store.create_offline("Alex").expect("创建 Alex");
        assert_eq!(store.accounts().len(), 2);
        assert_eq!(
            store.active().map(|account| account.username.as_str()),
            Some("Steve")
        );

        store.set_active(&alex.id).expect("切换默认");
        drop(store);

        let reopened = AccountStore::load(temp.path().join("accounts.json")).expect("重新加载");
        assert_eq!(reopened.accounts().len(), 2);
        assert_eq!(
            reopened.active().map(|account| account.username.as_str()),
            Some("Alex")
        );
    }

    #[test]
    fn rejects_duplicate_usernames_case_insensitively() {
        let temp = tempdir().expect("临时目录");
        let mut store = store(&temp);
        store.create_offline("Steve").expect("创建");

        let error = store.create_offline("steve").expect_err("重名应失败");
        assert!(matches!(error, AuthError::DuplicateAccount(_)));
        assert_eq!(store.accounts().len(), 1);
    }

    #[test]
    fn rename_recomputes_uuid_and_updates_active_id() {
        let temp = tempdir().expect("临时目录");
        let mut store = store(&temp);
        let account = store.create_offline("Steve").expect("创建");

        let renamed = store.rename(&account.id, "Notch").expect("改名");
        assert_eq!(renamed.username, "Notch");
        assert_eq!(renamed.uuid, "b50ad385-829d-3141-a216-7e7d7539ba7f");
        assert_eq!(renamed.id, renamed.uuid.replace('-', ""));
        assert_eq!(store.active_id(), Some(renamed.id.as_str()));

        let reopened = AccountStore::load(temp.path().join("accounts.json")).expect("重新加载");
        assert_eq!(reopened.accounts()[0].username, "Notch");
        assert_eq!(reopened.active_id(), Some(renamed.id.as_str()));
    }

    #[test]
    fn rename_rejects_duplicate_and_unknown() {
        let temp = tempdir().expect("临时目录");
        let mut store = store(&temp);
        store.create_offline("Steve").expect("创建");
        let alex = store.create_offline("Alex").expect("创建");

        assert!(matches!(
            store.rename(&alex.id, "STEVE").expect_err("重名应失败"),
            AuthError::DuplicateAccount(_)
        ));
        assert!(matches!(
            store
                .rename("missing", "Herobrine")
                .expect_err("不存在应失败"),
            AuthError::AccountNotFound(_)
        ));
    }

    #[test]
    fn remove_active_falls_back_to_first_remaining() {
        let temp = tempdir().expect("临时目录");
        let mut store = store(&temp);
        let steve = store.create_offline("Steve").expect("创建");
        let alex = store.create_offline("Alex").expect("创建");

        assert!(store.remove(&steve.id).expect("删除"));
        assert_eq!(store.accounts().len(), 1);
        assert_eq!(store.active_id(), Some(alex.id.as_str()));

        assert!(store.remove(&alex.id).expect("删除"));
        assert!(store.active().is_none());
        assert!(store.active_id().is_none());

        let reopened = AccountStore::load(temp.path().join("accounts.json")).expect("重新加载");
        assert!(reopened.accounts().is_empty());
        assert!(reopened.active().is_none());
    }

    #[test]
    fn skin_and_cape_only_accept_existing_png() {
        let temp = tempdir().expect("临时目录");
        let mut store = store(&temp);
        let account = store.create_offline("Steve").expect("创建");

        let png = temp.path().join("skin.png");
        fs::write(&png, b"\x89PNG\r\n\x1a\n").expect("写入 PNG");
        store
            .set_skin(&account.id, Some(png.clone()))
            .expect("设置皮肤");

        let text = temp.path().join("skin.txt");
        fs::write(&text, b"not png").expect("写入文本");
        assert!(matches!(
            store
                .set_skin(&account.id, Some(text))
                .expect_err("非 PNG 应失败"),
            AuthError::InvalidImage { .. }
        ));
        assert!(matches!(
            store
                .set_skin(&account.id, Some(temp.path().join("missing.png")))
                .expect_err("不存在应失败"),
            AuthError::InvalidImage { .. }
        ));

        store.set_skin(&account.id, None).expect("清除皮肤");
        assert!(store.find(&account.id).expect("账号存在").skin.is_none());
        assert!(store.set_cape(&account.id, Some(png)).is_ok());
    }

    #[test]
    fn external_login_is_persisted_as_reserved_field() {
        let temp = tempdir().expect("临时目录");
        let mut store = store(&temp);
        let account = store.create_offline("Steve").expect("创建");
        store
            .set_external_login(
                &account.id,
                Some("https://example.invalid/authlib".to_string()),
            )
            .expect("设置外置登录");

        let reopened = AccountStore::load(temp.path().join("accounts.json")).expect("重新加载");
        assert_eq!(
            reopened.accounts()[0].external_login.as_deref(),
            Some("https://example.invalid/authlib")
        );
    }

    #[test]
    fn rejects_corrupt_json() {
        let temp = tempdir().expect("临时目录");
        let path = temp.path().join("accounts.json");
        fs::write(&path, b"{ not valid json").expect("写入损坏文件");

        let error = AccountStore::load(&path).expect_err("损坏文件应失败");
        assert!(matches!(error, AuthError::Json { .. }));
    }

    #[test]
    fn missing_file_starts_empty() {
        let temp = tempdir().expect("临时目录");
        let store = AccountStore::load(temp.path().join("accounts.json")).expect("加载");
        assert!(store.accounts().is_empty());
        assert!(store.active().is_none());
    }
}
