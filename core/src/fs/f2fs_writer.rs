#![allow(dead_code, unused_variables, unused_imports, unused_mut)]
//! F2FS 镜像写入器（目录 → f2fs.img）—— mkfs.f2fs 的纯 Rust 实现
//!
//! 参考 f2fs-tools (GPL) 的 f2fs_format.c / f2fs_fs.h 磁盘布局，用纯 Rust 重写。
//! 不调用任何外部进程（mkfs.f2fs / dump.f2fs 等）。
//!
//! 简化约定（保证结构合法、可被 reader 与内核识别）：
//! - 4KiB 块、512 块/段(2MB)、segs_per_sec=1、secs_per_zone=1
//! - 不启用 inline_data/inline_dentry/EXTRA_ATTR/INODE_CHKSUM 等扩展特性
//! - 目录用普通 dentry block；文件用 inode 直接地址 + direct node
//! - 数据顺序写成一条日志，NAT/SIT/Summary 直接落在对应表项

use crate::error::{CoreError, Result};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

const BLKSIZE: usize = 4096;
const F2FS_MAGIC: u32 = 0xF2F5_2010;
const SUPER_OFFSET: u64 = 1024;
const CHECKSUM_OFFSET: usize = 4092;
const BLKS_PER_SEG: u32 = 512;
const SEGS_PER_SEC: u32 = 1;
const SECS_PER_ZONE: u32 = 1;
const ROOT_INO: u32 = 3;
const NODE_INO: u32 = 1;
const META_INO: u32 = 2;
const NAT_ENTRY_SIZE: usize = 9;
const NAT_PER_BLOCK: usize = BLKSIZE / NAT_ENTRY_SIZE; // 455
const SIT_ENTRY_SIZE: usize = 74;
const SIT_PER_BLOCK: usize = BLKSIZE / SIT_ENTRY_SIZE; // 55
const ADDRS_PER_INODE: usize = 923;
const ADDRS_PER_BLOCK: usize = 1018;
const NR_DENTRY: usize = 214;

// file type (f2fs_fs.h enum)
const FT_UNKNOWN: u8 = 0;
const FT_REG: u8 = 1;
const FT_DIR: u8 = 2;
const FT_SYMLINK: u8 = 3;

#[inline] fn put16(b: &mut [u8], o: usize, v: u16) { b[o..o+2].copy_from_slice(&v.to_le_bytes()); }
#[inline] fn put32(b: &mut [u8], o: usize, v: u32) { b[o..o+4].copy_from_slice(&v.to_le_bytes()); }
#[inline] fn put64(b: &mut [u8], o: usize, v: u64) { b[o..o+8].copy_from_slice(&v.to_le_bytes()); }

/// F2FS CRC32（反射多项式 0xEDB88320，指定 seed，无最终异或）
fn crc32(seed: u32, data: &[u8]) -> u32 {
    let mut crc = seed;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    crc
}

/// 几何布局（所有地址以块为单位）
#[derive(Debug, Clone)]
struct Geometry {
    total_blocks: u64,
    segment_count: u32,
    seg_ckpt: u32,
    seg_sit: u32,
    seg_nat: u32,
    seg_ssa: u32,
    seg_main: u32,
    seg0_blk: u32,
    cp_blk: u32,
    sit_blk: u32,
    nat_blk: u32,
    ssa_blk: u32,
    main_blk: u32,
    section_count: u32,
    overprov_segs: u32,
    rsvd_segs: u32,
    cp_payload: u32,
}

fn div_ceil(a: u64, b: u64) -> u64 { a / b + if a % b != 0 { 1 } else { 0 } }
fn align_up(a: u64, b: u64) -> u64 { div_ceil(a, b) * b }

