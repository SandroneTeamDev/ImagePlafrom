//! 镜像格式探测（基于 magic 与结构特征）
//!
//! 魔数表参考 TIK (ColdWindScholar) 的 utils.formats，覆盖 Android 常见分区/压缩格式。

use crate::error::Result;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    AndroidSparse,
    OtaPayload,
    Gzip,
    Xz,
    Zstd,
    Bzip2,
    Lz4,
    Ext4,
    Erofs,
    F2fs,
    Super,
    Boot,
    VendorBoot,
    Dtb,
    Dtbo,
    Vbmeta,
    Zip,
    Ozip,
    Raw,
    Empty,
}

impl ImageFormat {
    pub fn as_str(&self) -> &'static str {
        match self {
            ImageFormat::AndroidSparse => "android-sparse",
            ImageFormat::OtaPayload => "ota-payload",
            ImageFormat::Gzip => "gzip-image",
            ImageFormat::Xz => "xz-image",
            ImageFormat::Zstd => "zstd-image",
            ImageFormat::Bzip2 => "bzip2-image",
            ImageFormat::Lz4 => "lz4-image",
            ImageFormat::Ext4 => "ext4-image",
            ImageFormat::Erofs => "erofs-image",
            ImageFormat::F2fs => "f2fs-image",
            ImageFormat::Super => "super-image",
            ImageFormat::Boot => "boot-image",
            ImageFormat::VendorBoot => "vendor-boot-image",
            ImageFormat::Dtb => "dtb-image",
            ImageFormat::Dtbo => "dtbo-image",
            ImageFormat::Vbmeta => "vbmeta-image",
            ImageFormat::Zip => "zip-archive",
            ImageFormat::Ozip => "ozip-image",
            ImageFormat::Raw => "raw-image",
            ImageFormat::Empty => "empty",
        }
    }
}

/// 探测文件格式：读取头部 magic 判断
/// 对 super 特殊处理：扫描非零后的 "gDla" 标记（TIK is_super）
pub fn detect_format(path: &Path) -> Result<ImageFormat> {
    let mut f = File::open(path)?;
    let mut head = [0u8; 4096];
    let n = f.read(&mut head)?;
    if n == 0 {
        return Ok(ImageFormat::Empty);
    }
    // super 可能在 offset 0 前有 0x00 填充，或 offset 4096
    if is_super_at_head(path, &head[..n]) {
        return Ok(ImageFormat::Super);
    }
    Ok(detect_from_bytes(&head[..n]))
}

/// 检测 super：找第一个非零字节后的 "gDla"（小端 0x616C4467），
/// 或 offset 4096 处的 "gDla"
fn is_super_at_head(path: &Path, head: &[u8]) -> bool {
    // 常规：跳过前导 0x00，随后 4 字节是 "gDla"
    if let Some(first) = head.iter().position(|&b| b != 0) {
        if first + 5 <= head.len() && &head[first + 1..first + 5] == b"gDla" {
            return true;
        }
    }
    // 备用：offset 4096 处直接是 "gDla"
    if let Ok(mut f) = File::open(path) {
        if f.seek(SeekFrom::Start(4096)).is_ok() {
            let mut buf = [0u8; 4];
            if f.read_exact(&mut buf).is_ok() && &buf == b"gDla" {
                return true;
            }
        }
    }
    false
}

