//! nmcl 账号层。
//!
//! 当前阶段只实现离线账号（Offline Account）：
//! - 按 Minecraft 官方离线算法生成确定性 UUID（MD5 + RFC 4122 Version 3）；
//! - 支持多账号增删改、默认激活账号与 accounts.json 持久化；
//! - 可选本地皮肤/披风路径，并预留 authlib-injector / CustomSkinLoader 外置登录字段。
//!
//! 微软正版登录（AccountKind::Microsoft）只保留枚举与结构扩展位，
//! 本 crate 不包含任何微软网络请求或设备码轮询代码。

pub mod account;
pub mod error;
pub mod store;
pub mod uuid;

pub use account::{validate_username, Account, AccountKind};
pub use error::{AuthError, Result};
pub use store::AccountStore;
pub use uuid::{offline_uuid, offline_uuid_bytes, offline_uuid_simple};
