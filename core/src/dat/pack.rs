//! img2sdat：raw img → transfer.list + new.dat，以及 brotli 压缩
//!
//! 采用"全量 new"策略（version 4）：把整个镜像按块写进 new.dat，
//! transfer.list 只有一条 `new` 命令覆盖所有块。这是最通用、无需源镜像的打包方式，
//! 与 TIK 的 img2sdat 在无源镜像（blockimgdiff 全 new）时的输出等价。

use crate::error::{CoreError, Result};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;

const BLOCK_SIZE: u64 = 4096;
const TRANSFER_VERSION: u32 = 4;

/// 将 raw img 打包为 dat 格式
///
/// - `input_img`: 输入 raw 镜像
/// - `transfer_path`: 输出 `<name>.transfer.list`
/// - `data_path`: 输出 `<name>.new.dat`
/// - 返回块数
pub fn img2sdat(input_img: &Path, transfer_path: &Path, data_path: &Path) -> Result<u64> {
    let mut input = File::open(input_img)?;
    let file_size = input.metadata()?.len();

    // 文件不足一个块时补零到整块（sdat 格式按 4096 块对齐）
    let total_blocks = if file_size == 0 {
        0
    } else {
        file_size.div_ceil(BLOCK_SIZE)
    };

    let mut out = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(data_path)?;

    // 逐块复制，尾部补零
    let mut buf = vec![0u8; BLOCK_SIZE as usize];
    for _ in 0..total_blocks {
        let mut filled = 0usize;
        while filled < buf.len() {
            let n = input.read(&mut buf[filled..])?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        // buf 其余部分保持 0（尾部补零）
        out.write_all(&buf)?;
        buf.fill(0);
    }

    // 生成 transfer.list
    // 格式：version / total_blocks / stash_slots / max_stash / "new rangeset"
    let rangeset = if total_blocks == 0 {
        "0".to_string()
    } else {
        // 单区间 [0, total_blocks)
        format!("1,0,{}", total_blocks)
    };
    let content = format!(
        "{}\n{}\n0\n0\nnew {}\n",
        TRANSFER_VERSION, total_blocks, rangeset
    );
    std::fs::write(transfer_path, content)?;

    Ok(total_blocks)
}

/// 用 brotli 压缩文件（quality 由参数指定，1-11）
pub fn compress_br(input: &Path, output: &Path, quality: u32) -> Result<u64> {
    if quality < 1 || quality > 11 {
        return Err(CoreError::format("brotli quality 必须在 1-11 之间"));
    }
    let data = std::fs::read(input)?;
    let mut compressed = Vec::with_capacity(data.len() / 2);
    {
        let mut writer = brotli::CompressorWriter::new(
            &mut compressed,
            4096,
            quality,
            22, // lgwin
        );
        writer
            .write_all(&data)
            .map_err(|e| CoreError::compression(format!("brotli 压缩失败: {}", e)))?;
    }
    std::fs::write(output, &compressed)?;
    Ok(compressed.len() as u64)
}

/// 一步到位：raw img → transfer.list + new.dat + new.dat.br
///
/// 返回 (块数, 压缩后字节数)
pub fn pack_img_to_br(
    input_img: &Path,
    transfer_path: &Path,
    data_path: &Path,
    br_path: &Path,
    quality: u32,
) -> Result<(u64, u64)> {
    let blocks = img2sdat(input_img, transfer_path, data_path)?;
    let compressed = compress_br(data_path, br_path, quality)?;
    Ok((blocks, compressed))
}