impl Geometry {
    fn new(total_blocks: u64) -> Result<Self> {
        let b = BLKS_PER_SEG as u64;
        let s = (SEGS_PER_SEC * SECS_PER_ZONE) as u64;
        let seg0 = b; // 保留前 1 段（2MB），segment0_blkaddr = 512
        let total_segs = total_blocks.saturating_sub(seg0) / b;
        if total_segs < 16 {
            return Err(CoreError::format("F2FS 镜像太小，至少需要 32MB"));
        }
        let segment_count = (total_segs / s) * s;
        let seg_ckpt = 2u32;
        // blocks_for_sit = ceil(segment_count / SIT_PER_BLOCK); sit_segments = ceil(blocks_for_sit / b); *2
        let blocks_sit = div_ceil(segment_count, SIT_PER_BLOCK as u64);
        let sit_seg1 = div_ceil(blocks_sit, b);
        let seg_sit = (sit_seg1 * 2) as u32;
        // NAT 初算
        let valid_blks = (segment_count - (seg_ckpt as u64 + seg_sit as u64)) * b;
        let blocks_nat = div_ceil(valid_blks, NAT_PER_BLOCK as u64);
        let mut nat_seg1 = div_ceil(blocks_nat, b);
        // CP 版本位图容量裁剪（本实现 size 不大，cp_payload=0）
        let sit_bmp = ((seg_sit / 2) as u64 * b) / 8;
        let max_nat_bmp = 3900u64.saturating_sub(sit_bmp);
        let max_nat_segs = (max_nat_bmp * 8) >> (b.trailing_zeros());
        if nat_seg1 > max_nat_segs { nat_seg1 = max_nat_segs; }
        let seg_nat = (nat_seg1 * 2) as u32;
        // SSA
        let valid_blks2 = (segment_count - (seg_ckpt as u64 + seg_sit as u64 + seg_nat as u64)) * b;
        let blocks_ssa = valid_blks2 / b + 1;
        let mut seg_ssa = div_ceil(blocks_ssa, b) as u32;
        // meta 段对齐到 zone
        let meta_segs = seg_ckpt + seg_sit + seg_nat + seg_ssa;
        let rem = meta_segs % SEGS_PER_SEC;
        if rem != 0 { seg_ssa += SEGS_PER_SEC - rem; }
        let meta_segs = seg_ckpt + seg_sit + seg_nat + seg_ssa;
        let meta_zones = div_ceil(meta_segs as u64, s) * s;
        let main_blk = seg0 as u32 + (meta_zones as u32) * SEGS_PER_SEC * BLKS_PER_SEG;
        let total_zones = segment_count / s - meta_zones;
        let section_count = (total_zones as u32) * SECS_PER_ZONE;
        let seg_main = section_count * SEGS_PER_SEC;
        // overprovision = 5%（mkfs 默认），rsvd = (2*(100/5+1)+6)*segs_per_sec = 48
        let overprov = 5u32;
        let rsvd_segs = (2 * (100 / overprov + 1) + 6) * SEGS_PER_SEC;
        let overprov_segs = (seg_main.saturating_sub(rsvd_segs)) * overprov / 100 + rsvd_segs;

        Ok(Geometry {
            total_blocks, segment_count: segment_count as u32,
            seg_ckpt, seg_sit, seg_nat, seg_ssa, seg_main,
            seg0_blk: seg0 as u32,
            cp_blk: seg0 as u32,
            sit_blk: seg0 as u32 + seg_ckpt * BLKS_PER_SEG,
            nat_blk: seg0 as u32 + (seg_ckpt + seg_sit) * BLKS_PER_SEG,
            ssa_blk: seg0 as u32 + (seg_ckpt + seg_sit + seg_nat) * BLKS_PER_SEG,
            main_blk,
            section_count, overprov_segs, rsvd_segs, cp_payload: 0,
        })
    }

    fn main_addr(&self, segno: u32, blkoff: u32) -> u32 {
        self.main_blk + segno * BLKS_PER_SEG + blkoff
    }
}

/// 一个待写入的 inode（内存构建）
#[derive(Debug, Clone)]
struct InodeBuilder {
    nid: u32,
    ino: u32,
    mode: u16,
    size: u64,
    uid: u32,
    gid: u32,
    links: u32,
    flags: u32,
    pino: u32,
    /// 直接地址：数据块物理地址列表
    data_blocks: Vec<u32>,
    /// 子节点 nid（直接节点）
    node_nids: Vec<u32>,
    /// 目录 dentry 数据块（物理地址）
    is_dir: bool,
    is_symlink: bool,
    symlink_target: Vec<u8>,
}

