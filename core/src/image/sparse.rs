//! Android sparse image 解包/打包
//!
//! 纯 Rust 实现，参考 mysticgsi/tools/extractor/formats/sparse.py。
//! sparse 格式：28 字节文件头 + 12 字节 chunk 头 + 数据，magic 0xED26FF3A。

use crate::error::{CoreError, Result};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

pub const SPARSE_HEADER_MAGIC: u32 = 0xED26FF3A;
pub const SPARSE_HEADER_SIZE: usize = 28;
pub const CHUNK_HEADER_SIZE: usize = 12;
pub const CHUNK_TYPE_RAW: u16 = 0xCAC1;
pub const CHUNK_TYPE_FILL: u16 = 0xCAC2;
pub const CHUNK_TYPE_DONT_CARE: u16 = 0xCAC3;
pub const CHUNK_TYPE_CRC32: u16 = 0xCAC4;
const BUFFER_SIZE: usize = 1024 * 1024;

/// 判断文件是否 sparse 格式
pub fn is_sparse(path: &Path) -> Result<bool> {
    let mut f = File::open(path)?;
    let mut buf = [0u8; 4];
    f.read_exact(&mut buf)?;
    Ok(u32::from_le_bytes(buf) == SPARSE_HEADER_MAGIC)
}

/// sparse 文件头（解析后）
#[derive(Debug, Clone, Copy)]
struct SparseHeader {
    #[allow(dead_code)]
    major_version: u16,
    #[allow(dead_code)]
    minor_version: u16,
    file_hdr_sz: u16,
    chunk_hdr_sz: u16,
    blk_sz: u32,
    total_blks: u32,
    total_chunks: u32,
}

fn parse_header(buf: &[u8; SPARSE_HEADER_SIZE]) -> Result<SparseHeader> {
    let magic = u32::from_le_bytes(buf[0..4].try_into().unwrap());
    if magic != SPARSE_HEADER_MAGIC {
        return Err(CoreError::format("非 sparse 文件：magic 不匹配"));
    }
    let major = u16::from_le_bytes(buf[4..6].try_into().unwrap());
    let minor = u16::from_le_bytes(buf[6..8].try_into().unwrap());
    let file_hdr_sz = u16::from_le_bytes(buf[8..10].try_into().unwrap());
    let chunk_hdr_sz = u16::from_le_bytes(buf[10..12].try_into().unwrap());
    let blk_sz = u32::from_le_bytes(buf[12..16].try_into().unwrap());
    let total_blks = u32::from_le_bytes(buf[16..20].try_into().unwrap());
    let total_chunks = u32::from_le_bytes(buf[20..24].try_into().unwrap());

    if major != 1
        || file_hdr_sz < SPARSE_HEADER_SIZE as u16
        || chunk_hdr_sz < CHUNK_HEADER_SIZE as u16
        || blk_sz == 0
        || blk_sz % 4 != 0
    {
        return Err(CoreError::format("无效的 sparse 文件头"));
    }

    Ok(SparseHeader {
        major_version: major,
        minor_version: minor,
        file_hdr_sz,
        chunk_hdr_sz,
        blk_sz,
        total_blks,
        total_chunks,
    })
}

