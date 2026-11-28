//! Java 运行时探测与版本匹配。
//!
//! 探测来源：JAVA_HOME、PATH、Windows 注册表、macOS / Linux 标准目录，
//! 以及调用方提供的本地隔离 JRE 目录。每个候选都会执行 java -version 解析主版本。

pub mod detect;
pub mod error;
pub mod version;

pub use detect::{
    candidate_homes, detect, detect_all, find_for, homes_under, is_java_home,
    java_executable_for_home, parse_registry_output, path_java_executables, probe, select_for,
    JavaInstallation, JavaSource,
};
pub use error::{JavaError, Result};
pub use version::{parse_major, parse_version_output, JavaVersion};