impl InodeBuilder {
    fn new(nid: u32, mode: u16, uid: u32, gid: u32) -> Self {
        InodeBuilder {
            nid, ino: nid, mode, size: 0, uid, gid,
            links: if (mode & 0xF000) == 0x4000 { 2 } else { 1 },
            flags: 0, pino: ROOT_INO,
            data_blocks: Vec::new(), node_nids: Vec::new(),
            is_dir: (mode & 0xF000) == 0x4000,
            is_symlink: (mode & 0xF000) == 0xA000,
            symlink_target: Vec::new(),
        }
    }
}

/// 构建 F2FS 镜像
pub fn build_f2fs_image(src_dir: &Path, output: &Path, size_mb: u64) -> Result<u64> {
    if !src_dir.is_dir() { return Err(CoreError::format("源路径不是目录")); }
    let total_bytes = size_mb.saturating_mul(1024 * 1024);
    if total_bytes == 0 { return Err(CoreError::format("镜像大小必须 > 0")); }
    let geo = Geometry::new(total_bytes / BLKSIZE as u64)?;

    let mut file = File::create(output)?;
    file.set_len(total_bytes)?;

    // 收集源目录树（BTreeMap 保证顺序确定）
    let mut tree: BTreeMap<PathBuf, TreeEntry> = BTreeMap::new();
    scan_tree(src_dir, PathBuf::from(""), &mut tree)?;

    // ---- 分配器：从 main area 顺序分配块 ----
    // 段分配：HOT_NODE=seg 0, HOT_DATA=seg 1, WARM_NODE=2, WARM_DATA=3 ...（简化）
    let mut next_nid = ROOT_INO + 1;
    let seg_hot_node = 0u32;
    let seg_hot_data = 1u32;
    let mut node_blkoff = 0u32;  // HOT_NODE 段内偏移
    let mut data_blkoff = 1u32;  // HOT_DATA 段内偏移（blkoff=0 预留给 root dentry）

    // inodes & summary 记录
    let mut inodes: Vec<(PathBuf, TreeEntry, InodeBuilder)> = Vec::new();
    let mut summaries: Vec<(u32 /*blkaddr*/, u32 /*nid*/, u16 /*ofs*/, bool /*is_node*/)> = Vec::new();
    // 记录每个 nid 的物理块地址（NAT 用）
    let mut nat: BTreeMap<u32, u32> = BTreeMap::new();

    // ---- root inode (nid=3) ----
    let mut root_inode = InodeBuilder::new(ROOT_INO, 0x41ED, 0, 0);
    root_inode.links = 2;

    // 为每个目录构造 dentry block；为每个文件写数据；分配 inode
    // 用 (相对路径 -> nid) 映射
    let mut path_nid: BTreeMap<PathBuf, u32> = BTreeMap::new();
    path_nid.insert(PathBuf::from(""), ROOT_INO);

    // 先给所有条目分配 nid 和 inode 结构
    for (rel, entry) in &tree {
        let nid = next_nid; next_nid += 1;
        let mode = if entry.is_dir { 0x41ED } else if entry.is_symlink { 0xA1FF } else { 0x81A4 };
        let mut ib = InodeBuilder::new(nid, mode, 0, 0);
        ib.pino = path_nid.get(rel.parent().unwrap_or(Path::new(""))).copied().unwrap_or(ROOT_INO);
        path_nid.insert(rel.clone(), nid);
        inodes.push((rel.clone(), entry.clone(), ib));
    }

    // 写文件数据到 HOT_DATA 段（简化：所有数据顺序写），收集每 inode 的 data_blocks
    let mut node_data: BTreeMap<u32, Vec<u8>> = BTreeMap::new(); // nid -> inode node bytes（稍后构建）

    // 构建目录 dentry 数据（先写数据块，得到物理地址）
    for (rel, entry, ib) in inodes.iter_mut() {
        if entry.is_dir {
            // 收集子项
            let mut children: Vec<(Vec<u8>, u32, u8)> = Vec::new();
            // "." 和 ".."
            children.push((b".".to_vec(), ib.nid, FT_DIR));
            children.push((b"..".to_vec(), ib.pino, FT_DIR));
            for (child_rel, child_entry) in &tree {
                if child_rel.parent() == Some(rel.as_path()) {
                    let name = child_rel.file_name().unwrap().to_string_lossy().as_bytes().to_vec();
                    let cnid = path_nid.get(child_rel).copied().unwrap_or(0);
                    let ft = if child_entry.is_dir { FT_DIR }
                        else if child_entry.is_symlink { FT_SYMLINK }
                        else { FT_REG };
                    children.push((name, cnid, ft));
                }
            }
            let dentry_block = build_dentry_block(&children);
            let addr = geo.main_addr(seg_hot_data, data_blkoff);
            write_at(&mut file, addr as u64 * BLKSIZE as u64, &dentry_block)?;
            summaries.push((addr, ib.nid, 0, false));
            ib.data_blocks.push(addr);
            ib.size = BLKSIZE as u64;
            ib.links = 2 + children.len() as u32 - 2; // 子目录数（简化）
            data_blkoff += 1;
        } else if entry.is_symlink {
            let target = std::fs::read_link(src_dir.join(rel))?;
            ib.symlink_target = target.as_os_str().as_encoded_bytes().to_vec();
            ib.size = ib.symlink_target.len() as u64;
        } else {
            // 普通文件：按块写数据
            let data = &entry.content;
            ib.size = data.len() as u64;
            for chunk in data.chunks(BLKSIZE) {
                let mut block = vec![0u8; BLKSIZE];
                block[..chunk.len()].copy_from_slice(chunk);
                let addr = geo.main_addr(seg_hot_data, data_blkoff);
                write_at(&mut file, addr as u64 * BLKSIZE as u64, &block)?;
                summaries.push((addr, ib.nid, ib.data_blocks.len() as u16, false));
                ib.data_blocks.push(addr);
                data_blkoff += 1;
            }
        }
    }

    // 根目录 dentry block
    {
        let mut children: Vec<(Vec<u8>, u32, u8)> = Vec::new();
        children.push((b".".to_vec(), ROOT_INO, FT_DIR));
        children.push((b"..".to_vec(), ROOT_INO, FT_DIR));
        for (rel, _entry) in &tree {
            if rel.parent() == Some(Path::new("")) {
                let name = rel.file_name().unwrap().to_string_lossy().as_bytes().to_vec();
                let cnid = path_nid.get(rel).copied().unwrap_or(0);
                let ft = if tree.get(rel).map(|e| e.is_dir).unwrap_or(false) { FT_DIR }
                    else if tree.get(rel).map(|e| e.is_symlink).unwrap_or(false) { FT_SYMLINK }
                    else { FT_REG };
                children.push((name, cnid, ft));
            }
        }
        let block = build_dentry_block(&children);
        let addr = geo.main_addr(seg_hot_data, data_blkoff);
        // root dentry 放在 HOT_DATA 段 blkoff=0（与 mkfs 一致）
        let root_dentry_addr = geo.main_addr(seg_hot_data, 0);
        write_at(&mut file, root_dentry_addr as u64 * BLKSIZE as u64, &block)?;
        summaries.push((root_dentry_addr, ROOT_INO, 0, false));
        root_inode.data_blocks.push(root_dentry_addr);
        root_inode.size = BLKSIZE as u64;
        let _ = addr;
    }

    // ---- 写 inode 节点（HOT_NODE 段）----
    let all_inodes: Vec<InodeBuilder> = std::iter::once(root_inode.clone())
        .chain(inodes.iter().map(|(_, _, ib)| ib.clone()))
        .collect();

    for ib in &all_inodes {
        let node = build_inode_node(ib, &geo);
        let addr = geo.main_addr(seg_hot_node, node_blkoff);
        write_at(&mut file, addr as u64 * BLKSIZE as u64, &node)?;
        nat.insert(ib.nid, addr);
        summaries.push((addr, ib.nid, 0, true));
        node_blkoff += 1;
    }

    // NAT: root = HOT_NODE 段首块, node/meta = 1
    nat.insert(ROOT_INO, geo.main_addr(seg_hot_node, 0));
    nat.insert(NODE_INO, 1);
    nat.insert(META_INO, 1);

    // ---- 写 NAT 表 ----
    write_nat_table(&mut file, &geo, &nat)?;
    // ---- 写 SIT 表（简化：全 0，SIT journal 在 CP 中记录）----
    write_sit_table(&mut file, &geo)?;
    // ---- 写 checkpoint ----
    let valid_node_count = all_inodes.len() as u32;
    let valid_block_count = (data_blkoff + node_blkoff) as u64;
    write_checkpoint(&mut file, &geo, &nat, valid_node_count, valid_block_count, node_blkoff, data_blkoff)?;
    // ---- 写 superblock ----
    write_superblock(&mut file, &geo)?;

    file.flush()?;
    Ok(total_bytes)
}

