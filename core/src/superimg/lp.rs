//! LP metadata 解析与动态分区提取（纯 Rust）

use crate::error::{CoreError, Result};
use crate::image::sparse::{is_sparse, unsparse_file};
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const LP_METADATA_GEOMETRY_MAGIC: u32 = 0x616C_4467;
const LP_METADATA_HEADER_MAGIC: u32 = 0x414C_5030;
const LP_PARTITION_RESERVED_BYTES: u64 = 4096;
const LP_METADATA_GEOMETRY_SIZE: u64 = 4096;
const LP_SECTOR_SIZE: u64 = 512;
const LP_TARGET_TYPE_LINEAR: u32 = 0;
const LP_TARGET_TYPE_ZERO: u32 = 1;
const MB: u64 = 1024 * 1024;

/// 逻辑分区的 extent（块设备区间）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LpExtent {
    pub num_sectors: u64,
    pub target_type: u32,
    pub target_data: u64,
    pub target_source: u32,
}

impl LpExtent {
    pub fn num_bytes(&self) -> u64 {
        self.num_sectors * LP_SECTOR_SIZE
    }
    pub fn file_offset(&self) -> u64 {
        self.target_data * LP_SECTOR_SIZE
    }
}

/// 动态分区
#[derive(Debug, Clone)]
pub struct LpPartition {
    pub name: String,
    pub extents: Vec<LpExtent>,
}

impl LpPartition {
    pub fn num_bytes(&self) -> u64 {
        self.extents.iter().map(|e| e.num_bytes()).sum()
    }
}

/// 解析出的 LP metadata
#[derive(Debug, Clone)]
pub struct LpMetadata {
    pub partitions: Vec<LpPartition>,
}

/// geometry 的候选位置：(offset, 前面的 reserved 字节数)
fn geometry_locations() -> [(u64, u64); 3] {
    [
        (0, 0),
        (
            LP_PARTITION_RESERVED_BYTES,
            LP_PARTITION_RESERVED_BYTES,
        ),
        (
            LP_PARTITION_RESERVED_BYTES + LP_METADATA_GEOMETRY_SIZE,
            LP_PARTITION_RESERVED_BYTES,
        ),
    ]
}

fn find_geometry(f: &mut File, file_size: u64) -> Result<Option<(u64, u32, u32)>> {
    for (offset, reserved) in geometry_locations() {
        if offset + 52 > file_size {
            continue;
        }
        f.seek(SeekFrom::Start(offset))?;
        let mut buf = [0u8; 52];
        f.read_exact(&mut buf)?;
        let magic = u32::from_le_bytes(buf[0..4].try_into().unwrap());
        if magic == LP_METADATA_GEOMETRY_MAGIC {
            // geometry 格式：<II32sIII = magic(0) major(4) uuid(8..40) max_size(40) slot_count(44) alignment(48)
            let max_size = u32::from_le_bytes(buf[40..44].try_into().unwrap());
            let slot_count = u32::from_le_bytes(buf[44..48].try_into().unwrap());
            return Ok(Some((reserved, max_size, slot_count)));
        }
    }
    Ok(None)
}

/// 读取并校验一个 metadata header（含 SHA256）
fn read_header(f: &mut File, offset: u64, max_size: u32) -> Result<Option<(Vec<u8>, u64)>> {
    f.seek(SeekFrom::Start(offset))?;
    let mut head = [0u8; 128];
    if f.read(&mut head)? < 128 {
        return Ok(None);
    }
    let magic = u32::from_le_bytes(head[0..4].try_into().unwrap());
    if magic != LP_METADATA_HEADER_MAGIC {
        return Ok(None);
    }
    let header_size = u32::from_le_bytes(head[8..12].try_into().unwrap()) as usize;
    if header_size < 128 || header_size as u64 > LP_METADATA_GEOMETRY_SIZE {
        return Ok(None);
    }
    f.seek(SeekFrom::Start(offset))?;
    let mut header = vec![0u8; header_size];
    f.read_exact(&mut header)?;

    // header checksum: [12..44] 置零后 sha256，与存储值比较
    let stored = header[12..44].to_vec();
    header[12..44].fill(0);
    if Sha256::digest(&header).as_slice() != stored.as_slice() {
        return Ok(None);
    }
    // tables checksum: [48..80] 与后续 tables 比较
    let tables_size = u32::from_le_bytes(head[44..48].try_into().unwrap()) as usize;
    if tables_size > max_size as usize - header_size {
        return Ok(None);
    }
    let mut tables = vec![0u8; tables_size];
    f.read_exact(&mut tables)?;
    if Sha256::digest(&tables).as_slice() != &head[48..80] {
        return Ok(None);
    }
    Ok(Some((head.to_vec(), offset + header_size as u64)))
}

