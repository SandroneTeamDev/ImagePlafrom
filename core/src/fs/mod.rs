//! 文件系统解包（纯 Rust，无外部工具）
//!
//! 支持 ext2/3/4、F2FS 的只读提取，保留 SELinux label（xattr）。

pub mod ext4;
pub mod f2fs;
pub mod erofs;
pub mod writer;
pub mod f2fs_writer;

pub use ext4::{Ext4Fs, extract_ext4};
pub use f2fs::{F2fsFs, extract_f2fs};
pub use erofs::{ErofsFs, extract_erofs};
pub use writer::{FsType, build_image, build_ext_image, build_erofs_image, build_f2fs_image};

#[cfg(feature = "writer-erofs-compress")]
pub mod erofs_writer;
