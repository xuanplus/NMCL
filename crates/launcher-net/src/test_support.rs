//! 测试用内存 HTTP 传输。

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use futures::stream;

use crate::error::{NetError, Result};
use crate::transport::{BoxFuture, HttpResponse, HttpTransport};

/// 预置响应。
#[derive(Debug)]
pub struct MockResponse {
    pub status: u16,
    pub content_length: Option<u64>,
    pub chunks: Vec<Result<Bytes>>,
}

/// 记录请求并回放预置响应的传输层。
type PostLog = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

#[derive(Clone, Default)]
pub struct MockTransport {
    responses: Arc<Mutex<VecDeque<MockResponse>>>,
    ranges: Arc<Mutex<Vec<Option<u64>>>>,
    urls: Arc<Mutex<Vec<String>>>,
    posts: PostLog,
    active: Arc<AtomicUsize>,
    peak: Arc<AtomicUsize>,
    pub delay: Duration,
}

impl MockTransport {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_delay(delay: Duration) -> Self {
        Self {
            delay,
            ..Self::default()
        }
    }

    pub fn push(&self, response: MockResponse) {
        self.responses
            .lock()
            .expect("responses 锁")
            .push_back(response);
    }

    pub fn push_bytes(&self, status: u16, bytes: &[u8]) {
        self.push(MockResponse {
            status,
            content_length: Some(bytes.len() as u64),
            chunks: vec![Ok(Bytes::copy_from_slice(bytes))],
        });
    }

    pub fn push_json(&self, value: &serde_json::Value) {
        let bytes = serde_json::to_vec(value).expect("序列化测试 JSON");
        self.push_bytes(200, &bytes);
    }

    pub fn ranges(&self) -> Vec<Option<u64>> {
        self.ranges.lock().expect("ranges 锁").clone()
    }

    pub fn urls(&self) -> Vec<String> {
        self.urls.lock().expect("urls 锁").clone()
    }

    pub fn posts(&self) -> Vec<(String, Vec<u8>)> {
        self.posts.lock().expect("posts 锁").clone()
    }

    pub fn peak(&self) -> usize {
        self.peak.load(Ordering::SeqCst)
    }
}

impl HttpTransport for MockTransport {
    fn fetch<'a>(
        &'a self,
        _url: &'a str,
        range_start: Option<u64>,
    ) -> BoxFuture<'a, Result<HttpResponse>> {
        let responses = self.responses.clone();
        let ranges = self.ranges.clone();
        let urls = self.urls.clone();
        let active = self.active.clone();
        let peak = self.peak.clone();
        let delay = self.delay;

        Box::pin(async move {
            urls.lock().expect("urls 锁").push(_url.to_string());
            ranges.lock().expect("ranges 锁").push(range_start);

            let now = active.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(now, Ordering::SeqCst);

            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }

            let response = responses
                .lock()
                .expect("responses 锁")
                .pop_front()
                .ok_or_else(|| NetError::InvalidResponse("mock 没有剩余响应".to_string()))?;

            active.fetch_sub(1, Ordering::SeqCst);

            Ok(HttpResponse {
                status: response.status,
                content_length: response.content_length,
                body: Box::pin(stream::iter(response.chunks)),
            })
        })
    }

    fn post_json<'a>(&'a self, url: &'a str, body: &'a [u8]) -> BoxFuture<'a, Result<Vec<u8>>> {
        let responses = self.responses.clone();
        let posts = self.posts.clone();
        Box::pin(async move {
            posts
                .lock()
                .expect("posts 锁")
                .push((url.to_string(), body.to_vec()));
            let response = responses
                .lock()
                .expect("responses 锁")
                .pop_front()
                .ok_or_else(|| NetError::InvalidResponse("mock 没有剩余响应".to_string()))?;
            if !(200..300).contains(&response.status) {
                return Err(NetError::status(url, response.status));
            }
            let mut bytes = Vec::new();
            for chunk in response.chunks {
                bytes.extend_from_slice(&chunk?);
            }
            Ok(bytes)
        })
    }
}