/// 将 sparse 镜像展开为 raw 镜像（流式，避免整文件载入内存）
pub fn unsparse_file(input: &Path, output: &Path) -> Result<u64> {
    let mut in_f = File::open(input)?;
    let mut header_buf = [0u8; SPARSE_HEADER_SIZE];
    let header_n = in_f.read(&mut header_buf)?; // 允许短读（小文件直通）

    // 非 sparse：直接复制
    if header_n < SPARSE_HEADER_SIZE
        || u32::from_le_bytes(header_buf[0..4].try_into().unwrap()) != SPARSE_HEADER_MAGIC
    {
        let mut out_f = File::create(output)?;
        in_f.seek(SeekFrom::Start(0))?;
        let mut buf = vec![0u8; BUFFER_SIZE];
        let mut total = 0u64;
        loop {
            let n = in_f.read(&mut buf)?;
            if n == 0 { break; }
            out_f.write_all(&buf[..n])?;
            total += n as u64;
        }
        return Ok(total);
    }

    let header = parse_header(&header_buf)?;
    let mut out_f = File::create(output)?;

    // 跳过扩展文件头
    if header.file_hdr_sz > SPARSE_HEADER_SIZE as u16 {
        in_f.seek(SeekFrom::Current((header.file_hdr_sz as usize - SPARSE_HEADER_SIZE) as i64))?;
    }

    let mut written_blocks: u32 = 0;
    let mut chunk_buf = [0u8; CHUNK_HEADER_SIZE];

    for _ in 0..header.total_chunks {
        in_f.read_exact(&mut chunk_buf)?;
        let chunk_type = u16::from_le_bytes(chunk_buf[0..2].try_into().unwrap());
        let chunk_sz = u32::from_le_bytes(chunk_buf[4..8].try_into().unwrap());
        let total_sz = u32::from_le_bytes(chunk_buf[8..12].try_into().unwrap());
        if total_sz < header.chunk_hdr_sz as u32 {
            return Err(CoreError::format("无效的 sparse chunk 大小"));
        }
        // 跳过扩展 chunk 头
        if header.chunk_hdr_sz > CHUNK_HEADER_SIZE as u16 {
            in_f.seek(SeekFrom::Current((header.chunk_hdr_sz as usize - CHUNK_HEADER_SIZE) as i64))?;
        }

        let data_bytes = chunk_sz as u64 * header.blk_sz as u64;
        match chunk_type {
            CHUNK_TYPE_RAW => {
                if total_sz as usize - header.chunk_hdr_sz as usize != data_bytes as usize {
                    return Err(CoreError::format("无效的 sparse RAW chunk 大小"));
                }
                copy_n(&mut in_f, &mut out_f, data_bytes)?;
            }
            CHUNK_TYPE_FILL => {
                if total_sz as usize - header.chunk_hdr_sz as usize != 4 {
                    return Err(CoreError::format("无效的 sparse FILL chunk 大小"));
                }
                let mut pattern = [0u8; 4];
                in_f.read_exact(&mut pattern)?;
                fill_n(&mut out_f, &pattern, data_bytes)?;
            }
            CHUNK_TYPE_DONT_CARE => {
                if total_sz != header.chunk_hdr_sz as u32 {
                    return Err(CoreError::format("无效的 sparse DONTCARE chunk 大小"));
                }
                out_f.seek(SeekFrom::Current(data_bytes as i64))?;
            }
            CHUNK_TYPE_CRC32 => {
                if chunk_sz != 0 || total_sz as usize - header.chunk_hdr_sz as usize != 4 {
                    return Err(CoreError::format("无效的 sparse CRC32 chunk 大小"));
                }
                let mut discard = [0u8; 4];
                in_f.read_exact(&mut discard)?;
            }
            _ => return Err(CoreError::format(format!("未知 sparse chunk 类型: 0x{:X}", chunk_type))),
        }
        written_blocks = written_blocks.saturating_add(chunk_sz);
    }

    if written_blocks != header.total_blks {
        return Err(CoreError::format("sparse block 数量与文件头不匹配"));
    }
    let total_size = header.blk_sz as u64 * header.total_blks as u64;
    // seek 产生的"洞"需要用 set_len 固化为文件长度（否则 DONTCARE 尾部会丢失）
    if out_f.metadata()?.len() < total_size {
        out_f.set_len(total_size)?;
    }
    Ok(total_size)
}

fn copy_n<R: Read, W: Write>(src: &mut R, dst: &mut W, size: u64) -> Result<()> {
    let mut buf = vec![0u8; BUFFER_SIZE];
    let mut left = size;
    while left > 0 {
        let want = std::cmp::min(left, BUFFER_SIZE as u64) as usize;
        let n = src.read(&mut buf[..want])?;
        if n == 0 {
            return Err(CoreError::format("sparse RAW chunk 数据截断"));
        }
        dst.write_all(&buf[..n])?;
        left -= n as u64;
    }
    Ok(())
}

fn fill_n<W: Write>(dst: &mut W, pattern: &[u8; 4], size: u64) -> Result<()> {
    let mut block = vec![0u8; BUFFER_SIZE];
    for chunk in block.chunks_mut(4) {
        chunk.copy_from_slice(pattern);
    }
    let mut left = size;
    while left > 0 {
        let want = std::cmp::min(left, BUFFER_SIZE as u64) as usize;
        dst.write_all(&block[..want])?;
        left -= want as u64;
    }
    Ok(())
}

