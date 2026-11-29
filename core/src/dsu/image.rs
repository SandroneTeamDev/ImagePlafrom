//! DSU 镜像数据辅助算法

use crate::error::{CoreError, Result};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// 从 gzip 尾部读取原始镜像大小（ISIZE，小端 u32）
///
/// 参考 DSU-Sideloader-Plus 的做法：gzip 文件最后 4 字节小端即未压缩大小。
/// 注意：该值为原始大小 mod 2^32，超过 4GB 的镜像会回绕；大于 3GB 时应回退到完整解压测量。
pub fn gzip_original_size(path: &Path) -> Result<u64> {
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();
    if len < 18 {
        return Err(CoreError::format("gzip 文件过小，无法读取 ISIZE"));
    }
    // 验证 gzip magic
    f.seek(SeekFrom::Start(0))?;
    let mut magic = [0u8; 2];
    f.read_exact(&mut magic)?;
    if magic != [0x1F, 0x8B] {
        return Err(CoreError::format("不是 gzip 文件"));
    }
    f.seek(SeekFrom::End(-4))?;
    let mut buf = [0u8; 4];
    f.read_exact(&mut buf)?;
    Ok(u32::from_le_bytes(buf) as u64)
}

/// 校验镜像大小是否 512 字节对齐（DSU backing image 的硬要求）
pub fn check_alignment(size: u64) -> Result<()> {
    if size % 512 != 0 {
        return Err(CoreError::format(format!(
            "镜像大小 {} 不是 512 字节对齐（DSU 要求）", size
        )));
    }
    Ok(())
}
