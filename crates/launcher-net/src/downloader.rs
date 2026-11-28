//! 并发下载队列：Semaphore 限流、断点续传、重试、SHA1 校验与进度事件。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use launcher_core::RemoteFile;
use sha1::{Digest, Sha1};
use tokio::fs::{self, OpenOptions};
use tokio::io::AsyncWriteExt;
use tokio::sync::{mpsc, Semaphore};

use crate::error::{NetError, Result};
use crate::mirror::Mirror;
use crate::transport::HttpTransport;

/// 下载器配置。
#[derive(Debug, Clone)]
pub struct DownloadOptions {
    /// 最大并发任务数。
    pub concurrency: usize,
    /// 失败后的额外重试次数。
    pub retries: u32,
    /// 每次重试前的等待时间（按次数线性递增）。
    pub retry_backoff: Duration,
    /// 每下载多少字节上报一次进度。
    pub report_every_bytes: u64,
    /// 单次请求（含流式读取）的超时；超时后按失败重试。
    pub request_timeout: Duration,
}

impl Default for DownloadOptions {
    fn default() -> Self {
        Self {
            concurrency: 8,
            retries: 3,
            retry_backoff: Duration::from_millis(400),
            report_every_bytes: 256 * 1024,
            request_timeout: Duration::from_secs(120),
        }
    }
}

/// 一个下载任务。
#[derive(Debug, Clone)]
pub struct DownloadTask {
    pub id: String,
    pub url: String,
    /// 主源失败后的回退地址（例如镜像失败时切回官方）。
    pub fallback_url: Option<String>,
    pub destination: PathBuf,
    pub sha1: Option<String>,
    pub size: Option<u64>,
}

impl DownloadTask {
    pub fn new(
        id: impl Into<String>,
        url: impl Into<String>,
        destination: impl Into<PathBuf>,
    ) -> Self {
        Self {
            id: id.into(),
            url: url.into(),
            fallback_url: None,
            destination: destination.into(),
            sha1: None,
            size: None,
        }
    }

    pub fn with_sha1(mut self, sha1: impl Into<String>) -> Self {
        self.sha1 = Some(sha1.into());
        self
    }

    pub fn with_size(mut self, size: u64) -> Self {
        self.size = Some(size);
        self
    }

    /// 设置回退地址（与主地址相同则忽略）。
    pub fn with_fallback(mut self, url: impl Into<String>) -> Self {
        let url = url.into();
        if !url.is_empty() && url != self.url {
            self.fallback_url = Some(url);
        }
        self
    }

    /// 由启动计划中的 RemoteFile 转换为下载任务。
    pub fn from_remote_file(id: impl Into<String>, file: &RemoteFile) -> Self {
        Self {
            id: id.into(),
            url: file.url.clone(),
            fallback_url: None,
            destination: file.destination.clone(),
            sha1: file.sha1.clone(),
            size: file.size,
        }
    }

    /// 按下载源重写地址后转换；镜像改写时保留官方地址作为回退。
    pub fn from_remote_file_with_mirror(
        id: impl Into<String>,
        file: &RemoteFile,
        mirror: &Mirror,
    ) -> Self {
        let url = mirror.rewrite(&file.url);
        let fallback_url = (url != file.url).then(|| file.url.clone());
        Self {
            id: id.into(),
            url,
            fallback_url,
            destination: file.destination.clone(),
            sha1: file.sha1.clone(),
            size: file.size,
        }
    }
}

/// 进度状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgressState {
    Started,
    Progress,
    Completed,
    Skipped,
    Failed,
}

/// 一条进度事件，供 UI 状态栏消费。
#[derive(Debug, Clone)]
pub struct ProgressEvent {
    pub task_id: String,
    pub state: ProgressState,
    pub downloaded: u64,
    pub total: Option<u64>,
}

/// 失败任务。
#[derive(Debug, Clone)]
pub struct DownloadFailure {
    pub task_id: String,
    pub url: String,
    pub message: String,
}

/// 一轮下载的汇总。
#[derive(Debug, Default)]
pub struct DownloadReport {
    pub completed: usize,
    pub skipped: usize,
    pub failed: Vec<DownloadFailure>,
    pub bytes: u64,
}

