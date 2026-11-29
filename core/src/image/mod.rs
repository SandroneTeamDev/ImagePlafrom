//! 镜像格式层
//!
//! 全部使用纯 Rust 实现，不依赖外部命令行工具（lpunpack/simg2img 等）。

pub mod detect;
pub mod sparse;
pub mod proto;
pub mod payload;
pub mod bsdiff;

pub use detect::{ImageFormat, detect_format};
