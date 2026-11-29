//! DSU 镜像准备（纯数据部分）
//!
//! 注意：Android 系统侧 DSU 安装（binder/权限）属于平台层职责，不在此 crate 内。
//! 这里只处理镜像本身：gzip 大小读取、镜像对齐校验等。

pub mod image;
pub use image::{gzip_original_size, check_alignment};