/// 读取 LP metadata（尝试所有 slot，返回第一个有效的）
pub fn read_lp_metadata(path: &Path) -> Result<Option<LpMetadata>> {
    let mut f = File::open(path)?;
    let file_size = f.metadata()?.len();
    let (reserved, max_size, slot_count) = match find_geometry(&mut f, file_size)? {
        Some(x) => x,
        None => return Ok(None),
    };
    if max_size == 0 || slot_count == 0 {
        return Ok(None);
    }

    let metadata_start = reserved + 2 * LP_METADATA_GEOMETRY_SIZE;
    let mut found = None;
    for slot in 0..(2 * slot_count) {
        let hdr_offset = metadata_start + slot as u64 * max_size as u64;
        match read_header(&mut f, hdr_offset, max_size)? {
            Some(x) => {
                found = Some(x);
                break;
            }
            None => continue,
        }
    }
    let (head, tables_start) = match found {
        Some(x) => x,
        None => return Ok(None),
    };

    // HEADER_FORMAT = <IHHI32sI32s12I (128 bytes)
    // magic(0) major(4) minor(6) header_size(8) header_checksum(12..44)
    // tables_size(44) tables_checksum(48..80)，随后 12 个 u32 从偏移 80 起：
    //   I[0] part_offset(80), I[1] part_num(84), I[2] part_entry_size(88),
    //   I[3] ext_offset(92), I[4] ext_num(96), I[5] ext_entry_size(100)
    let part_offset = u32::from_le_bytes(head[80..84].try_into().unwrap()) as u64;
    let part_num = u32::from_le_bytes(head[84..88].try_into().unwrap()) as usize;
    let part_entry_size = u32::from_le_bytes(head[88..92].try_into().unwrap()) as usize;
    let ext_offset = u32::from_le_bytes(head[92..96].try_into().unwrap()) as u64;
    let ext_num = u32::from_le_bytes(head[96..100].try_into().unwrap()) as usize;
    let ext_entry_size = u32::from_le_bytes(head[100..104].try_into().unwrap()) as usize;

    // 读 extent 表
    let mut extents: Vec<LpExtent> = Vec::with_capacity(ext_num);
    for i in 0..ext_num {
        f.seek(SeekFrom::Start(tables_start + ext_offset + i as u64 * ext_entry_size as u64))?;
        let mut entry = [0u8; 24];
        f.read_exact(&mut entry)?;
        extents.push(LpExtent {
            num_sectors: u64::from_le_bytes(entry[0..8].try_into().unwrap()),
            target_type: u32::from_le_bytes(entry[8..12].try_into().unwrap()),
            target_data: u64::from_le_bytes(entry[12..20].try_into().unwrap()),
            target_source: u32::from_le_bytes(entry[20..24].try_into().unwrap()),
        });
    }

    // 读分区表
    let mut partitions: Vec<LpPartition> = Vec::with_capacity(part_num);
    for i in 0..part_num {
        f.seek(SeekFrom::Start(tables_start + part_offset + i as u64 * part_entry_size as u64))?;
        let mut entry = [0u8; 52];
        f.read_exact(&mut entry)?;
        let raw_name = &entry[0..36];
        let name = String::from_utf8_lossy(raw_name)
            .trim_end_matches('\0')
            .to_string();
        if name.is_empty() {
            continue;
        }
        let first_ext = u32::from_le_bytes(entry[36..40].try_into().unwrap()) as usize;
        let num_ext = u32::from_le_bytes(entry[40..44].try_into().unwrap()) as usize;
        if first_ext + num_ext > extents.len() {
            return Err(CoreError::format(format!(
                "分区 {} 的 extent 索引越界",
                name
            )));
        }
        partitions.push(LpPartition {
            name,
            extents: extents[first_ext..first_ext + num_ext].to_vec(),
        });
    }

    Ok(Some(LpMetadata { partitions }))
}

