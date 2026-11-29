//! EROFS 只读文件系统（纯 Rust）
//!
//! 元数据解析参考 mysticgsi/tools/fs/labels.py 的 _Erofs。
//! 不调用任何外部工具（extract.erofs / fsck.erofs），全部自研。
//! 支持 flat_plain / flat_inline 布局、SELinux xattr、符号链接。

use crate::error::{CoreError, Result};
use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

const EROFS_SUPERBLOCK_OFFSET: u64 = 1024;
const EROFS_MAGIC: u32 = 0xE0F5_E1E2;
const EROFS_SLOT: u64 = 32;
const LAYOUT_FLAT_PLAIN: u16 = 0;
const LAYOUT_FLAT_INLINE: u16 = 2;
const XATTR_INDEX_SECURITY: u8 = 6;

#[inline] fn u16at(b: &[u8], o: usize) -> u16 { u16::from_le_bytes(b[o..o+2].try_into().unwrap()) }
#[inline] fn u32at(b: &[u8], o: usize) -> u32 { u32::from_le_bytes(b[o..o+4].try_into().unwrap()) }
#[inline] fn u64at(b: &[u8], o: usize) -> u64 { u64::from_le_bytes(b[o..o+8].try_into().unwrap()) }

#[derive(Debug, Clone)]
pub struct ErofsInode {
    pub nid: u16,
    pub pos: u64,
    pub mode: u16,
    pub layout: u16,
    pub inode_size: usize,
    pub size: u64,
    pub blkaddr: u32,
    pub xattr_size: usize,
    pub raw: Vec<u8>,
}

impl ErofsInode {
    pub fn is_dir(&self) -> bool { self.mode & 0xF000 == 0x4000 }
    pub fn is_file(&self) -> bool { self.mode & 0xF000 == 0x8000 }
    pub fn is_symlink(&self) -> bool { self.mode & 0xF000 == 0xA000 }
}

pub struct ErofsFs {
    file: File,
    block_size: u64,
    root_nid: u16,
    meta: u64,
    shared_xattrs: u64,
}