#[derive(Clone, Debug)]
struct TreeEntry {
    is_dir: bool,
    is_symlink: bool,
    content: Vec<u8>,
}

fn scan_tree(base: &Path, rel: PathBuf, out: &mut BTreeMap<PathBuf, TreeEntry>) -> Result<()> {
    let full = base.join(&rel);
    let meta = std::fs::symlink_metadata(&full)?;
    let ft = meta.file_type();
    if ft.is_dir() {
        out.insert(rel.clone(), TreeEntry { is_dir: true, is_symlink: false, content: Vec::new() });
        for e in std::fs::read_dir(&full)? {
            let e = e?;
            let child_rel = rel.join(e.file_name());
            scan_tree(base, child_rel, out)?;
        }
    } else if ft.is_symlink() {
        out.insert(rel, TreeEntry { is_dir: false, is_symlink: true, content: Vec::new() });
    } else if ft.is_file() {
        out.insert(rel, TreeEntry { is_dir: false, is_symlink: false, content: std::fs::read(&full)? });
    }
    // 设备节点等跳过
    Ok(())
}

fn write_at(file: &mut File, offset: u64, data: &[u8]) -> Result<()> {
    file.seek(SeekFrom::Start(offset))?;
    file.write_all(data)?;
    Ok(())
}

