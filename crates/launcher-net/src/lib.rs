//! nmcl 网络层：并发下载队列与 Mojang 元数据客户端。
//!
//! - HttpTransport 抽象出具体 HTTP 实现，真实实现基于 reqwest，测试用内存 mock；
//! - Downloader 用 Semaphore 控制并发，支持断点续传、失败重试、SHA1 校验与进度事件；
//! - MetadataClient 负责 version_manifest_v2.json 与版本 JSON 的拉取。

pub mod downloader;
pub mod error;
pub mod loader_meta;
pub mod metadata;
pub mod mirror;
pub mod modrinth;
pub mod transport;

#[cfg(test)]
pub(crate) mod test_support;

pub use downloader::{
    DownloadFailure, DownloadOptions, DownloadReport, DownloadTask, Downloader, ProgressEvent,
    ProgressState,
};
pub use error::{NetError, Result};
pub use loader_meta::{
    is_stable_version, LoaderFlavor, LoaderMetaClient, LoaderProfile, LoaderVersion,
};
pub use metadata::{MetadataClient, MOJANG_MANIFEST_URL};
pub use mirror::Mirror;
pub use modrinth::{
    should_replace, ModpackHit, ModrinthClient, ModrinthDependency, ModrinthFile,
    ModrinthSearchHit, ModrinthVersion, VersionPriority,
};
pub use transport::{collect_bytes, ByteStream, HttpResponse, HttpTransport, ReqwestTransport};