impl ErofsFs {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path)?;
        let sb = read_at(&mut file, EROFS_SUPERBLOCK_OFFSET, 128)?;
        if u32at(&sb, 0) != EROFS_MAGIC { return Err(CoreError::format("不是 EROFS 镜像")); }
        let incompat = u32at(&sb, 80);
        if incompat & 0x80 != 0 { return Err(CoreError::format("不支持的 EROFS 特性: 48bit")); }
        if incompat & 0x100 != 0 { return Err(CoreError::format("不支持的 EROFS 特性: metabox")); }
        if sb[90] != 0 { return Err(CoreError::format("不支持的 EROFS 目录块大小")); }
        let block_size = 1u64 << sb[12];
        let root_nid = u16at(&sb, 14);
        let meta_blkaddr = u32at(&sb, 40) as u64;
        let xattr_blkaddr = u32at(&sb, 44) as u64;
        Ok(ErofsFs {
            file,
            block_size,
            root_nid,
            meta: meta_blkaddr * block_size,
            shared_xattrs: xattr_blkaddr * block_size,
        })
    }

    fn read(&mut self, offset: u64, len: usize) -> Result<Vec<u8>> {
        read_at(&mut self.file, offset, len)
    }

    pub fn read_inode(&mut self, nid: u16) -> Result<ErofsInode> {
        let pos = self.meta + nid as u64 * EROFS_SLOT;
        let mut raw = self.read(pos, EROFS_SLOT as usize)?;
        let fmt = u16at(&raw, 0);
        let icount = u16at(&raw, 2);
        let mode = u16at(&raw, 4);
        let layout = (fmt >> 1) & 7;
        let (inode_size, size, blkaddr) = if fmt & 1 != 0 {
            raw = self.read(pos, 64)?;
            (64usize, u64at(&raw, 8), u32at(&raw, 16))
        } else {
            (32usize, u32at(&raw, 8) as u64, u32at(&raw, 16))
        };
        let xattr_size = if icount > 0 { 12 + (icount as usize - 1) * 4 } else { 0 };
        Ok(ErofsInode { nid, pos, mode, layout, inode_size, size, blkaddr, xattr_size, raw })
    }

    fn dir_data(&mut self, inode: &ErofsInode) -> Result<Vec<u8>> {
        let bs = self.block_size;
        match inode.layout {
            LAYOUT_FLAT_PLAIN => self.read(inode.blkaddr as u64 * bs, inode.size as usize),
            LAYOUT_FLAT_INLINE => {
                let blocks = inode.size.div_ceil(bs);
                let head = if blocks > 1 { (blocks - 1) * bs } else { 0 };
                let mut data = if head > 0 {
                    self.read(inode.blkaddr as u64 * bs, head as usize)?
                } else { Vec::new() };
                let tail = self.read(inode.pos + inode.inode_size as u64 + inode.xattr_size as u64, (inode.size - head) as usize)?;
                data.extend_from_slice(&tail);
                Ok(data)
            }
            _ => Err(CoreError::format(format!("不支持的 EROFS 目录布局 {}", inode.layout))),
        }
    }

    pub fn iter_dir(&mut self, inode: &ErofsInode) -> Result<Vec<(Vec<u8>, u16)>> {
        if !inode.is_dir() { return Err(CoreError::format("不是 EROFS 目录")); }
        let data = self.dir_data(inode)?;
        let mut out = Vec::new();
        for block in data.chunks(self.block_size as usize) {
            if block.len() < 12 { continue; }
            // EROFS dirent 布局 <QHBB> = 12 字节：nid(u64) + nameoff(u16) + filetype(u8) + reserved(u8)
            // 第一个 dirent 的 nameoff = 名字区起点 = dirent 数量 * 12，据此反推 count
            let first_nameoff = u16at(block, 8) as usize;
            let count = first_nameoff / 12;
            if count == 0 || count * 12 > block.len() { continue; }
            let mut offsets = Vec::with_capacity(count + 1);
            for i in 0..count {
                offsets.push(u16at(block, i * 12 + 8) as usize);
            }
            offsets.push(block.len());
            for i in 0..count {
                let nid = u64at(block, i * 12) as u16;
                let start = offsets[i];
                let end = offsets[i + 1];
                if start >= end || end > block.len() { continue; }
                let name = block[start..end].split(|&b| b == 0).next().unwrap_or(&[]);
                if name != b"." && name != b".." && !name.is_empty() {
                    out.push((name.to_vec(), nid));
                }
            }
        }
        Ok(out)
    }

    /// 读取普通文件数据（flat_plain / flat_inline）
    pub fn file_data(&mut self, inode: &ErofsInode) -> Result<Vec<u8>> {
        match inode.layout {
            LAYOUT_FLAT_PLAIN => self.read(inode.blkaddr as u64 * self.block_size, inode.size as usize),
            LAYOUT_FLAT_INLINE => {
                // 内联数据紧跟在 inode + xattr 之后（可能跨块，前面块在 blkaddr）
                let bs = self.block_size;
                let blocks = inode.size.div_ceil(bs);
                let head = if blocks > 1 { (blocks - 1) * bs } else { 0 };
                let mut data = if head > 0 {
                    self.read(inode.blkaddr as u64 * bs, head as usize)?
                } else { Vec::new() };
                let tail = self.read(
                    inode.pos + inode.inode_size as u64 + inode.xattr_size as u64,
                    (inode.size - head) as usize,
                )?;
                data.extend_from_slice(&tail);
                Ok(data)
            }
            _ => Err(CoreError::unsupported(format!("不支持的 EROFS 文件布局 {}", inode.layout))),
        }
    }

    pub fn selinux_label(&mut self, inode: &ErofsInode) -> Result<Option<String>> {
        if inode.xattr_size == 0 { return Ok(None); }
        let area = self.read(inode.pos + inode.inode_size as u64, inode.xattr_size)?;
        if area.len() < 5 { return Ok(None); }
        let shared_count = area[4] as usize;
        let mut entries: Vec<(u8, Vec<u8>, Vec<u8>)> = Vec::new();
        for i in 0..shared_count {
            let xattr_id = u32at(&area, 12 + i * 4);
            let pos = self.shared_xattrs + xattr_id as u64 * 4;
            let head = self.read(pos, 4)?;
            let name_len = head[0] as usize;
            let value_size = u16at(&head, 2) as usize;
            let raw = self.read(pos, 4 + name_len + value_size)?;
            let (idx, name, val, _) = parse_xattr(&raw, 0)?;
            entries.push((idx, name, val));
        }
        let mut pos = 12 + shared_count * 4;
        while pos + 4 <= area.len() {
            let (index, name, value, len) = parse_xattr(&area, pos)?;
            if len == 0 { break; }
            entries.push((index, name, value));
            pos += len;
        }
        for (index, name, value) in entries {
            if index == XATTR_INDEX_SECURITY && name == b"selinux" {
                let end = value.iter().position(|&b| b == 0).unwrap_or(value.len());
                return Ok(Some(String::from_utf8_lossy(&value[..end]).into_owned()));
            }
        }
        Ok(None)
    }
}