/// 从字节 slice 探测格式（供内存数据/流式入口使用）
/// magic 表和偏移与 TIK utils.formats 保持一致
pub fn detect_from_bytes(data: &[u8]) -> ImageFormat {
    // === offset 0 的 magic ===
    // 全部用 starts_with，天然避免短数据越界
    if data.starts_with(&[0x3A, 0xFF, 0x26, 0xED]) { return ImageFormat::AndroidSparse; }
    if data.starts_with(b"CrAU") { return ImageFormat::OtaPayload; }
    if data.starts_with(&[0xE2, 0xE1, 0xF5, 0xE0]) { return ImageFormat::Erofs; }
    if data.starts_with(&[0x10, 0x20, 0xF5, 0xF2]) { return ImageFormat::F2fs; }
    if data.starts_with(b"ANDROID!") { return ImageFormat::Boot; }
    if data.starts_with(b"VNDRBOOT") { return ImageFormat::VendorBoot; }
    if data.starts_with(b"AVB0") { return ImageFormat::Vbmeta; }
    if data.starts_with(&[0xD7, 0xB7, 0xAB, 0x1E]) { return ImageFormat::Dtbo; }
    if data.starts_with(&[0xD0, 0x0D, 0xFE, 0xED]) { return ImageFormat::Dtb; }
    if data.starts_with(b"OPPOENCRYPT!") { return ImageFormat::Ozip; }
    if data.starts_with(b"PK") || data.starts_with(b"7z") { return ImageFormat::Zip; }
    if data.starts_with(&[0x1F, 0x8B]) { return ImageFormat::Gzip; }
    if data.starts_with(b"BZh") { return ImageFormat::Bzip2; }
    if data.starts_with(&[0xFD, b'7', b'z', b'X', b'Z', 0x00]) { return ImageFormat::Xz; }
    if data.starts_with(&[0x28, 0xB5, 0x2F, 0xFD]) { return ImageFormat::Zstd; }
    if data.starts_with(&[0x02, 0x21, 0x4C, 0x18])
        || data.starts_with(&[0x03, 0x21, 0x4C, 0x18])
        || data.starts_with(&[0x04, 0x22, 0x4D, 0x18]) { return ImageFormat::Lz4; }

    // === offset 1024 的 magic（文件系统超级块）===
    if data.len() >= 1028 {
        // EROFS: 0xE0F5E1E2 小端 -> E2 E1 F5 E0
        if data[1024..1028] == [0xE2, 0xE1, 0xF5, 0xE0] { return ImageFormat::Erofs; }
        // F2FS: 0xF2F52010 小端 -> 10 20 F5 F2
        if data[1024..1028] == [0x10, 0x20, 0xF5, 0xF2] { return ImageFormat::F2fs; }
    }
    // ext4: 0xEF53 小端 -> 53 EF，位于 1024+56 = 1080
    if data.len() >= 1082 && data[1080] == 0x53 && data[1081] == 0xEF {
        return ImageFormat::Ext4;
    }
    ImageFormat::Raw
}

/// gzip 尾部 ISIZE（原始大小，mod 2^32）
pub fn gzip_isize(path: &Path) -> Result<u32> {
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();
    if len < 4 {
        return Err(crate::error::CoreError::format("gzip 文件过小，无法读取 ISIZE"));
    }
    f.seek(SeekFrom::End(-4))?;
    let mut buf = [0u8; 4];
    f.read_exact(&mut buf)?;
    Ok(u32::from_le_bytes(buf))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(offset: usize, magic: &[u8]) -> Vec<u8> {
        let mut v = vec![0u8; offset + magic.len()];
        v[offset..].copy_from_slice(magic);
        v
    }

    #[test]
    fn test_ext4_magic() {
        assert_eq!(detect_from_bytes(&at(1080, &[0x53, 0xEF])), ImageFormat::Ext4);
    }
    #[test]
    fn test_erofs_magic() {
        assert_eq!(detect_from_bytes(&at(1024, &[0xE2, 0xE1, 0xF5, 0xE0])), ImageFormat::Erofs);
    }
    #[test]
    fn test_f2fs_magic() {
        assert_eq!(detect_from_bytes(&at(1024, &[0x10, 0x20, 0xF5, 0xF2])), ImageFormat::F2fs);
    }
    #[test]
    fn test_sparse_magic() {
        assert_eq!(detect_from_bytes(&[0x3A, 0xFF, 0x26, 0xED]), ImageFormat::AndroidSparse);
    }
    #[test]
    fn test_boot_vbmeta_dtb() {
        assert_eq!(detect_from_bytes(b"ANDROID!123"), ImageFormat::Boot);
        assert_eq!(detect_from_bytes(b"AVB01234"), ImageFormat::Vbmeta);
        assert_eq!(detect_from_bytes(&[0xD0, 0x0D, 0xFE, 0xED]), ImageFormat::Dtb);
    }
    #[test]
    fn test_compressed() {
        assert_eq!(detect_from_bytes(&[0x1F, 0x8B, 0x00]), ImageFormat::Gzip);
        assert_eq!(detect_from_bytes(&[0x28, 0xB5, 0x2F, 0xFD]), ImageFormat::Zstd);
        assert_eq!(detect_from_bytes(b"BZh9"), ImageFormat::Bzip2);
        assert_eq!(detect_from_bytes(&[0xFD, b'7', b'z', b'X', b'Z', 0x00]), ImageFormat::Xz);
    }
    #[test]
    fn test_zip_ozip() {
        assert_eq!(detect_from_bytes(b"PK\x03\x04"), ImageFormat::Zip);
        assert_eq!(detect_from_bytes(b"OPPOENCRYPT!"), ImageFormat::Ozip);
    }
    #[test]
    fn test_raw_empty() {
        assert_eq!(detect_from_bytes(&[]), ImageFormat::Raw); // 空 slice 走 Raw（detect_format 里空文件返回 Empty）
        assert_eq!(detect_from_bytes(&[0x00; 16]), ImageFormat::Raw);
    }
}
