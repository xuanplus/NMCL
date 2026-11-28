//! HTTP 传输抽象与 reqwest 实现。

use std::future::Future;
use std::pin::Pin;

use bytes::Bytes;
use futures::{Stream, StreamExt};
use reqwest::header::RANGE;

use crate::error::{NetError, Result};

/// 便于返回借用期 future 的类型别名。
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 响应体字节流。
pub type ByteStream = Pin<Box<dyn Stream<Item = Result<Bytes>> + Send>>;

/// 一次 HTTP 响应（状态码、长度提示与流式主体）。
pub struct HttpResponse {
    pub status: u16,
    pub content_length: Option<u64>,
    pub body: ByteStream,
}

/// 可替换的 HTTP 传输层，便于单测注入 mock。
pub trait HttpTransport: Send + Sync {
    fn fetch<'a>(
        &'a self,
        url: &'a str,
        range_start: Option<u64>,
    ) -> BoxFuture<'a, Result<HttpResponse>>;

    /// 发送 JSON POST 并读入完整响应（Modrinth 批量更新接口需要）。
    fn post_json<'a>(&'a self, url: &'a str, body: &'a [u8]) -> BoxFuture<'a, Result<Vec<u8>>>;
}

/// 基于 reqwest 的真实实现。
#[derive(Debug, Clone, Default)]
pub struct ReqwestTransport {
    client: reqwest::Client,
}

impl ReqwestTransport {
    /// 使用带超时的默认配置创建。
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .user_agent(concat!("nmcl/", env!("CARGO_PKG_VERSION")))
            // 部分代理/DNS 网关对 HTTP/2 多路复用处理不完整，下载统一走 HTTP/1.1。
            .http1_only()
            .connect_timeout(std::time::Duration::from_secs(15))
            .read_timeout(std::time::Duration::from_secs(60))
            .timeout(std::time::Duration::from_secs(300))
            .build();
        match client {
            Ok(client) => Self { client },
            Err(_) => Self::default(),
        }
    }

    /// 使用自定义的 reqwest 客户端创建（例如带代理或超时）。
    pub fn with_client(client: reqwest::Client) -> Self {
        Self { client }
    }
}

impl HttpTransport for ReqwestTransport {
    fn fetch<'a>(
        &'a self,
        url: &'a str,
        range_start: Option<u64>,
    ) -> BoxFuture<'a, Result<HttpResponse>> {
        Box::pin(async move {
            let url_text = url.to_string();
            let mut request = self.client.get(url);
            if let Some(start) = range_start {
                request = request.header(RANGE, format!("bytes={start}-"));
            }

            let response = request
                .send()
                .await
                .map_err(|error| NetError::request(url_text.clone(), error))?;
            let status = response.status().as_u16();
            let content_length = response.content_length();
            let body = response
                .bytes_stream()
                .map(move |item| item.map_err(|error| NetError::request(url_text.clone(), error)));

            Ok(HttpResponse {
                status,
                content_length,
                body: Box::pin(body),
            })
        })
    }

    fn post_json<'a>(&'a self, url: &'a str, body: &'a [u8]) -> BoxFuture<'a, Result<Vec<u8>>> {
        Box::pin(async move {
            let url_text = url.to_string();
            let response = self
                .client
                .post(url)
                .header("content-type", "application/json")
                .body(body.to_vec())
                .send()
                .await
                .map_err(|error| NetError::request(url_text.clone(), error))?;
            let status = response.status().as_u16();
            if !(200..300).contains(&status) {
                return Err(NetError::status(url, status));
            }
            response
                .bytes()
                .await
                .map(|bytes| bytes.to_vec())
                .map_err(|error| NetError::request(url_text, error))
        })
    }
}

/// 把整个响应体读入内存。
pub async fn collect_bytes(transport: &dyn HttpTransport, url: &str) -> Result<Vec<u8>> {
    let response = transport.fetch(url, None).await?;
    if !(200..300).contains(&response.status) {
        return Err(NetError::status(url, response.status));
    }

    let mut body = response.body;
    let mut data = Vec::new();
    while let Some(chunk) = body.next().await {
        data.extend_from_slice(&chunk?);
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{MockResponse, MockTransport};

    #[tokio::test]
    async fn collect_bytes_reads_stream() {
        let transport = MockTransport::new();
        transport.push(MockResponse {
            status: 200,
            content_length: Some(11),
            chunks: vec![
                Ok(Bytes::from_static(b"hello ")),
                Ok(Bytes::from_static(b"world")),
            ],
        });

        let bytes = collect_bytes(&transport, "https://example.invalid/a")
            .await
            .expect("应读取成功");
        assert_eq!(bytes, b"hello world");
    }

    #[tokio::test]
    async fn collect_bytes_rejects_error_status() {
        let transport = MockTransport::new();
        transport.push(MockResponse {
            status: 500,
            content_length: Some(0),
            chunks: Vec::new(),
        });

        let error = collect_bytes(&transport, "https://example.invalid/a")
            .await
            .expect_err("500 应失败");
        assert!(matches!(error, NetError::Status { status: 500, .. }));
    }
}