/// 拷贝单个分区到输出文件
fn copy_partition(f: &mut File, part: &LpPartition, output: &Path) -> Result<u64> {
    let mut out = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(output)?;
    let mut out_size = 0u64;
    for ext in &part.extents {
        match ext.target_type {
            LP_TARGET_TYPE_LINEAR => {
                if ext.target_source != 0 {
                    return Err(CoreError::unsupported(format!(
                        "分区 {} 引用了其他块设备 (target_source={})",
                        part.name, ext.target_source
                    )));
                }
                f.seek(SeekFrom::Start(ext.file_offset()))?;
                let mut left = ext.num_bytes();
                let mut buf = vec![0u8; MB as usize];
                while left > 0 {
                    let want = std::cmp::min(left, MB) as usize;
                    let n = f.read(&mut buf[..want])?;
                    if n == 0 {
                        return Err(CoreError::format(format!(
                            "分区 {} 的 extent 数据截断",
                            part.name
                        )));
                    }
                    out.write_all(&buf[..n])?;
                    left -= n as u64;
                    out_size += n as u64;
                }
            }
            LP_TARGET_TYPE_ZERO => {
                out.seek(SeekFrom::Current(ext.num_bytes() as i64))?;
                out_size += ext.num_bytes();
            }
            _ => {
                return Err(CoreError::unsupported(format!(
                    "不支持的 LP extent 类型 {}",
                    ext.target_type
                )));
            }
        }
    }
    out.set_len(out_size)?;
    Ok(out_size)
}

/// 解包 super.img（自动处理 sparse 格式）
///
/// - `super_path`: 输入 super.img（raw 或 sparse）
/// - `output_dir`: 输出目录，每个分区生成 `<name>.img`
/// - `targets`: 可选，只提取指定分区（如 system/vendor/product）
/// - 返回提取的分区文件路径列表
pub fn unpack_super(
    super_path: &Path,
    output_dir: &Path,
    targets: Option<&[String]>,
) -> Result<Vec<PathBuf>> {
    std::fs::create_dir_all(output_dir)?;

    // 处理 sparse super.img
    let mut active = super_path.to_path_buf();
    let temp_raw;
    if is_sparse(super_path)? {
        temp_raw = output_dir.join(".super_raw.tmp");
        unsparse_file(super_path, &temp_raw)?;
        active = temp_raw.clone();
    } else {
        temp_raw = PathBuf::new();
    }

    let result = (|| -> Result<Vec<PathBuf>> {
        let metadata = match read_lp_metadata(&active)? {
            Some(m) => m,
            None => {
                return Err(CoreError::format(
                    "super.img 中未找到有效的 LP metadata",
                ))
            }
        };

        let mut f = File::open(&active)?;
        let mut extracted = Vec::new();

        for part in &metadata.partitions {
            let base_name = part
                .name
                .strip_suffix("_a")
                .or_else(|| part.name.strip_suffix("_b"))
                .unwrap_or(&part.name);
            // 目标过滤
            if let Some(ts) = targets {
                let hit = ts.iter().any(|t| {
                    t.eq_ignore_ascii_case(&part.name) || t.eq_ignore_ascii_case(base_name)
                });
                if !hit {
                    continue;
                }
            }
            if part.num_bytes() == 0 {
                continue;
            }
            // 双 slot 时跳过 _b（与 mysticgsi 一致）
            if part.name.ends_with("_b") && part.num_bytes() > 0 {
                let slot_a = format!("{}_a", base_name);
                if metadata
                    .partitions
                    .iter()
                    .any(|p| p.name == slot_a && p.num_bytes() > 0)
                {
                    continue;
                }
            }

            let out_path = output_dir.join(format!("{}.img", part.name));
            let size = copy_partition(&mut f, part, &out_path)?;
            if size > 0 {
                extracted.push(out_path);
            }
        }
        Ok(extracted)
    })();

    // 清理临时文件
    if !temp_raw.as_os_str().is_empty() {
        let _ = std::fs::remove_file(&temp_raw);
    }
    result
}