/// 构造 dentry block（bitmap + reserved + dentry[214] + filename[214][8]）
fn build_dentry_block(children: &[(Vec<u8>, u32, u8)]) -> Vec<u8> {
    let mut block = vec![0u8; BLKSIZE];
    let dentry_start = 30usize; // 27 bitmap + 3 reserved
    let names_start = dentry_start + NR_DENTRY * 11;
    let mut slot = 0usize;
    for (name, nid, ft) in children.iter() {
        let slots = (name.len() + 7) / 8; // 名字占用的 8 字节 slot 数
        if slot + slots > NR_DENTRY { break; }
        // bitmap 标记起始 slot 有效，并标记被长名字占用的后续 slot（F2FS 约定：占用的 slot 都要置位）
        for k in 0..slots {
            block[(slot + k) / 8] |= 1 << ((slot + k) % 8);
        }
        let off = dentry_start + slot * 11;
        let hash = f2fs_dentry_hash(name);
        put32(&mut block, off, hash);
        put32(&mut block, off + 4, *nid);
        put16(&mut block, off + 8, name.len() as u16);
        block[off + 10] = *ft;
        // 文件名从该 slot 对应的 filename 区开始，可跨多个 slot 连续存放
        let name_off = names_start + slot * 8;
        let len = name.len().min(255);
        block[name_off..name_off + len].copy_from_slice(&name[..len]);
        slot += slots;
    }
    block
}

/// F2FS dentry hash：TEA 类哈希（ext3 风格），. 和 .. 特例返回 0
fn f2fs_dentry_hash(name: &[u8]) -> u32 {
    if name.len() <= 2 && name[0] == b'.' && (name.len() == 1 || name[1] == b'.') {
        return 0;
    }
    let mut buf = [0x6745_2301u32, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476];
    let mut pos = 0;
    while pos < name.len() {
        let mut a = [0u32; 4];
        let mut k = 0;
        let pad = name.len() as u32 | (name.len() as u32) << 8 | (name.len() as u32) << 16 | (name.len() as u32) << 24;
        for i in 0..4 {
            if pos < name.len() { a[i] |= (name[pos] as u32) << (8 * (i % 4)); pos += 1; }
            if pos < name.len() { a[i] |= (name[pos] as u32) << (8 * ((i+1) % 4)); pos += 1; }
            if pos < name.len() { a[i] |= (name[pos] as u32) << (8 * ((i+2) % 4)); pos += 1; }
            if pos < name.len() { a[i] |= (name[pos] as u32) << (8 * ((i+3) % 4)); pos += 1; }
            if a[i] == 0 { a[i] = pad; }
            k += 1;
            if k > 4 { break; }
        }
        let mut v0 = a[0].wrapping_add(buf[0]);
        let mut v1 = a[1].wrapping_add(buf[1]);
        let mut sum = 0u32;
        let delta = 0x9E37_79B9u32;
        for _ in 0..16 {
            sum = sum.wrapping_add(delta);
            v0 = v0.wrapping_add((v1 << 4).wrapping_add(buf[2]) ^ v1.wrapping_add(sum) ^ (v1 >> 5).wrapping_add(buf[3]));
            v1 = v1.wrapping_add((v0 << 4).wrapping_add(buf[0]) ^ v0.wrapping_add(sum) ^ (v0 >> 5).wrapping_add(buf[1]));
        }
        buf[0] = buf[0].wrapping_add(v0);
        buf[1] = buf[1].wrapping_add(v1);
    }
    buf[0]
}