/// 将 raw 镜像打包为 sparse 镜像（纯 Rust）
///
/// 采用贪心分块策略：
/// - 连续全零块 → DONTCARE chunk（最省空间）
/// - 连续"同一 4 字节填充"块 → FILL chunk
/// - 其余 → RAW chunk
/// `block_size` 通常为 4096。
pub fn sparse_file(raw_path: &Path, sparse_path: &Path, block_size: u32) -> Result<u64> {
    if block_size == 0 || block_size % 4 != 0 {
        return Err(CoreError::format("block_size 必须为正且 4 字节对齐"));
    }
    let mut src = File::open(raw_path)?;
    let file_size = src.metadata()?.len();
    let total_blocks = if file_size == 0 { 0 } else { file_size.div_ceil(block_size as u64) as u32 };
    let mut out = File::create(sparse_path)?;

    // 先写占位文件头，最后回填总块数和 chunk 数
    let mut header = [0u8; SPARSE_HEADER_SIZE];
    header[0..4].copy_from_slice(&SPARSE_HEADER_MAGIC.to_le_bytes());
    header[4..6].copy_from_slice(&1u16.to_le_bytes()); // major
    header[6..8].copy_from_slice(&0u16.to_le_bytes()); // minor
    header[8..10].copy_from_slice(&(SPARSE_HEADER_SIZE as u16).to_le_bytes());
    header[10..12].copy_from_slice(&(CHUNK_HEADER_SIZE as u16).to_le_bytes());
    header[12..16].copy_from_slice(&block_size.to_le_bytes());
    out.write_all(&header)?;

    // 逐块读入
    let mut blocks: Vec<Vec<u8>> = Vec::with_capacity(total_blocks as usize);
    for _ in 0..total_blocks {
        let mut block = vec![0u8; block_size as usize];
        let n = src.read(&mut block)?;
        if n < block.len() { block[n..].fill(0); } // 尾部补零
        blocks.push(block);
    }

    let mut chunk_count = 0u32;
    let mut i = 0usize;
    while i < blocks.len() {
        // 检测全零块游程 → DONTCARE
        if blocks[i].iter().all(|&b| b == 0) {
            let mut j = i + 1;
            while j < blocks.len() && blocks[j].iter().all(|&b| b == 0) { j += 1; }
            write_chunk_header(&mut out, CHUNK_TYPE_DONT_CARE, (j - i) as u32, CHUNK_HEADER_SIZE as u32)?;
            i = j;
            chunk_count += 1;
            continue;
        }
        // 检测填充块游程（每 4 字节相同）→ FILL
        let pattern = [blocks[i][0], blocks[i][1], blocks[i][2], blocks[i][3]];
        let is_fill = blocks[i].chunks_exact(4).all(|c| c == pattern);
        if is_fill {
            let mut j = i + 1;
            while j < blocks.len() {
                let p = [blocks[j][0], blocks[j][1], blocks[j][2], blocks[j][3]];
                if p != pattern || !blocks[j].chunks_exact(4).all(|c| c == pattern) { break; }
                j += 1;
            }
            write_chunk_header(&mut out, CHUNK_TYPE_FILL, (j - i) as u32, (CHUNK_HEADER_SIZE + 4) as u32)?;
            out.write_all(&pattern)?;
            i = j;
            chunk_count += 1;
            continue;
        }
        // 其余 → RAW（合并连续的非零非填充块，减少 chunk 数）
        let mut j = i + 1;
        while j < blocks.len() {
            let b = &blocks[j];
            if b.iter().all(|&x| x == 0) { break; }
            let p = [b[0], b[1], b[2], b[3]];
            if b.chunks_exact(4).all(|c| c == p) { break; }
            j += 1;
        }
        write_chunk_header(&mut out, CHUNK_TYPE_RAW, (j - i) as u32, CHUNK_HEADER_SIZE as u32 + (j - i) as u32 * block_size)?;
        for b in &blocks[i..j] { out.write_all(b)?; }
        i = j;
        chunk_count += 1;
    }

    // 回填文件头中的 total_blks 和 total_chunks
    out.seek(SeekFrom::Start(16))?;
    out.write_all(&total_blocks.to_le_bytes())?;
    out.write_all(&chunk_count.to_le_bytes())?;

    Ok(sparse_path.metadata()?.len())
}

fn write_chunk_header(out: &mut File, chunk_type: u16, chunk_sz: u32, total_sz: u32) -> Result<()> {
    let mut h = [0u8; CHUNK_HEADER_SIZE];
    h[0..2].copy_from_slice(&chunk_type.to_le_bytes());
    h[4..8].copy_from_slice(&chunk_sz.to_le_bytes());
    h[8..12].copy_from_slice(&total_sz.to_le_bytes());
    out.write_all(&h)?;
    Ok(())
}