impl DownloadReport {
    pub fn is_success(&self) -> bool {
        self.failed.is_empty()
    }

    pub fn total(&self) -> usize {
        self.completed + self.skipped + self.failed.len()
    }
}

#[derive(Debug)]
enum TaskOutcome {
    Completed { bytes: u64 },
    Skipped,
    Failed { message: String },
}

/// 并发下载器；克隆后共享同一个传输层。
#[derive(Clone)]
pub struct Downloader {
    transport: Arc<dyn HttpTransport>,
    options: DownloadOptions,
}

impl Downloader {
    pub fn new(transport: Arc<dyn HttpTransport>, options: DownloadOptions) -> Self {
        Self { transport, options }
    }

    pub fn options(&self) -> &DownloadOptions {
        &self.options
    }

    /// 并发执行全部任务；单个任务失败不会中断其余任务。
    pub async fn run(
        &self,
        tasks: Vec<DownloadTask>,
        progress: Option<mpsc::Sender<ProgressEvent>>,
    ) -> DownloadReport {
        let semaphore = Arc::new(Semaphore::new(self.options.concurrency.max(1)));
        let mut joins = tokio::task::JoinSet::new();

        for task in tasks {
            let downloader = self.clone();
            let permits = semaphore.clone();
            let progress = progress.clone();
            joins.spawn(async move {
                let _permit = permits.acquire_owned().await;
                let outcome = downloader.download_one(&task, &progress).await;
                (task, outcome)
            });
        }

        let mut report = DownloadReport::default();
        while let Some(joined) = joins.join_next().await {
            match joined {
                Ok((_, TaskOutcome::Completed { bytes })) => {
                    report.completed += 1;
                    report.bytes += bytes;
                }
                Ok((_, TaskOutcome::Skipped)) => report.skipped += 1,
                Ok((task, TaskOutcome::Failed { message })) => {
                    report.failed.push(DownloadFailure {
                        task_id: task.id,
                        url: task.url,
                        message,
                    });
                }
                Err(error) => report.failed.push(DownloadFailure {
                    task_id: "<join>".to_string(),
                    url: String::new(),
                    message: error.to_string(),
                }),
            }
        }

        report
    }

    async fn download_one(
        &self,
        task: &DownloadTask,
        progress: &Option<mpsc::Sender<ProgressEvent>>,
    ) -> TaskOutcome {
        let mut task = task.clone();
        let expected_sha1 = task.sha1.clone();

        emit(progress, &task.id, ProgressState::Started, 0, task.size);

        if task.destination.exists() {
            let valid = match expected_sha1.as_deref() {
                Some(expected) => match file_sha1(&task.destination).await {
                    Ok(actual) => actual.eq_ignore_ascii_case(expected),
                    Err(error) => {
                        return TaskOutcome::Failed {
                            message: error.to_string(),
                        }
                    }
                },
                None => true,
            };

            if valid {
                emit(progress, &task.id, ProgressState::Skipped, 0, task.size);
                return TaskOutcome::Skipped;
            }

            let _ = fs::remove_file(&task.destination).await;
        }

        if let Some(parent) = task.destination.parent() {
            if let Err(error) = fs::create_dir_all(parent).await {
                return TaskOutcome::Failed {
                    message: NetError::io(parent, error).to_string(),
                };
            }
        }

        let part = part_path(&task.destination);
        let mut attempt = 0u32;

        loop {
            let attempt_result = tokio::time::timeout(
                self.options.request_timeout,
                self.attempt(&task, &part, progress),
            )
            .await
            .unwrap_or_else(|_| {
                Err(NetError::InvalidResponse(format!(
                    "请求超时（{} 秒）",
                    self.options.request_timeout.as_secs()
                )))
            });

            match attempt_result {
                Ok(bytes) => {
                    if let Some(expected) = expected_sha1.as_deref() {
                        match file_sha1(&part).await {
                            Ok(actual) if actual.eq_ignore_ascii_case(expected) => {}
                            Ok(actual) => {
                                let _ = fs::remove_file(&part).await;
                                if attempt >= self.options.retries {
                                    if switch_to_fallback(&mut task, &part, &mut attempt).await {
                                        continue;
                                    }
                                    return TaskOutcome::Failed {
                                        message: format!(
                                            "SHA1 校验失败：期望 {expected}，实际 {actual}"
                                        ),
                                    };
                                }
                                attempt += 1;
                                self.backoff(attempt).await;
                                continue;
                            }
                            Err(error) => {
                                return TaskOutcome::Failed {
                                    message: error.to_string(),
                                }
                            }
                        }
                    }

                    if task.destination.exists() {
                        let _ = fs::remove_file(&task.destination).await;
                    }
                    if let Err(error) = fs::rename(&part, &task.destination).await {
                        return TaskOutcome::Failed {
                            message: NetError::io(&task.destination, error).to_string(),
                        };
                    }

                    emit(
                        progress,
                        &task.id,
                        ProgressState::Completed,
                        bytes,
                        task.size,
                    );
                    return TaskOutcome::Completed { bytes };
                }
                Err(error) => {
                    tracing::warn!(
                        task = %task.id,
                        attempt = attempt + 1,
                        %error,
                        "下载失败，准备重试"
                    );
                    if attempt >= self.options.retries {
                        if switch_to_fallback(&mut task, &part, &mut attempt).await {
                            continue;
                        }
                        emit(progress, &task.id, ProgressState::Failed, 0, task.size);
                        return TaskOutcome::Failed {
                            message: error.to_string(),
                        };
                    }
                    attempt += 1;
                    self.backoff(attempt).await;
                }
            }
        }
    }