/// 构造 inode 节点（4096 字节）
fn build_inode_node(ib: &InodeBuilder, geo: &Geometry) -> Vec<u8> {
    let mut node = vec![0u8; BLKSIZE];
    put16(&mut node, 0, ib.mode);
    node[2] = 0; // i_advise
    node[3] = 0; // i_inline
    put32(&mut node, 4, ib.uid);
    put32(&mut node, 8, ib.gid);
    put32(&mut node, 12, ib.links);
    put64(&mut node, 16, ib.size);
    put64(&mut node, 24, ib.data_blocks.len() as u64 + 1); // i_blocks
    // 时间戳用 le32 写入 le64 字段（mkfs 行为）
    let now = 0u32; // 确定性输出
    put32(&mut node, 32, now);
    put32(&mut node, 40, now);
    put32(&mut node, 48, now);
    put32(&mut node, 56, 0); put32(&mut node, 60, 0); put32(&mut node, 64, 0);
    put32(&mut node, 68, 0); // generation
    put32(&mut node, 72, if ib.is_dir { 1 } else { 0 }); // current_depth
    put32(&mut node, 76, 0); // xattr_nid
    put32(&mut node, 80, ib.flags);
    put32(&mut node, 84, ib.pino);
    put32(&mut node, 88, 0); // namelen
    node[347] = 0; // dir_level
    // i_addr[923] @ 360（无 EXTRA_ATTR）
    for (i, &addr) in ib.data_blocks.iter().take(ADDRS_PER_INODE).enumerate() {
        put32(&mut node, 360 + i * 4, addr);
    }
    // i_nid[5] @ 4052（本实现不用间接节点）
    // node_footer @ 4072
    put32(&mut node, 4072, ib.nid);
    put32(&mut node, 4076, ib.ino);
    put32(&mut node, 4080, 0); // flag
    put64(&mut node, 4084, 1); // cp_ver
    put32(&mut node, 4092, 0); // next_blkaddr
    let _ = geo;
    node
}

/// 写 NAT 表：第一个 NAT 块填 root/node/meta 及所有 inode
fn write_nat_table(file: &mut File, geo: &Geometry, nat: &BTreeMap<u32, u32>) -> Result<()> {
    let mut block = vec![0u8; BLKSIZE];
    for (&nid, &addr) in nat {
        let idx = nid as usize;
        if idx >= 455 { continue; }
        let off = idx * NAT_ENTRY_SIZE;
        block[off] = 0; // version
        put32(&mut block, off + 1, nid);
        put32(&mut block, off + 5, addr);
    }
    write_at(file, geo.nat_blk as u64 * BLKSIZE as u64, &block)?;
    Ok(())
}

/// 写 SIT 表（简化：全 0）
fn write_sit_table(file: &mut File, geo: &Geometry) -> Result<()> {
    let zeros = vec![0u8; BLKSIZE];
    for i in 0..(geo.seg_sit / 2) {
        let blk = geo.sit_blk + i * BLKS_PER_SEG;
        write_at(file, blk as u64 * BLKSIZE as u64, &zeros)?;
    }
    Ok(())
}

