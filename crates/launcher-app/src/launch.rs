//! 启动运行时：实例状态机、日志分级与进程终止。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard};

use launcher_core::{Instance, VersionSummary};
use launcher_java::JavaInstallation;
use tokio::task::AbortHandle;

/// 单个实例的运行时状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InstanceState {
    #[default]
    Idle,
    Preparing,
    Downloading,
    Running {
        pid: u32,
    },
}

impl InstanceState {
    pub fn is_busy(self) -> bool {
        !matches!(self, Self::Idle)
    }

    pub fn label(self) -> String {
        match self {
            Self::Idle => "空闲".to_string(),
            Self::Preparing => "准备中".to_string(),
            Self::Downloading => "下载中".to_string(),
            Self::Running { pid } => format!("运行中（PID {pid}）"),
        }
    }
}

/// 启动流水线阶段，用于状态栏文案。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchStage {
    Resolving,
    Libraries,
    Natives,
    Assets,
    Starting,
}

impl LaunchStage {
    pub fn label(self) -> &'static str {
        match self {
            Self::Resolving => "解析版本",
            Self::Libraries => "校验库文件",
            Self::Natives => "解压 natives",
            Self::Assets => "校验资源对象",
            Self::Starting => "启动进程",
        }
    }
}

/// 日志级别。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    Info,
    Warn,
    Error,
}

impl LogLevel {
    pub fn label(self) -> &'static str {
        match self {
            Self::Info => "INFO",
            Self::Warn => "WARN",
            Self::Error => "ERROR",
        }
    }
}

/// 从 Minecraft / Java 的一行输出推断级别。
pub fn classify_log_line(line: &str) -> LogLevel {
    let upper = line.to_ascii_uppercase();
    let error = upper.contains("/ERROR]")
        || upper.contains("[ERROR]")
        || upper.contains("/FATAL]")
        || upper.contains("[FATAL]")
        || upper.contains("EXCEPTION IN THREAD")
        || upper.contains("UNRECOGNIZED OPTION")
        || upper.contains("COULD NOT")
        || upper.contains("FAILED TO")
        || upper.starts_with("ERROR:")
        || upper.starts_with("FATAL:")
        || upper.starts_with("EXCEPTION");
    if error {
        return LogLevel::Error;
    }

    let warn = upper.contains("/WARN]")
        || upper.contains("[WARN]")
        || upper.contains(" WARN ")
        || upper.starts_with("WARN:")
        || upper.starts_with("WARNING:");
    if warn {
        LogLevel::Warn
    } else {
        LogLevel::Info
    }
}

/// 解析后的一条日志。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub level: LogLevel,
    pub text: String,
}

/// 逐行解析 Minecraft 的 log4j XML 输出，也兼容普通文本行。
#[derive(Debug, Default)]
pub struct LogParser {
    in_event: bool,
    level: Option<LogLevel>,
    thread: Option<String>,
    message: String,
}

impl LogParser {
    pub fn push(&mut self, raw: &str) -> Option<LogEntry> {
        let line = raw.trim_end();
        let trimmed = line.trim_start();

        if trimmed.starts_with("<log4j:Event") {
            self.in_event = true;
            self.level = parse_level_attribute(trimmed);
            self.thread = parse_attribute(trimmed, "thread");
            self.message.clear();
            return None;
        }

        if trimmed.contains("</log4j:Event>") {
            if !self.in_event {
                return None;
            }
            let entry = finish_event(self.level.take(), self.thread.take(), &self.message);
            self.message.clear();
            self.in_event = false;
            return entry;
        }

        if let Some(cdata) = extract_cdata(line) {
            let text = cdata.replace('\n', " | ").trim().to_string();
            if !text.is_empty() {
                if self.in_event {
                    if !self.message.is_empty() {
                        self.message.push_str(" | ");
                    }
                    self.message.push_str(&text);
                    return None;
                }
                let level = classify_log_line(&text);
                return Some(LogEntry { level, text });
            }
            return None;
        }

        if self.in_event {
            // 事件属性或 Throwable 的裸文本行：只保留非标签内容。
            let text = strip_tags(line).trim().to_string();
            if !text.is_empty() {
                if !self.message.is_empty() {
                    self.message.push_str(" | ");
                }
                self.message.push_str(&text);
            }
            return None;
        }

        let text = strip_tags(line).trim().to_string();
        if text.is_empty() {
            return None;
        }
        let level = classify_log_line(&text);
        Some(LogEntry { level, text })
    }