    async fn backoff(&self, attempt: u32) {
        let delay = self.options.retry_backoff.saturating_mul(attempt.max(1));
        tokio::time::sleep(delay).await;
    }

    /// 单次尝试：优先从 .part 断点续传，服务器忽略 Range 时自动重下。
    async fn attempt(
        &self,
        task: &DownloadTask,
        part: &Path,
        progress: &Option<mpsc::Sender<ProgressEvent>>,
    ) -> Result<u64> {
        let existing = fs::metadata(part)
            .await
            .map(|metadata| metadata.len())
            .unwrap_or(0);

        let response = self
            .transport
            .fetch(&task.url, (existing > 0).then_some(existing))
            .await?;

        if response.status != 200 && response.status != 206 {
            return Err(NetError::status(&task.url, response.status));
        }

        let append = response.status == 206 && existing > 0;
        if !append && existing > 0 {
            let _ = fs::remove_file(part).await;
        }
        let start = if append { existing } else { 0 };

        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .append(append)
            .truncate(!append)
            .open(part)
            .await
            .map_err(|error| NetError::io(part, error))?;

        let total = task
            .size
            .or_else(|| response.content_length.map(|length| length + start));
        let mut downloaded = start;
        let mut last_report = start;
        let mut body = response.body;
        let threshold = self.options.report_every_bytes.max(1);

        while let Some(chunk) = body.next().await {
            let chunk = chunk?;
            if chunk.is_empty() {
                continue;
            }
            file.write_all(&chunk)
                .await
                .map_err(|error| NetError::io(part, error))?;
            downloaded += chunk.len() as u64;

            if downloaded - last_report >= threshold {
                last_report = downloaded;
                emit(
                    progress,
                    &task.id,
                    ProgressState::Progress,
                    downloaded,
                    total,
                );
            }
        }

        file.flush()
            .await
            .map_err(|error| NetError::io(part, error))?;

        Ok(downloaded)
    }
}

/// 主源重试耗尽后切换到回退地址；切换时丢弃主源留下的半成品。
async fn switch_to_fallback(task: &mut DownloadTask, part: &Path, attempt: &mut u32) -> bool {
    let Some(fallback) = task.fallback_url.clone() else {
        return false;
    };
    if fallback == task.url {
        return false;
    }

    task.url = fallback;
    task.fallback_url = None;
    *attempt = 0;
    let _ = fs::remove_file(part).await;
    tracing::warn!(task = %task.id, "主下载源失败，切换到回退源");
    true
}

fn emit(
    progress: &Option<mpsc::Sender<ProgressEvent>>,
    task_id: &str,
    state: ProgressState,
    downloaded: u64,
    total: Option<u64>,
) {
    if let Some(sender) = progress {
        let _ = sender.try_send(ProgressEvent {
            task_id: task_id.to_string(),
            state,
            downloaded,
            total,
        });
    }
}