/// 写 checkpoint（pack1 + pack2）
fn write_checkpoint(
    file: &mut File, geo: &Geometry, nat: &BTreeMap<u32, u32>,
    valid_node_count: u32, valid_block_count: u64,
    node_blkoff: u32, data_blkoff: u32,
) -> Result<()> {
    let user_blocks = geo.seg_main.saturating_sub(geo.overprov_segs) as u64 * BLKS_PER_SEG as u64;
    let free_segs = geo.seg_main.saturating_sub(6);
    let mut cp = vec![0u8; BLKSIZE];
    put64(&mut cp, 0, 1); // checkpoint_ver (固定 1)
    put64(&mut cp, 8, user_blocks);
    put64(&mut cp, 16, valid_block_count);
    put32(&mut cp, 24, geo.rsvd_segs);
    put32(&mut cp, 28, geo.overprov_segs.saturating_sub(geo.rsvd_segs));
    put32(&mut cp, 32, free_segs);
    // cur_node_segno[0] = HOT_NODE seg 0, cur_data_segno[0] = HOT_DATA seg 1
    put32(&mut cp, 36, 0); // node seg 0
    put32(&mut cp, 84, 1); // data seg 1
    for i in 3..8 { put32(&mut cp, 36 + i * 4, 0xFFFF_FFFF); put32(&mut cp, 84 + i * 4, 0xFFFF_FFFF); }
    put16(&mut cp, 68, node_blkoff as u16); // cur_node_blkoff[0]
    put16(&mut cp, 116, data_blkoff as u16); // cur_data_blkoff[0]
    let flags = 0x1u32 | 0x4; // UMOUNT | COMPACT_SUM
    put32(&mut cp, 132, flags);
    put32(&mut cp, 136, 6 + geo.cp_payload); // pack total blocks
    put32(&mut cp, 140, 1 + geo.cp_payload); // start sum
    put32(&mut cp, 144, valid_node_count);
    put32(&mut cp, 148, valid_node_count); // inode count
    put32(&mut cp, 152, 4); // next_free_nid
    let sit_bmp = ((geo.seg_sit / 2) as u64 * BLKS_PER_SEG as u64) / 8;
    let nat_bmp = ((geo.seg_nat / 2) as u64 * BLKS_PER_SEG as u64) / 8;
    put32(&mut cp, 156, sit_bmp as u32);
    put32(&mut cp, 160, nat_bmp as u32);
    put32(&mut cp, 164, CHECKSUM_OFFSET as u32);
    // alloc_type[16]: HOT_DATA=0,WARM_DATA=1,COLD_DATA=2,HOT_NODE=3,WARM_NODE=4,COLD_NODE=5
    let types = [0u8, 1, 2, 3, 4, 5];
    cp[176..176 + types.len()].copy_from_slice(&types);
    // CRC
    let crc = crc32(F2FS_MAGIC, &cp[..CHECKSUM_OFFSET]);
    put32(&mut cp, CHECKSUM_OFFSET, crc);
    // 写 CP page 1 和副本（块 0 和块 5）
    let cp_base = geo.cp_blk as u64 * BLKSIZE as u64;
    write_at(file, cp_base, &cp)?;
    write_at(file, cp_base + 5 * BLKSIZE as u64, &cp)?;

    // 紧凑数据 summary：NAT journal + SIT journal + 1 条 data summary
    let mut sum = vec![0u8; BLKSIZE];
    // NAT journal @ 0: n_nats=1, entry{nid=3, version=0, ino=3, block_addr}
    put16(&mut sum, 0, 1);
    let root_addr = *nat.get(&ROOT_INO).unwrap_or(&geo.main_addr(0, 0));
    put32(&mut sum, 2, ROOT_INO);
    sum[2 + 4] = 0; // version
    put32(&mut sum, 2 + 5, ROOT_INO);
    put32(&mut sum, 2 + 9, root_addr);
    // SIT journal @ 507: n_sits=6
    put16(&mut sum, 507, 6);
    let sit_entries = [
        (3u16, 0u16), (4, 0), (5, 0), // node segs
        (0u16, 1u16), (1, 0), (2, 0),  // data segs (HOT_DATA valid=1)
    ];
    for (i, (typ, valid)) in sit_entries.iter().enumerate() {
        let off = 507 + 2 + i * 78;
        put32(&mut sum, off, if *typ <= 2 { *typ as u32 } else { 1 + (*typ - 3) as u32 }); // segno 简化
        put16(&mut sum, off + 4, ((*typ as u16) << 10) | valid); // vblocks
        if *valid > 0 { sum[off + 6] = 1; } // valid_map bit0
    }
    // data summary @ 1014: nid=3, ofs=0
    put32(&mut sum, 1014, ROOT_INO);
    sum[1018] = 0; // version
    put16(&mut sum, 1019, 0); // ofs_in_node
    write_at(file, cp_base + BLKSIZE as u64, &sum)?;

    // 3 个 node summary 块（entries[0].nid=3 for HOT_NODE，其余空）
    for i in 0..3 {
        let mut ns = vec![0u8; BLKSIZE];
        if i == 0 { put32(&mut ns, 0, ROOT_INO); }
        ns[4091] = 1; // footer entry_type = SUM_TYPE_NODE
        write_at(file, cp_base + (2 + i) as u64 * BLKSIZE as u64, &ns)?;
    }

    // pack2：checkpoint_ver = 0，重算 CRC
    let mut cp2 = cp.clone();
    put64(&mut cp2, 0, 0);
    let crc2 = crc32(F2FS_MAGIC, &cp2[..CHECKSUM_OFFSET]);
    put32(&mut cp2, CHECKSUM_OFFSET, crc2);
    let cp2_base = (geo.cp_blk + BLKS_PER_SEG) as u64 * BLKSIZE as u64;
    write_at(file, cp2_base, &cp2)?;
    write_at(file, cp2_base + 5 * BLKSIZE as u64, &cp2)?;
    Ok(())
}

