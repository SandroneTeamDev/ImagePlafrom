//! super.img / Android 动态分区（LP metadata）解包
//!
//! 纯 Rust 实现，参考 mysticgsi/tools/extractor/formats/super.py。
//! LP metadata 是结构化二进制：geometry 头 + 带 SHA256 校验的 header + 分区表/区表。

pub mod lp;
pub use lp::{LpExtent, LpPartition, LpMetadata, read_lp_metadata, unpack_super};
