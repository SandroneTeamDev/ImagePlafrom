//! ext2/3/4 只读文件系统（纯 Rust）
//!
//! 移植自 mysticgsi/tools/fs/ext4/filesystem.py。支持 extents / 64bit / inline_data /
//! flex_bg / meta_bg / 符号链接 / SELinux label，逐文件容错提取。

use crate::error::{CoreError, Result};
use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

const SUPERBLOCK_OFFSET: u64 = 1024;
const SUPERBLOCK_MAGIC: u16 = 0xEF53;
const ROOT_INODE: u32 = 2;

const COMPAT_SPARSE_SUPER2: u32 = 0x200;
const INCOMPAT_FILETYPE: u32 = 0x2;
const INCOMPAT_META_BG: u32 = 0x10;
const INCOMPAT_64BIT: u32 = 0x80;
const INCOMPAT_SUPPORTED: u32 = INCOMPAT_FILETYPE
    | 0x4    // recover
    | INCOMPAT_META_BG
    | 0x40   // extents
    | INCOMPAT_64BIT
    | 0x100  // mmp
    | 0x200  // flex_bg
    | 0x400  // ea_inode
    | 0x2000 // csum_seed
    | 0x4000 // largedir
    | 0x8000 // inline_data
    | 0x20000; // casefold
const EXTENTS_FL: u32 = 0x8_0000;
const INLINE_DATA_FL: u32 = 0x1000_0000;
const EXTENT_MAGIC: u16 = 0xF30A;
const EXTENT_MAX_DEPTH: u16 = 5;
const EXTENT_UNINIT_BASE: u16 = 32768;
const XATTR_MAGIC: u32 = 0xEA02_0000;
const XATTR_INDEX_SECURITY: u8 = 6;
const XATTR_INDEX_SYSTEM: u8 = 7;

/// 解析后的 inode
#[derive(Debug, Clone)]
pub struct Inode {
    pub number: u32,
    pub mode: u16,
    pub flags: u32,
    pub size: u64,
    pub uid: u32,
    pub gid: u32,
    pub atime_ns: i128,
    pub mtime_ns: i128,
    pub file_acl: u64,
    pub extra_isize: u16,
    pub i_block: [u8; 60],
    pub raw: Vec<u8>,
}

impl Inode {
    pub fn is_dir(&self) -> bool { (self.mode & 0xF000) == 0x4000 }
    pub fn is_file(&self) -> bool { (self.mode & 0xF000) == 0x8000 }
    pub fn is_symlink(&self) -> bool { (self.mode & 0xF000) == 0xA000 }
}

#[derive(Debug, Clone, Copy)]
struct DataRange {
    file_offset: u64,
    image_offset: u64,
    length: u64,
}

/// ext4 文件系统（只读）
pub struct Ext4Fs {
    file: File,
    block_size: u64,
    inodes_count: u32,
    first_data_block: u32,
    blocks_per_group: u32,
    inodes_per_group: u32,
    inode_size: usize,
    group_count: u64,
    compat: u32,
    incompat: u32,
    ro_compat: u32,
    desc_size: usize,
    first_meta_bg: u32,
    backup_bgs: (u32, u32),
    inode_tables: HashMap<u32, u64>,
}