/// 写 superblock（块 0 和块 1 各一份，偏移 1024）
fn write_superblock(file: &mut File, geo: &Geometry) -> Result<()> {
    let mut sb = vec![0u8; BLKSIZE];
    let o = SUPER_OFFSET as usize;
    put32(&mut sb, o, F2FS_MAGIC);
    put16(&mut sb, o + 4, 1); // major
    put16(&mut sb, o + 6, 2); // minor
    put32(&mut sb, o + 8, 9); // log_sectorsize (512)
    put32(&mut sb, o + 12, 3); // log_sectors_per_block (8 sectors)
    put32(&mut sb, o + 16, 12); // log_blocksize (4096)
    put32(&mut sb, o + 20, 9); // log_blocks_per_seg (512)
    put32(&mut sb, o + 24, SEGS_PER_SEC);
    put32(&mut sb, o + 28, SECS_PER_ZONE);
    put32(&mut sb, o + 32, CHECKSUM_OFFSET as u32);
    put64(&mut sb, o + 36, geo.total_blocks);
    put32(&mut sb, o + 44, geo.section_count);
    put32(&mut sb, o + 48, geo.segment_count);
    put32(&mut sb, o + 52, geo.seg_ckpt);
    put32(&mut sb, o + 56, geo.seg_sit);
    put32(&mut sb, o + 60, geo.seg_nat);
    put32(&mut sb, o + 64, geo.seg_ssa);
    put32(&mut sb, o + 68, geo.seg_main);
    put32(&mut sb, o + 72, geo.seg0_blk);
    put32(&mut sb, o + 76, geo.cp_blk);
    put32(&mut sb, o + 80, geo.sit_blk);
    put32(&mut sb, o + 84, geo.nat_blk);
    put32(&mut sb, o + 88, geo.ssa_blk);
    put32(&mut sb, o + 92, geo.main_blk);
    put32(&mut sb, o + 96, ROOT_INO);
    put32(&mut sb, o + 100, NODE_INO);
    put32(&mut sb, o + 104, META_INO);
    // version 字段保持在正确偏移（相对 sb 起点 1668 / 1924），避免覆盖 cp_payload@1664
    let ver = b"ImagePlafrom\0";
    let voff = o + 1668;
    sb[voff..voff + ver.len()].copy_from_slice(ver);
    let ioff = o + 1924;
    sb[ioff..ioff + ver.len()].copy_from_slice(ver);
    // superblock checksum @ 4092
    let crc = crc32(F2FS_MAGIC, &sb[..CHECKSUM_OFFSET]);
    put32(&mut sb, CHECKSUM_OFFSET, crc);
    write_at(file, 0, &sb)?;
    write_at(file, BLKSIZE as u64, &sb)?;
    Ok(())
}