fn parse_xattr(buf: &[u8], pos: usize) -> Result<(u8, Vec<u8>, Vec<u8>, usize)> {
    if pos + 4 > buf.len() { return Err(CoreError::format("EROFS xattr 项截断")); }
    let name_len = buf[pos] as usize;
    let index = buf[pos + 1];
    let value_size = u16at(buf, pos + 2) as usize;
    let name_end = pos + 4 + name_len;
    let value_end = name_end + value_size;
    if value_end > buf.len() { return Err(CoreError::format("EROFS xattr 项损坏")); }
    let len = (4 + name_len + value_size + 3) & !3;
    Ok((index, buf[pos+4..name_end].to_vec(), buf[name_end..value_end].to_vec(), len))
}

fn read_at(file: &mut File, offset: u64, len: usize) -> Result<Vec<u8>> {
    file.seek(SeekFrom::Start(offset))?;
    let mut buf = vec![0u8; len];
    file.read_exact(&mut buf).map_err(|_| CoreError::format("EROFS 镜像截断"))?;
    Ok(buf)
}

/// 提取 EROFS 镜像到目录
pub fn extract_erofs(image: &Path, output_dir: &Path) -> Result<usize> {
    let mut fs = ErofsFs::open(image)?;
    let root_nid = fs.root_nid;
    let root = fs.read_inode(root_nid)?;
    if !root.is_dir() { return Err(CoreError::format("EROFS root 不是目录")); }
    std::fs::create_dir_all(output_dir)?;
    let mut visited: HashSet<u16> = HashSet::new();
    visited.insert(root_nid);
    let mut pending = vec![(root_nid, output_dir.to_path_buf())];
    let mut count = 0usize;
    while let Some((dir_nid, dest)) = pending.pop() {
        let dir = fs.read_inode(dir_nid)?;
        let entries = fs.iter_dir(&dir)?;
        for (name_bytes, nid) in entries {
            let name = String::from_utf8_lossy(&name_bytes).into_owned();
            if name.contains('/') || name.contains('\0') { continue; }
            let inode = match fs.read_inode(nid) { Ok(i) => i, Err(_) => continue };
            let path = dest.join(&name);
            if inode.is_dir() {
                if !visited.insert(nid) { continue; }
                if std::fs::create_dir(&path).is_err() { continue; }
                pending.push((nid, path));
            } else if inode.is_file() {
                if let Ok(data) = fs.file_data(&inode) {
                    if OpenOptions::new().write(true).create(true).truncate(true)
                        .open(&path).and_then(|mut f| f.write_all(&data)).is_ok() { count += 1; }
                }
            } else if inode.is_symlink() {
                if let Ok(data) = fs.file_data(&inode) {
                    if symlink(PathBuf::from(String::from_utf8_lossy(&data).into_owned()), &path).is_ok() { count += 1; }
                }
            }
        }
    }
    Ok(count)
}