impl Ext4Fs {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path)?;
        let mut sb = [0u8; 1024];
        file.seek(SeekFrom::Start(SUPERBLOCK_OFFSET))?;
        file.read_exact(&mut sb)?;
        let magic = u16::from_le_bytes(sb[0x38..0x3A].try_into().unwrap());
        if magic != SUPERBLOCK_MAGIC {
            return Err(CoreError::format("不是 ext2/3/4 文件系统"));
        }

        let inodes_count = u32::from_le_bytes(sb[0..4].try_into().unwrap());
        let blocks_lo = u32::from_le_bytes(sb[4..8].try_into().unwrap());
        let first_data_block = u32::from_le_bytes(sb[20..24].try_into().unwrap());
        let log_block_size = u32::from_le_bytes(sb[24..28].try_into().unwrap());
        if log_block_size > 6 {
            return Err(CoreError::format("无效的 ext4 block size"));
        }
        let block_size = 1024u64 << log_block_size;
        let blocks_per_group = u32::from_le_bytes(sb[32..36].try_into().unwrap());
        let inodes_per_group = u32::from_le_bytes(sb[40..44].try_into().unwrap());
        if blocks_per_group == 0 || inodes_per_group == 0 {
            return Err(CoreError::format("无效的 ext4 几何参数"));
        }

        let rev_level = u32::from_le_bytes(sb[0x4C..0x50].try_into().unwrap());
        let (inode_size, compat, incompat, ro_compat) = if rev_level >= 1 {
            (
                u16::from_le_bytes(sb[0x58..0x5A].try_into().unwrap()) as usize,
                u32::from_le_bytes(sb[0x5C..0x60].try_into().unwrap()),
                u32::from_le_bytes(sb[0x60..0x64].try_into().unwrap()),
                u32::from_le_bytes(sb[0x64..0x68].try_into().unwrap()),
            )
        } else {
            (128, 0, 0, 0)
        };
        if inode_size < 128 || inode_size > block_size as usize || !inode_size.is_power_of_two() {
            return Err(CoreError::format("无效的 ext4 inode size"));
        }
        let unknown = incompat & !INCOMPAT_SUPPORTED;
        if unknown != 0 {
            return Err(CoreError::format(format!(
                "不支持的 ext4 incompat 特性: 0x{:X}", unknown
            )));
        }
        if ro_compat & 0x200 != 0 {
            return Err(CoreError::format("不支持的 ext4 特性: bigalloc"));
        }

        let mut desc_size = 32usize;
        if incompat & INCOMPAT_64BIT != 0 {
            desc_size = u16::from_le_bytes(sb[0xFE..0x100].try_into().unwrap()) as usize;
            if desc_size < 32 || desc_size > block_size as usize || !desc_size.is_power_of_two() {
                return Err(CoreError::format("无效的 ext4 描述符大小"));
            }
        }
        let first_meta_bg = u32::from_le_bytes(sb[0x104..0x108].try_into().unwrap());
        let blocks_hi = if incompat & INCOMPAT_64BIT != 0 {
            u32::from_le_bytes(sb[0x150..0x154].try_into().unwrap())
        } else {
            0
        };
        let blocks_count = blocks_lo as u64 | (blocks_hi as u64) << 32;
        let backup_bgs = (
            u32::from_le_bytes(sb[0x24C..0x250].try_into().unwrap()),
            u32::from_le_bytes(sb[0x250..0x254].try_into().unwrap()),
        );
        let group_count = (blocks_count - first_data_block as u64 + blocks_per_group as u64 - 1)
            / blocks_per_group as u64;

        Ok(Ext4Fs {
            file,
            block_size,
            inodes_count,
            first_data_block,
            blocks_per_group,
            inodes_per_group,
            inode_size,
            group_count,
            compat,
            incompat,
            ro_compat,
            desc_size,
            first_meta_bg,
            backup_bgs,
            inode_tables: HashMap::new(),
        })
    }

    fn read_at(&mut self, offset: u64, len: usize) -> Result<Vec<u8>> {
        self.file.seek(SeekFrom::Start(offset))?;
        let mut buf = vec![0u8; len];
        self.file.read_exact(&mut buf).map_err(|_| {
            CoreError::format(format!("镜像截断：无法在 {} 读取 {} 字节", offset, len))
        })?;
        Ok(buf)
    }

    fn read_block(&mut self, block: u64) -> Result<Vec<u8>> {
        self.read_at(block * self.block_size, self.block_size as usize)
    }

    fn has_super(&self, group: u32) -> bool {
        if group == 0 { return true; }
        if self.compat & COMPAT_SPARSE_SUPER2 != 0 {
            return group == self.backup_bgs.0 || group == self.backup_bgs.1;
        }
        if self.ro_compat & 0x1 == 0 || group == 1 { return true; }
        for base in [3u32, 5, 7] {
            let mut n = base;
            while n < group { n *= base; }
            if n == group { return true; }
        }
        false
    }

    fn inode_table(&mut self, group: u32) -> Result<u64> {
        if let Some(t) = self.inode_tables.get(&group) { return Ok(*t); }
        let per_block = self.block_size as usize / self.desc_size;
        let (meta_group, index) = ((group as usize) / per_block, (group as usize) % per_block);
        let block = if self.incompat & INCOMPAT_META_BG != 0 && meta_group >= self.first_meta_bg as usize {
            let first = meta_group * per_block;
            first as u64 * self.blocks_per_group as u64 + self.first_data_block as u64
                + self.has_super(first as u32) as u64
        } else {
            self.first_data_block as u64 + 1 + meta_group as u64
        };
        let desc = self.read_at(block * self.block_size + index as u64 * self.desc_size as u64, self.desc_size)?;
        let mut table = u32::from_le_bytes(desc[8..12].try_into().unwrap()) as u64;
        if self.desc_size >= 64 {
            table |= (u32::from_le_bytes(desc[0x28..0x2C].try_into().unwrap()) as u64) << 32;
        }
        self.inode_tables.insert(group, table);
        Ok(table)
    }

    pub fn read_inode(&mut self, number: u32) -> Result<Inode> {
        if number == 0 || number > self.inodes_count {
            return Err(CoreError::format("inode 号越界"));
        }
        let group = (number - 1) / self.inodes_per_group;
        let index = (number - 1) % self.inodes_per_group;
        if group as u64 >= self.group_count {
            return Err(CoreError::format("inode 号越界"));
        }
        let table = self.inode_table(group)?;
        let offset = table * self.block_size + index as u64 * self.inode_size as u64;
        let raw = self.read_at(offset, self.inode_size)?;
        Ok(parse_inode(number, &raw))
    }

    fn extent_runs(&mut self, node: &[u8], expected_depth: Option<u16>, out: &mut Vec<(u64, u64, u64, bool)>) -> Result<()> {
        let magic = u16::from_le_bytes(node[0..2].try_into().unwrap());
        let entries = u16::from_le_bytes(node[2..4].try_into().unwrap());
        let depth = u16::from_le_bytes(node[6..8].try_into().unwrap());
        if magic != EXTENT_MAGIC { return Err(CoreError::format("extent header magic 错误")); }
        if depth > EXTENT_MAX_DEPTH || expected_depth.map(|d| d != depth).unwrap_or(false) {
            return Err(CoreError::format("extent 树深度非法"));
        }
        if 12 + entries as usize * 12 > node.len() { return Err(CoreError::format("extent 项数越界")); }
        for i in 0..entries as usize {
            let off = 12 + i * 12;
            if depth == 0 {
                let logical = u32::from_le_bytes(node[off..off+4].try_into().unwrap()) as u64;
                let length = u16::from_le_bytes(node[off+4..off+6].try_into().unwrap());
                let start_hi = u16::from_le_bytes(node[off+6..off+8].try_into().unwrap()) as u64;
                let start_lo = u32::from_le_bytes(node[off+8..off+12].try_into().unwrap()) as u64;
                let initialized = length <= EXTENT_UNINIT_BASE;
                let count = if initialized { length as u64 } else { (length - EXTENT_UNINIT_BASE) as u64 };
                out.push((logical, (start_hi << 32) | start_lo, count, initialized));
            } else {
                let leaf_lo = u32::from_le_bytes(node[off..off+4].try_into().unwrap()) as u64;
                let leaf_hi = u16::from_le_bytes(node[off+4..off+6].try_into().unwrap()) as u64;
                let child = self.read_block((leaf_hi << 32) | leaf_lo)?;
                self.extent_runs(&child, Some(depth - 1), out)?;
            }
        }
        Ok(())
    }

    fn data_ranges(&mut self, inode: &Inode) -> Result<Vec<DataRange>> {
        let size = inode.size;
        let bs = self.block_size;
        let nblocks = size.div_ceil(bs);
        let mut runs: Vec<(u64, u64, u64, bool)> = Vec::new();
        if inode.flags & EXTENTS_FL != 0 {
            self.extent_runs(&inode.i_block, None, &mut runs)?;
        } else {
            // 传统 block map（间接块）
            let mut pointers = [0u32; 15];
            for i in 0..15 {
                pointers[i] = u32::from_le_bytes(inode.i_block[i*4..i*4+4].try_into().unwrap());
            }
            pointer_runs(&pointers[..12], 0, nblocks, &mut runs);
            let per_block = bs / 4;
            let mut logical = 12u64;
            for (level, pointer) in pointers[12..].iter().enumerate() {
                if logical >= nblocks { break; }
                if *pointer != 0 {
                    self.indirect_runs(*pointer as u64, level + 1, logical, nblocks, &mut runs)?;
                }
                logical += per_block.pow((level + 1) as u32);
            }
        }
        let mut out = Vec::new();
        for (logical, physical, count, initialized) in runs {
            if !initialized || logical >= nblocks { continue; }
            let count = count.min(nblocks - logical);
            let offset = logical * bs;
            let len = (count * bs).min(size.saturating_sub(offset));
            if len > 0 { out.push(DataRange { file_offset: offset, image_offset: physical * bs, length: len }); }
        }
        Ok(out)
    }

    fn indirect_runs(&mut self, block: u64, level: usize, start_logical: u64, nblocks: u64, out: &mut Vec<(u64, u64, u64, bool)>) -> Result<()> {
        let raw = self.read_block(block)?;
        let per_block = self.block_size / 4;
        let mut logical = start_logical;
        if level == 1 {
            let mut i = 0usize;
            while i < per_block as usize && logical < nblocks {
                let p = u32::from_le_bytes(raw[i*4..i*4+4].try_into().unwrap()) as u64;
                if p != 0 { out.push((logical, p, 1, true)); }
                logical += 1; i += 1;
            }
            return Ok(());
        }
        let span = per_block.pow((level - 1) as u32);
        let mut i = 0usize;
        while i < per_block as usize && logical < nblocks {
            let p = u32::from_le_bytes(raw[i*4..i*4+4].try_into().unwrap()) as u64;
            if p != 0 { self.indirect_runs(p, level - 1, logical, nblocks, out)?; }
            logical += span; i += 1;
        }
        Ok(())
    }

    fn find_xattr(buf: &[u8], mut pos: usize, base: usize, index: u8, name: &[u8]) -> Option<Vec<u8>> {
        while pos + 16 <= buf.len() {
            let name_len = buf[pos] as usize;
            let e_index = buf[pos + 1];
            let value_offs = u16::from_le_bytes(buf[pos+2..pos+4].try_into().unwrap()) as usize;
            let value_inum = u32::from_le_bytes(buf[pos+4..pos+8].try_into().unwrap());
            let value_size = u32::from_le_bytes(buf[pos+8..pos+12].try_into().unwrap()) as usize;
            if name_len == 0 && e_index == 0 && value_offs == 0 && value_inum == 0 { break; }
            if e_index == index && buf.get(pos+16..pos+16+name_len) == Some(name) {
                if value_inum != 0 { return None; } // EA inode 不支持
                let start = base + value_offs;
                let end = start + value_size;
                if end > buf.len() { return None; }
                return Some(buf[start..end].to_vec());
            }
            pos += (16 + name_len + 3) & !3;
        }
        None
    }

    fn ibody_xattr(&self, inode: &Inode, index: u8, name: &[u8]) -> Option<Vec<u8>> {
        let start = 128 + inode.extra_isize as usize;
        let raw = &inode.raw;
        if start + 4 > raw.len() { return None; }
        if u32::from_le_bytes(raw[start..start+4].try_into().unwrap()) != XATTR_MAGIC { return None; }
        Self::find_xattr(raw, start + 4, start + 4, index, name)
    }

    /// 读取 inode 的 SELinux label（不含结尾 NUL）
    pub fn selinux_label(&mut self, inode: &Inode) -> Result<Option<String>> {
        let mut value = self.ibody_xattr(inode, XATTR_INDEX_SECURITY, b"selinux");
        if value.is_none() && inode.file_acl != 0 {
            let block = self.read_block(inode.file_acl)?;
            if u32::from_le_bytes(block[0..4].try_into().unwrap()) == XATTR_MAGIC {
                value = Self::find_xattr(&block, 32, 0, XATTR_INDEX_SECURITY, b"selinux");
            }
        }
        Ok(value.map(|v| {
            let end = v.iter().position(|&b| b == 0).unwrap_or(v.len());
            String::from_utf8_lossy(&v[..end]).into_owned()
        }))
    }

    fn inline_data(&self, inode: &Inode) -> Vec<u8> {
        let mut data = inode.i_block.to_vec();
        if let Some(v) = self.ibody_xattr(inode, XATTR_INDEX_SYSTEM, b"data") {
            data.extend_from_slice(&v);
        }
        data.truncate(inode.size as usize);
        data
    }

    fn parse_dirents(&self, buf: &[u8]) -> Result<Vec<(Vec<u8>, u32)>> {
        let mut out = Vec::new();
        let mut pos = 0usize;
        while pos + 8 <= buf.len() {
            let number = u32::from_le_bytes(buf[pos..pos+4].try_into().unwrap());
            let mut rec_len = u16::from_le_bytes(buf[pos+4..pos+6].try_into().unwrap()) as usize;
            let mut name_len = buf[pos+6] as usize;
            if self.block_size >= 65536 {
                let high = buf[pos+7] as usize;
                if rec_len == 0 || rec_len == 65535 { rec_len = 65536; }
                else { rec_len = (rec_len & 0xFFFC) | (high << 16); }
            }
            if self.incompat & INCOMPAT_FILETYPE != 0 {
                // filetype 特性：name_len 高 8 位存文件类型，只用低 8 位作为名字长度
                name_len &= 0xFF;
            } else {
                name_len |= (buf[pos+7] as usize) << 8;
            }
            if rec_len < 8 || rec_len % 4 != 0 || pos + rec_len > buf.len() {
                return Err(CoreError::format("目录项 rec_len 非法"));
            }
            if number != 0 {
                if name_len + 8 > rec_len { return Err(CoreError::format("目录项 name_len 非法")); }
                let name = buf[pos+8..pos+8+name_len].to_vec();
                if name != b"." && name != b".." { out.push((name, number)); }
            }
            pos += rec_len;
        }
        Ok(out)
    }

    pub fn iter_dir(&mut self, inode: &Inode) -> Result<Vec<(Vec<u8>, u32)>> {
        if !inode.is_dir() { return Err(CoreError::format("不是目录 inode")); }
        let mut out = Vec::new();
        if inode.flags & INLINE_DATA_FL != 0 {
            out.extend(self.parse_dirents(&inode.i_block[4..])?);
            let system = self.ibody_xattr(inode, XATTR_INDEX_SYSTEM, b"data").unwrap_or_default();
            out.extend(self.parse_dirents(&system)?);
            return Ok(out);
        }
        let ranges = self.data_ranges(inode)?;
        for r in ranges {
            for off in (0..r.length).step_by(self.block_size as usize) {
                let block = self.read_at(r.image_offset + off, self.block_size as usize)?;
                out.extend(self.parse_dirents(&block)?);
            }
        }
        Ok(out)
    }

    pub fn read_link(&mut self, inode: &Inode) -> Result<Vec<u8>> {
        if inode.flags & INLINE_DATA_FL != 0 { return Ok(self.inline_data(inode)); }
        if inode.size < 60 {
            return Ok(inode.i_block[..inode.size as usize].to_vec());
        }
        if inode.size > self.block_size { return Err(CoreError::format("符号链接目标过长")); }
        let mut target = vec![0u8; inode.size as usize];
        for r in self.data_ranges(inode)? {
            let data = self.read_at(r.image_offset, r.length as usize)?;
            target[r.file_offset as usize..(r.file_offset + r.length) as usize].copy_from_slice(&data);
        }
        Ok(target)
    }

    /// 流式写出普通文件内容
    pub fn write_file(&mut self, inode: &Inode, output: &Path) -> Result<()> {
        let mut out = OpenOptions::new().write(true).create(true).truncate(true).open(output)?;
        if inode.flags & INLINE_DATA_FL != 0 {
            out.write_all(&self.inline_data(inode))?;
        } else {
            for r in self.data_ranges(inode)? {
                out.seek(SeekFrom::Start(r.file_offset))?;
                self.file.seek(SeekFrom::Start(r.image_offset))?;
                let mut left = r.length;
                let mut buf = vec![0u8; 1024 * 1024];
                while left > 0 {
                    let want = std::cmp::min(left, buf.len() as u64) as usize;
                    let n = self.file.read(&mut buf[..want])?;
                    if n == 0 { return Err(CoreError::format("文件数据截断")); }
                    out.write_all(&buf[..n])?;
                    left -= n as u64;
                }
            }
        }
        out.set_len(inode.size)?;
        Ok(())
    }
}

