//! sdat2img：transfer.list + new.dat → raw img；以及 brotli 解压

use crate::error::{CoreError, Result};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

const BLOCK_SIZE: u64 = 4096;

/// 块区间 [begin, end)（单位：块）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockRange {
    pub begin: u64,
    pub end: u64,
}

/// transfer 命令
#[derive(Debug, Clone)]
pub enum TransferCommand {
    New(Vec<BlockRange>),
    Zero(Vec<BlockRange>),
    Erase(Vec<BlockRange>),
    /// 未知命令（如 move/diff，用于差分 OTA），保留但不执行
    Other(String, Vec<BlockRange>),
}

/// 解析后的 transfer.list
#[derive(Debug, Clone)]
pub struct TransferList {
    pub version: u32,
    pub total_blocks: u64,
    pub commands: Vec<TransferCommand>,
}

/// 解析 rangeset：`N,b0,e0,b1,e1,...`
fn parse_rangeset(s: &str) -> Result<Vec<BlockRange>> {
    let parts: Vec<&str> = s.split(',').collect();
    if parts.is_empty() {
        return Err(CoreError::format("空的 rangeset"));
    }
    let n: usize = parts[0]
        .parse()
        .map_err(|_| CoreError::format(format!("无效的 rangeset 数量: {}", parts[0])))?;
    if parts.len() != n * 2 + 1 {
        return Err(CoreError::format(format!(
            "rangeset 数量不匹配: 声明 {} 对，实际 {} 个值",
            n,
            parts.len() - 1
        )));
    }
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let begin: u64 = parts[1 + i * 2]
            .parse()
            .map_err(|_| CoreError::format("无效的 rangeset begin"))?;
        let end: u64 = parts[2 + i * 2]
            .parse()
            .map_err(|_| CoreError::format("无效的 rangeset end"))?;
        out.push(BlockRange { begin, end });
    }
    Ok(out)
}

/// 解析 transfer.list 文本
pub fn parse_transfer_list(text: &str) -> Result<TransferList> {
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let version: u32 = lines
        .next()
        .ok_or_else(|| CoreError::format("transfer.list 为空"))?
        .trim()
        .parse()
        .map_err(|_| CoreError::format("transfer.list 第一行的版本号无效"))?;
    let total_blocks: u64 = lines
        .next()
        .ok_or_else(|| CoreError::format("transfer.list 缺少总块数"))?
        .trim()
        .parse()
        .map_err(|_| CoreError::format("transfer.list 的总块数无效"))?;
    if version >= 2 {
        // 第 3、4 行：stash 数量、最大 stash 块数（解包不需要）
        lines.next();
        lines.next();
    }

    let mut commands = Vec::new();
    for line in lines {
        let line = line.trim();
        // 纯数字行跳过
        if line.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false)
            && !line.contains(' ')
        {
            continue;
        }
        let mut sp = line.splitn(2, ' ');
        let cmd = sp.next().unwrap_or("");
        let ranges = match sp.next() {
            Some(r) => parse_rangeset(r)?,
            None => continue,
        };
        let command = match cmd {
            "new" => TransferCommand::New(ranges),
            "zero" => TransferCommand::Zero(ranges),
            "erase" => TransferCommand::Erase(ranges),
            _ => TransferCommand::Other(cmd.to_string(), ranges),
        };
        commands.push(command);
    }

    Ok(TransferList {
        version,
        total_blocks,
        commands,
    })
}

/// sdat2img：用 transfer.list + new.dat 还原 raw img
///
/// - `transfer_path`: `<name>.transfer.list`
/// - `data_path`: `<name>.new.dat`
/// - `output_path`: 输出的 `.img`
pub fn sdat2img(transfer_path: &Path, data_path: &Path, output_path: &Path) -> Result<u64> {
    let text = std::fs::read_to_string(transfer_path)?;
    let list = parse_transfer_list(&text)?;

    let mut data_file = File::open(data_path)?;
    let mut out = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(output_path)?;

    let mut max_end_block = 0u64;

    for cmd in &list.commands {
        match cmd {
            TransferCommand::New(ranges) => {
                for r in ranges {
                    let block_count = r.end.saturating_sub(r.begin);
                    out.seek(SeekFrom::Start(r.begin * BLOCK_SIZE))?;
                    // 逐块从 new.dat 顺序读取（参考 sdat2img 的实现）
                    let mut buf = vec![0u8; BLOCK_SIZE as usize];
                    for _ in 0..block_count {
                        let n = data_file.read(&mut buf)?;
                        if n == 0 {
                            return Err(CoreError::format("new.dat 数据不足，无法填满 new 区间"));
                        }
                        out.write_all(&buf[..n])?;
                    }
                    max_end_block = max_end_block.max(r.end);
                }
            }
            TransferCommand::Zero(ranges) => {
                for r in ranges {
                    let len = r.end.saturating_sub(r.begin) * BLOCK_SIZE;
                    out.seek(SeekFrom::Start(r.begin * BLOCK_SIZE))?;
                    write_zeros(&mut out, len)?;
                    max_end_block = max_end_block.max(r.end);
                }
            }
            TransferCommand::Erase(ranges) => {
                // erase 语义为丢弃块（留洞），seek 即可；由最终 set_len 固化
                for r in ranges {
                    max_end_block = max_end_block.max(r.end);
                }
            }
            TransferCommand::Other(name, ranges) => {
                return Err(CoreError::unsupported(format!(
                    "transfer.list 含差分命令 '{}'（{} 个区间），sdat2img 仅处理全量 new/zero/erase",
                    name,
                    ranges.len()
                )));
            }
        }
    }

    let total_size = list.total_blocks.max(max_end_block) * BLOCK_SIZE;
    if out.metadata()?.len() < total_size {
        out.set_len(total_size)?;
    }
    Ok(total_size)
}

fn write_zeros<W: Write>(w: &mut W, size: u64) -> Result<()> {
    let buf = vec![0u8; 1024 * 1024];
    let mut left = size;
    while left > 0 {
        let n = std::cmp::min(left, buf.len() as u64) as usize;
        w.write_all(&buf[..n])?;
        left -= n as u64;
    }
    Ok(())
}

/// 用 brotli 解压 `.br` 文件（流式）
pub fn decompress_br(compressed: &Path, output: &Path) -> Result<u64> {
    let input = File::open(compressed)?;
    let mut out = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(output)?;
    let mut reader = brotli::Decompressor::new(input, 4096);
    let mut buf = vec![0u8; 1024 * 1024];
    let mut total = 0u64;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        total += n as u64;
    }
    Ok(total)
}

/// 一步到位：`.new.dat.br`（或 `.dat.br`）→ 解压 + sdat2img → `.img`
///
/// 自动推导 transfer.list 路径：
///   输入 `system.new.dat.br` → 查找 `system.transfer.list`
pub fn unpack_br_to_img(
    br_path: &Path,
    transfer_path: &Path,
    output_path: &Path,
) -> Result<u64> {
    // 临时文件存解压后的 dat
    let tmp = output_path.with_extension("dat.tmp");
    decompress_br(br_path, &tmp)?;
    let size = sdat2img(transfer_path, &tmp, output_path)?;
    let _ = std::fs::remove_file(&tmp);
    Ok(size)
}