fn part_path(destination: &Path) -> PathBuf {
    let mut name = destination.as_os_str().to_os_string();
    name.push(".part");
    PathBuf::from(name)
}

async fn file_sha1(path: &Path) -> Result<String> {
    let owned = path.to_path_buf();
    let result = tokio::task::spawn_blocking(move || -> std::io::Result<String> {
        use std::io::Read;

        let mut file = std::fs::File::open(&owned)?;
        let mut hasher = Sha1::new();
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let read = file.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
        }
        Ok(hex(&hasher.finalize()))
    })
    .await
    .map_err(|error| NetError::InvalidResponse(format!("哈希任务失败：{error}")))?;

    result.map_err(|error| NetError::io(path, error))
}

fn hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{MockResponse, MockTransport};
    use bytes::Bytes;
    use tempfile::tempdir;

    fn sha1_of(bytes: &[u8]) -> String {
        let mut hasher = Sha1::new();
        hasher.update(bytes);
        hex(&hasher.finalize())
    }

    fn downloader(transport: MockTransport, options: DownloadOptions) -> Downloader {
        Downloader::new(Arc::new(transport), options)
    }

    fn fast_options(concurrency: usize) -> DownloadOptions {
        DownloadOptions {
            concurrency,
            retries: 1,
            retry_backoff: Duration::from_millis(1),
            report_every_bytes: 1,
            request_timeout: Duration::from_secs(30),
        }
    }

    #[tokio::test]
    async fn downloads_and_verifies_sha1() {
        let temp = tempdir().expect("临时目录");
        let destination = temp.path().join("sub/file.txt");
        let content = b"hello world";
        let transport = MockTransport::new();
        transport.push(MockResponse {
            status: 200,
            content_length: Some(content.len() as u64),
            chunks: vec![
                Ok(Bytes::from_static(b"hello ")),
                Ok(Bytes::from_static(b"world")),
            ],
        });

        let task = DownloadTask::new("a", "https://example.invalid/a", destination.clone())
            .with_sha1(sha1_of(content))
            .with_size(content.len() as u64);

        let report = downloader(transport.clone(), fast_options(2))
            .run(vec![task], None)
            .await;

        assert!(report.is_success());
        assert_eq!(report.completed, 1);
        assert_eq!(report.bytes, content.len() as u64);
        assert_eq!(std::fs::read(&destination).expect("读取"), content);
        assert_eq!(transport.ranges(), vec![None]);
    }

    #[tokio::test]
    async fn skips_existing_valid_file() {
        let temp = tempdir().expect("临时目录");
        let destination = temp.path().join("file.txt");
        std::fs::write(&destination, b"cached").expect("写入");
        let transport = MockTransport::new();

        let task = DownloadTask::new("a", "https://example.invalid/a", destination.clone())
            .with_sha1(sha1_of(b"cached"));

        let report = downloader(transport.clone(), fast_options(2))
            .run(vec![task], None)
            .await;

        assert_eq!(report.skipped, 1);
        assert_eq!(report.completed, 0);
        assert!(transport.ranges().is_empty());
    }

    #[tokio::test]
    async fn retries_after_stream_failure() {
        let temp = tempdir().expect("临时目录");
        let destination = temp.path().join("file.bin");
        let content = b"retry-ok";
        let transport = MockTransport::new();
        transport.push(MockResponse {
            status: 200,
            content_length: Some(content.len() as u64),
            chunks: vec![Err(NetError::InvalidResponse("模拟断流".to_string()))],
        });
        transport.push(MockResponse {
            status: 200,
            content_length: Some(content.len() as u64),
            chunks: vec![Ok(Bytes::from_static(b"retry-ok"))],
        });

        let task = DownloadTask::new("a", "https://example.invalid/a", destination.clone())
            .with_sha1(sha1_of(content));

        let report = downloader(transport.clone(), fast_options(1))
            .run(vec![task], None)
            .await;

        assert!(report.is_success(), "{:?}", report.failed);
        assert_eq!(report.completed, 1);
        assert_eq!(std::fs::read(&destination).expect("读取"), content);
        assert_eq!(transport.ranges().len(), 2);
    }

    #[tokio::test]
    async fn fails_after_bad_checksum_retries() {
        let temp = tempdir().expect("临时目录");
        let destination = temp.path().join("file.bin");
        let transport = MockTransport::new();
        for _ in 0..2 {
            transport.push(MockResponse {
                status: 200,
                content_length: Some(3),
                chunks: vec![Ok(Bytes::from_static(b"bad"))],
            });
        }

        let task = DownloadTask::new("a", "https://example.invalid/a", destination.clone())
            .with_sha1(sha1_of(b"good"));

        let report = downloader(transport, fast_options(1))
            .run(vec![task], None)
            .await;

        assert_eq!(report.completed, 0);
        assert_eq!(report.failed.len(), 1);
        assert!(report.failed[0].message.contains("SHA1"));
        assert!(!destination.exists());
    }

    #[tokio::test]
    async fn resumes_from_partial_file() {
        let temp = tempdir().expect("临时目录");
        let destination = temp.path().join("file.bin");
        let part = part_path(&destination);
        std::fs::write(&part, b"hello ").expect("写入部分文件");
        let content = b"hello world";

        let transport = MockTransport::new();
        transport.push(MockResponse {
            status: 206,
            content_length: Some(5),
            chunks: vec![Ok(Bytes::from_static(b"world"))],
        });

        let task = DownloadTask::new("a", "https://example.invalid/a", destination.clone())
            .with_sha1(sha1_of(content));

        let report = downloader(transport.clone(), fast_options(1))
            .run(vec![task], None)
            .await;

        assert!(report.is_success(), "{:?}", report.failed);
        assert_eq!(std::fs::read(&destination).expect("读取"), content);
        assert_eq!(transport.ranges(), vec![Some(6)]);
    }

    #[tokio::test]
    async fn respects_concurrency_limit() {
        let temp = tempdir().expect("临时目录");
        let transport = MockTransport::with_delay(Duration::from_millis(15));
        let mut tasks = Vec::new();
        for index in 0..6 {
            transport.push(MockResponse {
                status: 200,
                content_length: Some(2),
                chunks: vec![Ok(Bytes::from_static(b"ok"))],
            });
            tasks.push(DownloadTask::new(
                format!("task-{index}"),
                "https://example.invalid/x",
                temp.path().join(format!("file-{index}.bin")),
            ));
        }

        let report = downloader(
            transport.clone(),
            DownloadOptions {
                concurrency: 2,
                retries: 0,
                retry_backoff: Duration::from_millis(1),
                report_every_bytes: 1,
                request_timeout: Duration::from_secs(30),
            },
        )
        .run(tasks, None)
        .await;

        assert_eq!(report.completed, 6);
        assert!(transport.peak() <= 2, "peak = {}", transport.peak());
        assert!(transport.peak() >= 2, "peak = {}", transport.peak());
    }

    #[tokio::test]
    async fn emits_progress_events() {
        let temp = tempdir().expect("临时目录");
        let destination = temp.path().join("file.bin");
        let transport = MockTransport::new();
        transport.push(MockResponse {
            status: 200,
            content_length: Some(4),
            chunks: vec![Ok(Bytes::from_static(b"data"))],
        });

        let (sender, mut receiver) = mpsc::channel(16);
        let task = DownloadTask::new("a", "https://example.invalid/a", destination.clone());
        let report = downloader(transport, fast_options(1))
            .run(vec![task], Some(sender))
            .await;
        assert_eq!(report.completed, 1);

        let mut states = Vec::new();
        while let Ok(event) = receiver.try_recv() {
            states.push(event.state);
        }
        assert!(states.contains(&ProgressState::Started));
        assert!(states.contains(&ProgressState::Completed));
    }

    #[tokio::test]
    async fn reports_http_errors() {
        let temp = tempdir().expect("临时目录");
        let transport = MockTransport::new();
        for _ in 0..2 {
            transport.push(MockResponse {
                status: 404,
                content_length: Some(0),
                chunks: Vec::new(),
            });
        }

        let task = DownloadTask::new(
            "a",
            "https://example.invalid/missing",
            temp.path().join("f"),
        );
        let report = downloader(transport, fast_options(0))
            .run(vec![task], None)
            .await;

        assert_eq!(report.failed.len(), 1);
        assert!(report.failed[0].message.contains("404"));
    }
}