    /// 流结束时补发尚未闭合的事件。
    pub fn flush(&mut self) -> Option<LogEntry> {
        if !self.in_event {
            return None;
        }
        let entry = finish_event(self.level.take(), self.thread.take(), &self.message);
        self.message.clear();
        self.in_event = false;
        entry
    }
}

fn finish_event(
    level: Option<LogLevel>,
    thread: Option<String>,
    message: &str,
) -> Option<LogEntry> {
    let message = message.trim();
    if message.is_empty() {
        return None;
    }
    let level = level.unwrap_or_else(|| classify_log_line(message));
    let text = match thread.filter(|thread| !thread.is_empty()) {
        Some(thread) => format!("[{thread}/{}] {message}", level.label()),
        None => format!("[{}] {message}", level.label()),
    };
    Some(LogEntry { level, text })
}

fn parse_level_attribute(line: &str) -> Option<LogLevel> {
    let raw = parse_attribute(line, "level")?;
    Some(match raw.to_ascii_uppercase().as_str() {
        "ERROR" | "FATAL" => LogLevel::Error,
        "WARN" => LogLevel::Warn,
        _ => LogLevel::Info,
    })
}

fn parse_attribute(line: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=\"");
    let start = line.find(&needle)? + needle.len();
    let rest = &line[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn extract_cdata(line: &str) -> Option<&str> {
    let start = line.find("<![CDATA[")? + "<![CDATA[".len();
    let rest = &line[start..];
    let end = rest.find("]]>")?;
    Some(&rest[..end])
}

fn strip_tags(line: &str) -> String {
    let mut output = String::with_capacity(line.len());
    let mut in_tag = false;
    for character in line.chars() {
        match character {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => output.push(character),
            _ => {}
        }
    }
    output
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// UI 使用的版本摘要。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionOption {
    pub id: String,
    pub version_type: String,
    pub release: bool,
    pub release_time: String,
}

impl VersionOption {
    pub fn from_summary(summary: &VersionSummary) -> Self {
        let version_type = summary
            .version_type
            .as_ref()
            .map(|kind| kind.as_str().to_string())
            .unwrap_or_else(|| "unknown".to_string());
        Self {
            id: summary.id.clone(),
            release: summary
                .version_type
                .as_ref()
                .map(|kind| kind.is_release())
                .unwrap_or(false),
            version_type,
            release_time: summary.release_time.clone(),
        }
    }
}

/// UI 使用的 Java 候选项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaOption {
    pub home: PathBuf,
    pub major: u32,
    pub label: String,
}

impl JavaOption {
    pub fn from_installation(installation: &JavaInstallation) -> Self {
        Self {
            home: installation.home.clone(),
            major: installation.major,
            label: format!(
                "Java {} · {} · {}",
                installation.major,
                installation.source.label(),
                installation.home.display()
            ),
        }
    }
}

/// 每个实例的运行时状态、启动任务与取消标记。
#[derive(Debug, Default)]
pub struct LaunchRegistry {
    states: Mutex<HashMap<String, InstanceState>>,
    tasks: Mutex<HashMap<String, AbortHandle>>,
    cancels: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

impl LaunchRegistry {
    pub fn state(&self, key: &str) -> InstanceState {
        lock(&self.states).get(key).copied().unwrap_or_default()
    }

    /// 仅在 Idle 时进入 Preparing；返回 false 表示已有启动流程。
    pub fn try_begin(&self, key: &str) -> bool {
        let mut states = lock(&self.states);
        if states.get(key).copied().unwrap_or_default().is_busy() {
            return false;
        }
        states.insert(key.to_string(), InstanceState::Preparing);
        true
    }

    pub fn set_state(&self, key: &str, state: InstanceState) {
        lock(&self.states).insert(key.to_string(), state);
    }

    pub fn install(&self, key: &str, task: AbortHandle, cancel: Arc<AtomicBool>) {
        lock(&self.tasks).insert(key.to_string(), task);
        lock(&self.cancels).insert(key.to_string(), cancel);
    }

    pub fn task(&self, key: &str) -> Option<AbortHandle> {
        lock(&self.tasks).remove(key)
    }

    pub fn cancel_flag(&self, key: &str) -> Option<Arc<AtomicBool>> {
        lock(&self.cancels).get(key).cloned()
    }

