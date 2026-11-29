//! OTA payload.bin 解析器
//!
//! 纯 Rust 实现，参考 payload-dumper/dumper.py 与 update_metadata.proto。
//! 格式：CrAU 头 + protobuf manifest + 签名 + 操作数据块。

use crate::error::{CoreError, Result};
use crate::image::proto::{get_bytes, get_messages, get_varint, parse_fields, FieldValue};
use crate::image::bsdiff::bspatch;
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

const PAYLOAD_MAGIC: &[u8; 4] = b"CrAU";

// InstallOperation.Type
const OP_REPLACE: u64 = 0;
const OP_REPLACE_BZ: u64 = 1;
const OP_SOURCE_COPY: u64 = 4;
const OP_SOURCE_BSDIFF: u64 = 5;
const OP_ZERO: u64 = 6;
const OP_DISCARD: u64 = 7;
const OP_REPLACE_XZ: u64 = 8;
const OP_BROTLI_BSDIFF: u64 = 10;
const OP_ZSTD: u64 = 14;

/// Extent（块区间）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Extent {
    pub start_block: u64,
    pub num_blocks: u64,
}

/// InstallOperation
#[derive(Debug, Clone)]
pub struct InstallOperation {
    pub op_type: u64,
    pub data_offset: u64,
    pub data_length: u64,
    pub src_extents: Vec<Extent>,
    pub dst_extents: Vec<Extent>,
    pub data_sha256: Vec<u8>,
}

/// 分区信息
#[derive(Debug, Clone)]
pub struct PartitionInfo {
    pub name: String,
    pub size: u64,
    pub hash: Vec<u8>,
    pub operations: Vec<InstallOperation>,
}

/// 解析后的 payload manifest
#[derive(Debug, Clone)]
pub struct PayloadManifest {
    pub block_size: u32,
    pub partitions: Vec<PartitionInfo>,
    /// manifest 结束后的数据区偏移（相对文件起始）
    pub data_offset: u64,
}

/// 解析 payload.bin 的 manifest（不提取分区）
pub fn parse_manifest(path: &Path) -> Result<PayloadManifest> {
    let mut f = File::open(path)?;
    let mut head = [0u8; 24];
    f.read_exact(&mut head)?;
    if &head[0..4] != PAYLOAD_MAGIC {
        return Err(CoreError::format("不是 OTA payload 文件（magic 非 CrAU）"));
    }
    let version = u64::from_be_bytes(head[4..12].try_into().unwrap());
    if version != 2 {
        return Err(CoreError::format(format!("不支持的 payload 版本: {}", version)));
    }
    let manifest_size = u64::from_be_bytes(head[12..20].try_into().unwrap()) as usize;
    let signature_size = if version > 1 {
        u32::from_be_bytes(head[20..24].try_into().unwrap()) as usize
    } else {
        0
    };

    let mut manifest_bytes = vec![0u8; manifest_size];
    f.read_exact(&mut manifest_bytes)?;
    f.seek(SeekFrom::Current(signature_size as i64))?;
    let data_offset = 24u64 + manifest_size as u64 + signature_size as u64;

    let manifest_fields = parse_fields(&manifest_bytes)?;
    let block_size = get_varint(&manifest_fields, 2).unwrap_or(4096) as u32;
    if block_size == 0 {
        return Err(CoreError::format("payload block_size 为 0"));
    }

    // PartitionUpdate 在 DeltaArchiveManifest 中是 field 3
    let partition_msgs = get_messages(&manifest_fields, 3)?;
    let mut partitions = Vec::new();
    for pm in partition_msgs {
        let name = get_bytes(&pm, 1)
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        let new_info = get_messages(&pm, 7)?;
        let size = new_info.first().and_then(|m| get_varint(m, 1)).unwrap_or(0);
        let hash = new_info.first().and_then(|m| get_bytes(m, 2)).unwrap_or(&[]).to_vec();

        let op_msgs = get_messages(&pm, 8)?;
        let mut operations = Vec::new();
        for om in op_msgs {
            let op_type = get_varint(&om, 1).unwrap_or(0);
            let data_offset = get_varint(&om, 2).unwrap_or(0);
            let data_length = get_varint(&om, 3).unwrap_or(0);
            let data_sha256 = get_bytes(&om, 12).unwrap_or(&[]).to_vec();
            let src_extents = parse_extents(&get_messages(&om, 4)?)?;
            let dst_extents = parse_extents(&get_messages(&om, 6)?)?;
            operations.push(InstallOperation {
                op_type,
                data_offset,
                data_length,
                src_extents,
                dst_extents,
                data_sha256,
            });
        }
        partitions.push(PartitionInfo {
            name,
            size,
            hash,
            operations,
        });
    }

    Ok(PayloadManifest {
        block_size,
        partitions,
        data_offset,
    })
}