fn parse_inode(number: u32, raw: &[u8]) -> Inode {
    let mode = u16::from_le_bytes(raw[0..2].try_into().unwrap());
    let uid_lo = u16::from_le_bytes(raw[2..4].try_into().unwrap());
    let size_lo = u32::from_le_bytes(raw[4..8].try_into().unwrap());
    let atime = i32::from_le_bytes(raw[8..12].try_into().unwrap());
    let mtime = i32::from_le_bytes(raw[12..16].try_into().unwrap());
    let gid_lo = u16::from_le_bytes(raw[16..18].try_into().unwrap());
    let flags = u32::from_le_bytes(raw[32..36].try_into().unwrap());
    let mut i_block = [0u8; 60];
    i_block.copy_from_slice(&raw[0x28..0x64]);
    let file_acl_lo = u32::from_le_bytes(raw[0x68..0x6C].try_into().unwrap()) as u64;
    let size_hi = u32::from_le_bytes(raw[0x6C..0x70].try_into().unwrap()) as u64;
    let file_acl_hi = u16::from_le_bytes(raw[0x76..0x78].try_into().unwrap()) as u64;
    let uid_hi = u16::from_le_bytes(raw[0x78..0x7A].try_into().unwrap()) as u32;
    let gid_hi = u16::from_le_bytes(raw[0x7A..0x7C].try_into().unwrap()) as u32;
    let extra_isize = if raw.len() > 0x82 {
        u16::from_le_bytes(raw[0x80..0x82].try_into().unwrap())
    } else { 0 };
    let mtime_extra = if raw.len() >= 0x8C && extra_isize >= 0x8C - 128 {
        u32::from_le_bytes(raw[0x88..0x8C].try_into().unwrap())
    } else { 0 };
    let atime_extra = if raw.len() >= 0x90 && extra_isize >= 0x90 - 128 {
        u32::from_le_bytes(raw[0x8C..0x90].try_into().unwrap())
    } else { 0 };
    Inode {
        number, mode, flags,
        size: size_lo as u64 | size_hi << 32,
        uid: uid_lo as u32 | uid_hi << 16,
        gid: gid_lo as u32 | gid_hi << 16,
        atime_ns: decode_time(atime, atime_extra),
        mtime_ns: decode_time(mtime, mtime_extra),
        file_acl: file_acl_lo | file_acl_hi << 32,
        extra_isize, i_block, raw: raw.to_vec(),
    }
}