    /// 启动流程结束后清理任务记录并回到 Idle。
    pub fn finish(&self, key: &str) {
        lock(&self.tasks).remove(key);
        lock(&self.cancels).remove(key);
        self.set_state(key, InstanceState::Idle);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// 进程在状态表中的键：实例目录名。
pub fn instance_key(instance: &Instance) -> String {
    instance
        .root()
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| instance.name().to_string())
}

/// 跨平台终止进程树。
pub fn terminate_process(pid: u32) -> Result<(), String> {
    #[cfg(windows)]
    {
        let output = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/F", "/T"])
            .output()
            .map_err(|error| error.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            let message = String::from_utf8_lossy(&output.stderr).trim().to_string();
            Err(if message.is_empty() {
                format!("taskkill 退出码 {:?}", output.status.code())
            } else {
                message
            })
        }
    }

    #[cfg(unix)]
    {
        let output = std::process::Command::new("kill")
            .args(["-9", &pid.to_string()])
            .output()
            .map_err(|error| error.to_string())?;
        if output.status.success() {
            return Ok(());
        }
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }

    #[cfg(not(any(windows, unix)))]
    {
        let _ = pid;
        Err("当前平台不支持终止进程".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_machine_blocks_duplicate_launches() {
        let registry = LaunchRegistry::default();
        assert!(registry.try_begin("1.21.4"));
        assert!(!registry.try_begin("1.21.4"));
        assert_eq!(registry.state("1.21.4"), InstanceState::Preparing);

        registry.set_state("1.21.4", InstanceState::Downloading);
        assert!(registry.state("1.21.4").is_busy());

        registry.finish("1.21.4");
        assert_eq!(registry.state("1.21.4"), InstanceState::Idle);
        assert!(registry.try_begin("1.21.4"));
    }

    #[test]
    fn running_state_exposes_pid() {
        let state = InstanceState::Running { pid: 4321 };
        assert_eq!(state.label(), "运行中（PID 4321）");
        assert!(state.is_busy());
    }

    #[test]
    fn classifies_minecraft_log_levels() {
        assert_eq!(
            classify_log_line("[12:00:00] [Render thread/INFO]: Backend library: LWJGL"),
            LogLevel::Info
        );
        assert_eq!(
            classify_log_line("[12:00:00] [main/WARN]: Unable to resolve texture"),
            LogLevel::Warn
        );
        assert_eq!(
            classify_log_line("[12:00:00] [main/ERROR]: Failed to load driver"),
            LogLevel::Error
        );
        assert_eq!(
            classify_log_line("Exception in thread \"main\" java.lang.Error"),
            LogLevel::Error
        );
        assert_eq!(classify_log_line("WARN: deprecated option"), LogLevel::Warn);
        assert_eq!(
            classify_log_line("Unrecognized option: -XX+UseG1GC"),
            LogLevel::Error
        );
    }

    #[test]
    fn parses_log4j_xml_events() {
        let mut parser = LogParser::default();
        assert!(parser
            .push(r#"  <log4j:Event logger="x" timestamp="1" level="INFO" thread="Render thread">"#)
            .is_none());
        assert!(parser
            .push(r#"    <log4j:Message><![CDATA[Backend library: LWJGL]]></log4j:Message>"#)
            .is_none());
        let entry = parser.push("  </log4j:Event>").expect("事件闭合");
        assert_eq!(entry.level, LogLevel::Info);
        assert_eq!(entry.text, "[Render thread/INFO] Backend library: LWJGL");

        assert!(parser
            .push(r#"<log4j:Event logger="x" timestamp="2" level="ERROR" thread="main">"#)
            .is_none());
        parser.push(r#"<log4j:Message><![CDATA[Failed to start]]></log4j:Message>"#);
        let entry = parser.push("</log4j:Event>").expect("错误事件");
        assert_eq!(entry.level, LogLevel::Error);
        assert_eq!(entry.text, "[main/ERROR] Failed to start");
    }

    #[test]
    fn parser_keeps_plain_lines_and_strips_tags() {
        let mut parser = LogParser::default();
        let entry = parser.push("OpenAL initialized").expect("普通日志");
        assert_eq!(entry.level, LogLevel::Info);
        assert_eq!(entry.text, "OpenAL initialized");

        let entry = parser.push("WARN: deprecated option").expect("警告日志");
        assert_eq!(entry.level, LogLevel::Warn);
    }

    #[test]
    fn version_option_marks_release() {
        let summary: VersionSummary = serde_json::from_value(serde_json::json!({
            "id": "1.21.4",
            "type": "release",
            "url": "https://example.invalid/1.21.4.json",
            "releaseTime": "2024-12-03T10:12:57+00:00"
        }))
        .expect("摘要");
        let option = VersionOption::from_summary(&summary);
        assert_eq!(option.id, "1.21.4");
        assert!(option.release);
        assert_eq!(option.version_type, "release");
    }
}