fn parse_extents(msgs: &[Vec<(u32, FieldValue)>]) -> Result<Vec<Extent>> {
    let mut out = Vec::new();
    for m in msgs {
        out.push(Extent {
            start_block: get_varint(m, 1).unwrap_or(0),
            num_blocks: get_varint(m, 2).unwrap_or(0),
        });
    }
    Ok(out)
}

/// 列出分区信息（名称/大小/hash）
pub fn list_partitions(path: &Path) -> Result<Vec<PartitionInfo>> {
    let m = parse_manifest(path)?;
    Ok(m.partitions)
}

/// 提取单个分区为 raw 镜像
///
/// 参考 dumper.py 的 do_op/data_for_op：按 dst_extents 偏移写入，ZERO 写零，
/// REPLACE 直接写数据，REPLACE_XZ/BZ 解压后写。增量 OTA 的 BSDIFF 类操作暂不支持（明确报错）。
pub fn extract_partition(
    payload_path: &Path,
    manifest: &PayloadManifest,
    partition: &PartitionInfo,
    output: &Path,
) -> Result<()> {
    let mut in_f = File::open(payload_path)?;
    let mut out_f = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(output)?;
    let bs = manifest.block_size as u64;

    for op in &partition.operations {
        let data_abs = manifest.data_offset + op.data_offset;
        match op.op_type {
            OP_REPLACE | OP_REPLACE_XZ | OP_REPLACE_BZ | OP_ZSTD => {
                in_f.seek(SeekFrom::Start(data_abs))?;
                let mut data = vec![0u8; op.data_length as usize];
                in_f.read_exact(&mut data)?;

                if !op.data_sha256.is_empty() {
                    let digest = Sha256::digest(&data);
                    if digest.as_slice() != op.data_sha256.as_slice() {
                        return Err(CoreError::checksum("payload 操作数据 sha256 校验失败"));
                    }
                }

                // 全部使用纯 Rust 解压，无 C 库绑定、无外部进程
                let data = match op.op_type {
                    OP_REPLACE_XZ => {
                        let mut out = Vec::new();
                        lzma_rs::xz_decompress(&mut &data[..], &mut out)
                            .map_err(|e| CoreError::compression(format!("XZ 解压失败: {}", e)))?;
                        out
                    }
                    OP_REPLACE_BZ => {
                        let mut dec = bzip2_rs::DecoderReader::new(&data[..]);
                        let mut out = Vec::new();
                        dec.read_to_end(&mut out)
                            .map_err(|e| CoreError::compression(format!("BZip2 解压失败: {}", e)))?;
                        out
                    }
                    OP_ZSTD => {
                        let mut dec = ruzstd::StreamingDecoder::new(&data[..])
                            .map_err(|e| CoreError::compression(format!("ZSTD 初始化失败: {}", e)))?;
                        let mut out = Vec::new();
                        dec.read_to_end(&mut out)
                            .map_err(|e| CoreError::compression(format!("ZSTD 解压失败: {}", e)))?;
                        out
                    }
                    _ => data,
                };

                if op.dst_extents.len() != 1 {
                    return Err(CoreError::format("REPLACE 类操作应只有一个 dst_extent"));
                }
                let e = &op.dst_extents[0];
                let expected = e.num_blocks * bs;
                if data.len() as u64 != expected {
                    return Err(CoreError::format(format!(
                        "解压后数据长度 {} 与 extent 期望 {} 不符",
                        data.len(), expected
                    )));
                }
                out_f.seek(SeekFrom::Start(e.start_block * bs))?;
                out_f.write_all(&data)?;
            }
            OP_ZERO => {
                for e in &op.dst_extents {
                    let len = e.num_blocks * bs;
                    out_f.seek(SeekFrom::Start(e.start_block * bs))?;
                    write_zeros(&mut out_f, len)?;
                }
            }
            OP_DISCARD => { /* 稀疏文件语义：留洞即可，无需写 */ }
            OP_SOURCE_COPY | OP_SOURCE_BSDIFF | OP_BROTLI_BSDIFF => {
                return Err(CoreError::unsupported(
                    "增量 OTA（SOURCE_COPY / BSDIFF 类操作）暂不支持；请用全量 OTA payload"
                ));
            }
            _ => {
                return Err(CoreError::unsupported(format!("不支持的 payload 操作类型: {}", op.op_type)));
            }
        }
    }

    // 按 manifest 声明的大小截断/补齐
    if partition.size > 0 {
        out_f.set_len(partition.size)?;
    }
    Ok(())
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


/// 增量 OTA 提取：用旧分区镜像作为源，应用 SOURCE_COPY / BSDIFF 操作
///
/// - `old_image`: 当前设备上的旧分区镜像（raw img）
/// - 其他参数同 extract_partition
pub fn extract_partition_diff(
    payload_path: &Path,
    manifest: &PayloadManifest,
    partition: &PartitionInfo,
    old_image: &Path,
    output: &Path,
) -> Result<()> {
    let mut in_f = File::open(payload_path)?;
    let mut old_f = File::open(old_image)?;
    let mut out_f = OpenOptions::new().write(true).create(true).truncate(true).open(output)?;
    let bs = manifest.block_size as u64;

    for op in &partition.operations {
        let data_abs = manifest.data_offset + op.data_offset;
        match op.op_type {
            // 全量操作：复用与 extract_partition 相同的逻辑
            OP_REPLACE | OP_REPLACE_XZ | OP_REPLACE_BZ | OP_ZSTD => {
                in_f.seek(SeekFrom::Start(data_abs))?;
                let mut data = vec![0u8; op.data_length as usize];
                in_f.read_exact(&mut data)?;
                let data = match op.op_type {
                    OP_REPLACE_XZ => {
                        let mut out = Vec::new();
                        lzma_rs::xz_decompress(&mut &data[..], &mut out)
                            .map_err(|e| CoreError::compression(format!("XZ 解压失败: {}", e)))?;
                        out
                    }
                    OP_REPLACE_BZ => {
                        let mut dec = bzip2_rs::DecoderReader::new(&data[..]);
                        let mut out = Vec::new();
                        dec.read_to_end(&mut out).map_err(|e| CoreError::compression(format!("BZip2 解压失败: {}", e)))?;
                        out
                    }
                    OP_ZSTD => {
                        let mut dec = ruzstd::StreamingDecoder::new(&data[..])
                            .map_err(|e| CoreError::compression(format!("ZSTD 初始化失败: {}", e)))?;
                        let mut out = Vec::new();
                        dec.read_to_end(&mut out).map_err(|e| CoreError::compression(format!("ZSTD 解压失败: {}", e)))?;
                        out
                    }
                    _ => data,
                };
                if op.dst_extents.len() != 1 {
                    return Err(CoreError::format("REPLACE 类操作应只有一个 dst_extent"));
                }
                let e = &op.dst_extents[0];
                out_f.seek(SeekFrom::Start(e.start_block * bs))?;
                out_f.write_all(&data)?;
            }
            // SOURCE_COPY: 从旧镜像 src_extents 复制
            OP_SOURCE_COPY => {
                for e in &op.src_extents {
                    old_f.seek(SeekFrom::Start(e.start_block * bs))?;
                    let mut buf = vec![0u8; (e.num_blocks * bs) as usize];
                    old_f.read_exact(&mut buf)?;
                    let d = &op.dst_extents[0];
                    out_f.seek(SeekFrom::Start(d.start_block * bs))?;
                    out_f.write_all(&buf)?;
                }
            }
            // SOURCE_BSDIFF / BROTLI_BSDIFF: 旧数据 + patch → 新数据
            OP_SOURCE_BSDIFF | OP_BROTLI_BSDIFF => {
                // 读 patch 数据
                in_f.seek(SeekFrom::Start(data_abs))?;
                let mut patch_data = vec![0u8; op.data_length as usize];
                in_f.read_exact(&mut patch_data)?;
                // BROTLI_BSDIFF: patch 外层 brotli 压缩，先解压
                let patch_data = if op.op_type == OP_BROTLI_BSDIFF {
                    let mut out = Vec::new();
                    brotli::Decompressor::new(&patch_data[..], 4096)
                        .read_to_end(&mut out)
                        .map_err(|e| CoreError::compression(format!("BSDIFF brotli 解压失败: {}", e)))?;
                    out
                } else { patch_data };

                // 收集旧数据（按 src_extents 顺序拼接）
                let mut old_data = Vec::new();
                for e in &op.src_extents {
                    old_f.seek(SeekFrom::Start(e.start_block * bs))?;
                    let mut buf = vec![0u8; (e.num_blocks * bs) as usize];
                    old_f.read_exact(&mut buf)?;
                    old_data.extend_from_slice(&buf);
                }
                // 应用 bspatch
                let new_data = bspatch(&old_data, &patch_data)?;
                // 按 dst_extents 写出
                let mut pos = 0usize;
                for e in &op.dst_extents {
                    let len = (e.num_blocks * bs) as usize;
                    if pos + len > new_data.len() {
                        return Err(CoreError::format("bspatch 结果不足 dst_extents"));
                    }
                    out_f.seek(SeekFrom::Start(e.start_block * bs))?;
                    out_f.write_all(&new_data[pos..pos+len])?;
                    pos += len;
                }
            }
            OP_ZERO => {
                for e in &op.dst_extents {
                    let len = e.num_blocks * bs;
                    out_f.seek(SeekFrom::Start(e.start_block * bs))?;
                    write_zeros(&mut out_f, len)?;
                }
            }
            OP_DISCARD => {}
            _ => return Err(CoreError::unsupported(format!("不支持的 payload 操作类型: {}", op.op_type))),
        }
    }
    if partition.size > 0 {
        out_f.set_len(partition.size)?;
    }
    Ok(())
}