fn decode_time(seconds: i32, extra: u32) -> i128 {
    ((seconds as i64) + ((extra & 3) as i64) << 32) as i128 * 1_000_000_000 + (extra >> 2) as i128
}

fn pointer_runs(pointers: &[u32], mut logical: u64, nblocks: u64, out: &mut Vec<(u64, u64, u64, bool)>) {
    let (mut rs, mut rp, mut rl) = (0u64, 0u64, 0u64);
    for &p in pointers {
        if logical >= nblocks { break; }
        let p = p as u64;
        if rl > 0 && p == rp + rl { rl += 1; }
        else {
            if rl > 0 { out.push((rs, rp, rl, true)); }
            rs = logical; rp = p; rl = 1;
            if p == 0 { rl = 0; }
        }
        logical += 1;
    }
    if rl > 0 { out.push((rs, rp, rl, true)); }
}

/// 将 ext4 镜像完整提取到目录
pub fn extract_ext4(image: &Path, output_dir: &Path) -> Result<usize> {
    let mut fs = Ext4Fs::open(image)?;
    let root = fs.read_inode(ROOT_INODE)?;
    if !root.is_dir() { return Err(CoreError::format("root inode 不是目录")); }
    std::fs::create_dir_all(output_dir)?;

    let mut visited: HashSet<u32> = HashSet::new();
    visited.insert(ROOT_INODE);
    let mut pending = vec![(root.number, output_dir.to_path_buf())];
    let mut count = 0usize;

    while let Some((dir_inode_num, dest)) = pending.pop() {
        let dir_inode = fs.read_inode(dir_inode_num)?;
        let entries = fs.iter_dir(&dir_inode)?;
        for (name_bytes, number) in entries {
            let name = String::from_utf8_lossy(&name_bytes).into_owned();
            if name.contains('/') || name.contains('\0') { continue; }
            let inode = match fs.read_inode(number) { Ok(i) => i, Err(_) => continue };
            let path = dest.join(&name);
            if inode.is_dir() {
                if !visited.insert(number) { continue; }
                if std::fs::create_dir(&path).is_err() { continue; }
                pending.push((number, path));
            } else if inode.is_file() {
                if fs.write_file(&inode, &path).is_ok() { count += 1; }
            } else if inode.is_symlink() {
                if let Ok(target) = fs.read_link(&inode) {
                    if symlink(PathBuf::from(String::from_utf8_lossy(&target).into_owned()), &path).is_ok() {
                        count += 1;
                    }
                }
            }
        }
    }
    Ok(count)
}
