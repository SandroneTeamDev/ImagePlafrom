//! # ImagePlafrom Core
//!
//! 纯 Rust 核心层：Android 固件处理（GSI 生产、镜像处理、DSU 镜像准备）。
//! 平台对接层（Kotlin/Android、.NET/Windows 等）通过本 crate 暴露的 API 调用。
//!
//! 设计原则：
//! - 所有能力纯 Rust 实现，不依赖外部命令行工具
//! - 错误统一为 `CoreError`，平台层可映射为本地文案
//! - 任务化 + 事件流，便于任意语言绑定

pub mod error;
pub mod image;
pub mod dsu;
pub mod gsi;
pub mod contract;
pub mod dat;
pub mod superimg;
pub mod fs;

pub use error::{CoreError, ErrorCode, Result};
pub use contract::{ProgressEvent, TaskConfig, TaskManager, TaskStatus, LogLevel};
pub use image::detect::{detect_format, detect_from_bytes, ImageFormat};

/// crate 版本
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// 一行式能力声明（供平台层启动时显示）
pub fn banner() -> String {
    format!(
        "ImagePlafrom Core v{} | 格式: {:?} | 全部纯 Rust 实现",
        VERSION,
        contract::supported_formats()
    )
}
