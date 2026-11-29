#![allow(dead_code)]
//! F2FS 只读文件系统（纯 Rust）
//!
//! 移植自 mysticgsi/tools/fs/f2fs.py：superblock / checkpoint / NAT / inode / 地址映射 /
//! 目录项 / inline data / 压缩簇（LZ4 + ZSTD）/ SELinux xattr。

use crate::error::{CoreError, Result};
use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

const BLOCK_SIZE: usize = 4096;
const F2FS_MAGIC: u32 = 0xF2F5_2010;
const XATTR_MAGIC: u32 = 0xF2F5_2011;
const NAT_ENTRIES_PER_BLOCK: usize = BLOCK_SIZE / 9; // 455
const ADDRS_PER_BLOCK: usize = 1018;
#[allow(dead_code)]
const INODE_ADDRS: usize = 923; // DEF_ADDRS_PER_INODE
const NODE_FOOTER_OFFSET: usize = 4072;
const INODE_ADDR_OFFSET: usize = 360;
const INODE_NID_OFFSET: usize = 4052;
const COMPRESS_ADDR: u32 = 0xFFFF_FFFE;
const XATTR_SECURITY_INDEX: u8 = 6;
const CP_COMPACT_SUM_FLAG: u32 = 0x4;
const CP_UMOUNT_FLAG: u32 = 0x1;

#[inline] fn u16at(b: &[u8], o: usize) -> u16 { u16::from_le_bytes(b[o..o+2].try_into().unwrap()) }
#[inline] fn u32at(b: &[u8], o: usize) -> u32 { u32::from_le_bytes(b[o..o+4].try_into().unwrap()) }
#[inline] fn u64at(b: &[u8], o: usize) -> u64 { u64::from_le_bytes(b[o..o+8].try_into().unwrap()) }

fn crc32(data: &[u8]) -> u32 {
    // F2FS 使用 seed=F2FS_MAGIC 的标准 CRC32
    let mut crc = F2FS_MAGIC;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    crc
}

/// F2FS inode 解析结果
#[derive(Debug, Clone)]
pub struct F2fsInode {
    pub nid: u32,
    pub node: Vec<u8>,
    pub extra: usize,
    pub count: usize,
}

impl F2fsInode {
    pub fn size(&self) -> u64 { u64at(&self.node, 16) }
    pub fn mode(&self) -> u16 { u16at(&self.node, 0) }
    pub fn is_dir(&self) -> bool { self.mode() & 0xF000 == 0x4000 }
    pub fn is_file(&self) -> bool { self.mode() & 0xF000 == 0x8000 }
    pub fn is_symlink(&self) -> bool { self.mode() & 0xF000 == 0xA000 }
    pub fn inline_data(&self) -> bool { self.node[3] & 0x02 != 0 }
    pub fn inline_dir(&self) -> bool { self.node[3] & 0x04 != 0 }
    pub fn encrypted(&self) -> bool { u32at(&self.node, 80) & 0x800 != 0 }
    pub fn compressed(&self) -> bool { u32at(&self.node, 80) & 0x04 != 0 }
}

pub struct F2fsFs {
    file: File,
    #[allow(dead_code)]
    size: u64,
    blocks_per_seg: u64,
    #[allow(dead_code)]
    block_count: u64,
    cp_block: u64,
    nat_block: u64,
    main_block: u64,
    root_ino: u32,
    nat_segments: u32,
    cp_payload: u32,
    flexible_inline_xattr: bool,
    cp_start: u64,
    cp_flags: u32,
    cp_sum_start: u32,
    cp_total: u32,
    nat_bitmap: Vec<u8>,
    max_nid: u32,
    nat_journal: HashMap<u32, u32>,
    node_cache: HashMap<u32, Vec<u8>>,
}

impl F2fsFs {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path)?;
        let size = file.metadata()?.len();
        let mut primary = vec![0u8; BLOCK_SIZE - 1024];
        file.seek(SeekFrom::Start(1024))?;
        file.read_exact(&mut primary)?;
        let mut backup = vec![0u8; BLOCK_SIZE - 1024];
        file.seek(SeekFrom::Start(5120))?;
        file.read_exact(&mut backup)?;
        let sb = if u32at(&primary, 0) == F2FS_MAGIC { primary } else { backup };
        if u32at(&sb, 0) != F2FS_MAGIC { return Err(CoreError::format("不是 F2FS 镜像")); }
        if u32at(&sb, 16) != 12 { return Err(CoreError::format("不支持的 F2FS block size")); }
        let log_blocks_per_seg = u32at(&sb, 20);
        if !(1..=12).contains(&log_blocks_per_seg) { return Err(CoreError::format("无效的 F2FS segment size")); }
        let blocks_per_seg = 1u64 << log_blocks_per_seg;
        let block_count = u64at(&sb, 36);
        let cp_block = u32at(&sb, 76) as u64;
        let nat_block = u32at(&sb, 84) as u64;
        let main_block = u32at(&sb, 92) as u64;
        let root_ino = u32at(&sb, 96);
        let nat_segments = u32at(&sb, 60);
        let cp_payload = u32at(&sb, 1664);
        let flexible_inline_xattr = u32at(&sb, 2180) & 0x40 != 0;

        if block_count * BLOCK_SIZE as u64 > size
            || !(0 < cp_block && cp_block < nat_block && nat_block < main_block && main_block < block_count)
            || root_ino == 0 || nat_segments < 2 || nat_segments % 2 != 0
        {
            return Err(CoreError::format("无效的 F2FS 几何参数"));
        }

        let mut fs = F2fsFs {
            file, size, blocks_per_seg, block_count, cp_block, nat_block, main_block,
            root_ino, nat_segments, cp_payload, flexible_inline_xattr,
            cp_start: 0, cp_flags: 0, cp_sum_start: 0, cp_total: 0,
            nat_bitmap: Vec::new(), max_nid: 0, nat_journal: HashMap::new(),
            node_cache: HashMap::new(),
        };
        fs.load_checkpoint()?;
        Ok(fs)
    }

    fn read_at(&mut self, offset: u64, len: usize) -> Result<Vec<u8>> {
        self.file.seek(SeekFrom::Start(offset))?;
        let mut buf = vec![0u8; len];
        self.file.read_exact(&mut buf).map_err(|_| CoreError::format("F2FS 镜像截断"))?;
        Ok(buf)
    }

    fn block(&mut self, number: u64) -> Result<Vec<u8>> {
        self.read_at(number * BLOCK_SIZE as u64, BLOCK_SIZE)
    }

    fn data_block(&mut self, address: u32) -> Result<Vec<u8>> {
        // NAT 与 inode i_addr[] 中存的是绝对块地址（mkfs.f2fs 语义），直接用
        self.block(address as u64)
    }

    fn valid_checkpoint_block(block: &[u8]) -> bool {
        let offset = u32at(block, 164) as usize;
        (192..=BLOCK_SIZE - 4).contains(&offset) && crc32(&block[..offset]) == u32at(block, offset)
    }

    fn checkpoint(&mut self, start: u64) -> Result<Option<Vec<u8>>> {
        let first = self.block(start)?;
        let total = u32at(&first, 136) as u64;
        if !(2..=self.blocks_per_seg).contains(&total) { return Ok(None); }
        let last = self.block(start + total - 1)?;
        if !Self::valid_checkpoint_block(&first) || !Self::valid_checkpoint_block(&last)
            || u64at(&first, 0) != u64at(&last, 0)
        {
            return Ok(None);
        }
        Ok(Some(first))
    }

    fn load_checkpoint(&mut self) -> Result<()> {
        let mut candidates = Vec::new();
        for start in [self.cp_block, self.cp_block + self.blocks_per_seg] {
            if let Some(cp) = self.checkpoint(start)? {
                candidates.push((u64at(&cp, 0), start, cp));
            }
        }
        if candidates.is_empty() { return Err(CoreError::format("没有完整的 F2FS checkpoint")); }
        candidates.sort_by_key(|x| x.0);
        let (_, start, cp) = candidates.pop().unwrap();
        self.cp_start = start;
        self.cp_flags = u32at(&cp, 132);
        self.cp_total = u32at(&cp, 136);
        self.cp_sum_start = u32at(&cp, 140);
        let sit_size = u32at(&cp, 156) as usize;
        let nat_size = u32at(&cp, 160) as usize;
        if self.cp_payload as usize + 2 > self.cp_total as usize
            || 192 + sit_size + nat_size > (self.cp_payload as usize + 1) * BLOCK_SIZE
        {
            return Err(CoreError::format("无效的 checkpoint bitmap 大小"));
        }
        let mut payload = Vec::new();
        for off in 0..=self.cp_payload {
            payload.extend_from_slice(&self.block(self.cp_start + off as u64)?);
        }
        self.nat_bitmap = payload[192 + sit_size..192 + sit_size + nat_size].to_vec();
        let nat_blocks = self.nat_segments as usize / 2 * self.blocks_per_seg as usize;
        if self.nat_bitmap.len() * 8 < nat_blocks { return Err(CoreError::format("NAT bitmap 不完整")); }
        self.max_nid = (nat_blocks * NAT_ENTRIES_PER_BLOCK) as u32;

        // NAT journal
        if !(0 < self.cp_sum_start && (self.cp_sum_start as u64) < self.cp_total as u64 - 1) {
            return Err(CoreError::format("无效的 checkpoint summary offset"));
        }
        let journal = if self.cp_flags & CP_COMPACT_SUM_FLAG != 0 {
            self.block(self.cp_start + self.cp_sum_start as u64)?
        } else {
            let count = if self.cp_flags & CP_UMOUNT_FLAG != 0 { 6 } else { 3 };
            let b = self.block(self.cp_start + self.cp_total as u64 - count - 1)?;
            b[3584..].to_vec() // SUMMARY_JOURNAL_OFFSET
        };
        let count = u16at(&journal, 0) as usize;
        if count > (507 - 2) / 13 { return Err(CoreError::format("无效的 NAT journal 大小")); }
        for i in 0..count {
            let off = 2 + i * 13;
            let nid = u32at(&journal, off);
            if nid == 0 || nid >= self.max_nid { return Err(CoreError::format("无效的 NAT journal nid")); }
            self.nat_journal.insert(nid, u32at(&journal, off + 9));
        }
        Ok(())
    }

    fn node(&mut self, nid: u32) -> Result<Vec<u8>> {
        if nid == 0 || nid >= self.max_nid { return Err(CoreError::format("无效的节点 id")); }
        if let Some(n) = self.node_cache.get(&nid) { return Ok(n.clone()); }
        let address = if let Some(a) = self.nat_journal.get(&nid) {
            *a
        } else {
            let (block_index, entry) = (nid as usize / NAT_ENTRIES_PER_BLOCK, nid as usize % NAT_ENTRIES_PER_BLOCK);
            let (segment, offset) = (block_index / self.blocks_per_seg as usize, block_index % self.blocks_per_seg as usize);
            let mut addr = self.nat_block + segment as u64 * 2 * self.blocks_per_seg + offset as u64;
            if self.nat_bitmap[block_index / 8] & (0x80 >> (block_index % 8)) != 0 {
                addr += self.blocks_per_seg;
            }
            let nat_block = self.block(addr)?;
            u32at(&nat_block, entry * 9 + 5)
        };
        let node = self.data_block(address)?;
        if u32at(&node, NODE_FOOTER_OFFSET) != nid { return Err(CoreError::format("节点 footer 校验失败")); }
        self.node_cache.insert(nid, node.clone());
        Ok(node)
    }

    pub fn inode(&mut self, nid: u32) -> Result<F2fsInode> {
        let node = self.node(nid)?;
        if u32at(&node, NODE_FOOTER_OFFSET + 4) != nid { return Err(CoreError::format("节点不是 inode")); }
        let extra_size = if node[3] & 0x20 != 0 { u16at(&node, INODE_ADDR_OFFSET) as usize } else { 0 };
        if extra_size % 4 != 0 { return Err(CoreError::format("inode 扩展属性未对齐")); }
        let extra = extra_size / 4;
        let inline_xattr = if node[3] & 0x01 != 0 {
            if self.flexible_inline_xattr { u16at(&node, 362) as usize } else { 50 }
        } else { 0 };
        let count = INODE_ADDRS - extra - inline_xattr;
        if extra > 256 || inline_xattr > INODE_ADDRS || extra + inline_xattr > INODE_ADDRS {
            return Err(CoreError::format("inode 扩展属性无效"));
        }
        if u32at(&node, 80) & 0x800 != 0 { return Err(CoreError::unsupported("F2FS 加密文件不支持")); }
        Ok(F2fsInode { nid, node, extra, count })
    }

    pub fn selinux_label(&mut self, inode: &F2fsInode) -> Result<Option<String>> {
        let node = &inode.node;
        let xattr_nid = u32at(node, 76);
        let inline_size = (INODE_ADDRS - inode.extra - inode.count) * 4;
        if inline_size == 0 && xattr_nid == 0 { return Ok(None); }
        let start = INODE_ADDR_OFFSET + (INODE_ADDRS - inline_size / 4) * 4;
        let mut data = node[start..start + inline_size].to_vec();
        if xattr_nid != 0 {
            let xnode = self.node(xattr_nid)?;
            if u32at(&xnode, NODE_FOOTER_OFFSET + 4) != u32at(node, NODE_FOOTER_OFFSET) {
                return Err(CoreError::format("xattr 节点 owner 错误"));
            }
            data.extend_from_slice(&xnode[..NODE_FOOTER_OFFSET]);
        }
        if data.len() < 16 || u32at(&data, 0) == 0 { return Ok(None); }
        if u32at(&data, 0) != XATTR_MAGIC { return Err(CoreError::format("F2FS xattr header 无效")); }
        let mut pos = 16usize; // XATTR_HEADER_SIZE
        while pos + 4 <= data.len() {
            let index = data[pos];
            let name_len = data[pos + 1] as usize;
            let value_len = u16at(&data, pos + 2) as usize;
            if index == 0 && name_len == 0 && value_len == 0 { return Ok(None); }
            let end = pos + 4 + name_len + value_len;
            if end > data.len() { return Err(CoreError::format("F2FS xattr 项截断")); }
            if index == XATTR_SECURITY_INDEX && &data[pos+4..pos+4+name_len] == b"selinux" {
                let v = &data[pos+4+name_len..end];
                let e = v.iter().position(|&b| b == 0).unwrap_or(v.len());
                return Ok(Some(String::from_utf8_lossy(&v[..e]).into_owned()));
            }
            pos = (end + 3) & !3;
        }
        Err(CoreError::format("F2FS xattr 缺少终止符"))
    }

    /// 只生成 need 个直接地址；nid==0（空节点）直接返回 need 个 0，不读盘
    fn direct_addresses(&mut self, nid: u32, need: usize) -> Result<Vec<u32>> {
        if nid == 0 || need == 0 { return Ok(vec![0; need]); }
        let node = self.node(nid)?;
        let n = need.min(ADDRS_PER_BLOCK);
        Ok((0..n).map(|i| u32at(&node, i * 4)).collect())
    }

    /// 只生成 need 个一级间接地址（每个 child direct node 提供 ADDRS_PER_BLOCK 个）
    fn indirect_addresses(&mut self, nid: u32, need: usize) -> Result<Vec<u32>> {
        if need == 0 { return Ok(Vec::new()); }
        if nid == 0 { return Ok(vec![0; need]); }
        let node = self.node(nid)?;
        let mut out = Vec::with_capacity(need);
        for i in 0..ADDRS_PER_BLOCK {
            if out.len() >= need { break; }
            let child = u32at(&node, i * 4);
            out.extend(self.direct_addresses(child, need - out.len())?);
        }
        Ok(out)
    }

    /// 只生成 need 个二级间接地址
    fn double_indirect_addresses(&mut self, nid: u32, need: usize) -> Result<Vec<u32>> {
        if need == 0 { return Ok(Vec::new()); }
        if nid == 0 { return Ok(vec![0; need]); }
        let node = self.node(nid)?;
        let mut out = Vec::with_capacity(need);
        for i in 0..ADDRS_PER_BLOCK {
            if out.len() >= need { break; }
            let child = u32at(&node, i * 4);
            out.extend(self.indirect_addresses(child, need - out.len())?);
        }
        Ok(out)
    }

    /// 惰性地址生成：只生成实际需要的 need 个地址，避免空节点(nid=0)的 1018^3 递归爆炸
    fn addresses(&mut self, inode: &F2fsInode, _cluster_size: usize, need: usize) -> Result<Vec<u32>> {
        let mut out = Vec::with_capacity(need);
        // inode 内联直接地址
        let inline_n = need.min(inode.count);
        for i in 0..inline_n {
            out.push(u32at(&inode.node, INODE_ADDR_OFFSET + (inode.extra + i) * 4));
        }
        if out.len() >= need { return Ok(out); }
        let nids: Vec<u32> = (0..5).map(|i| u32at(&inode.node, INODE_NID_OFFSET + i * 4)).collect();
        // 2 个 direct node
        for nid in &nids[..2] {
            if out.len() >= need { break; }
            out.extend(self.direct_addresses(*nid, need - out.len())?);
        }
        // 2 个 indirect node
        for nid in &nids[2..4] {
            if out.len() >= need { break; }
            out.extend(self.indirect_addresses(*nid, need - out.len())?);
        }
        // 1 个 double indirect node
        if out.len() < need {
            out.extend(self.double_indirect_addresses(nids[4], need - out.len())?);
        }
        out.truncate(need);
        Ok(out)
    }

    fn file_blocks(&mut self, inode: &F2fsInode) -> Result<Vec<Option<u32>>> {
        let size = inode.size();
        let needed = size.div_ceil(BLOCK_SIZE as u64) as usize;
        let addresses = self.addresses(inode, 1, needed)?;
        let mut out = Vec::with_capacity(needed);
        for address in addresses.into_iter().take(needed) {
            if address == COMPRESS_ADDR { return Err(CoreError::format("普通文件中出现压缩标记")); }
            out.push(if address == 0 || address == 0xFFFF_FFFF { None } else { Some(address) });
        }
        Ok(out)
    }

    fn compressed_cluster(&mut self, addresses: &[u32], algorithm: u8, flags: u16) -> Result<Vec<u8>> {
        let mut blocks = Vec::new();
        let mut seen_gap = false;
        for &address in &addresses[1..] {
            if address == 0 || address == 0xFFFF_FFFF { seen_gap = true; }
            else if address == COMPRESS_ADDR || seen_gap { return Err(CoreError::format("压缩簇地址无效")); }
            else { blocks.push(self.data_block(address)?); }
        }
        if blocks.is_empty() { return Err(CoreError::format("压缩簇无数据")); }
        let packed: Vec<u8> = blocks.into_iter().flatten().collect();
        let length = u32at(&packed, 0) as usize;
        if length == 0 || length > packed.len() - 8 { return Err(CoreError::format("压缩簇长度无效")); }
        let payload = &packed[8..8 + length];
        if flags & 1 != 0 && crc32(payload) != u32at(&packed, 4) {
            return Err(CoreError::checksum("压缩簇校验失败"));
        }
        let expected = addresses.len() * BLOCK_SIZE;
        match algorithm {
            1 => lz4_flex::block::decompress(payload, expected)
                .map_err(|e| CoreError::compression(format!("LZ4 解压失败: {}", e))),
            2 => {
                let mut dec = ruzstd::StreamingDecoder::new(payload)
                    .map_err(|e| CoreError::compression(format!("ZSTD 初始化失败: {}", e)))?;
                let mut out = Vec::new();
                dec.read_to_end(&mut out)
                    .map_err(|e| CoreError::compression(format!("ZSTD 解压失败: {}", e)))?;
                if out.len() != expected { return Err(CoreError::format("压缩簇大小不符")); }
                Ok(out)
            }
            _ => Err(CoreError::unsupported(format!("不支持的 F2FS 压缩算法 {}", algorithm))),
        }
    }

    fn file_data(&mut self, inode: &F2fsInode) -> Result<Vec<u8>> {
        if inode.inline_data() {
            let size = inode.size() as usize;
            let capacity = (inode.count - 1) * 4;
            if size > capacity { return Err(CoreError::format("inline data 越界")); }
            let start = INODE_ADDR_OFFSET + (inode.extra + 1) * 4;
            return Ok(inode.node[start..start + size].to_vec());
        }
        if inode.compressed() {
            let log_size = inode.node[393] as usize;
            if !(2..=8).contains(&log_size) { return Err(CoreError::format("压缩簇大小无效")); }
            let cluster_size = 1usize << log_size;
            let algorithm = inode.node[392];
            let flags = u16at(&inode.node, 394);
            let mut remaining = inode.size() as usize;
            let needed_addrs = remaining.div_ceil(BLOCK_SIZE);
            let addresses = self.addresses(inode, cluster_size, needed_addrs.div_ceil(cluster_size) * cluster_size)?;
            let mut out = Vec::new();
            let mut idx = 0;
            while remaining > 0 {
                let cluster: Vec<u32> = addresses[idx..idx + cluster_size].to_vec();
                idx += cluster_size;
                let data = if cluster[0] == COMPRESS_ADDR {
                    self.compressed_cluster(&cluster, algorithm, flags)?
                } else {
                    let mut d = Vec::new();
                    for &a in &cluster {
                        if a == 0 || a == 0xFFFF_FFFF { d.extend(std::iter::repeat(0).take(BLOCK_SIZE)); }
                        else { d.extend(self.data_block(a)?); }
                    }
                    d
                };
                let len = remaining.min(data.len());
                out.extend_from_slice(&data[..len]);
                remaining -= len;
            }
            return Ok(out);
        }
        let blocks = self.file_blocks(inode)?;
        let mut remaining = inode.size() as usize;
        let mut out = Vec::new();
        for address in blocks {
            let len = remaining.min(BLOCK_SIZE);
            if len == 0 { break; }
            match address {
                None => out.extend(std::iter::repeat(0).take(len)),
                Some(a) => out.extend_from_slice(&self.data_block(a)?[..len]),
            }
            remaining -= len;
        }
        Ok(out)
    }

    fn dentries(&mut self, inode: &F2fsInode) -> Result<Vec<(Vec<u8>, u32)>> {
        let mut out = Vec::new();
        if inode.inline_dir() {
            let capacity = (inode.count - 1) * 4;
            let entries = capacity * 8 / 153;
            let start = INODE_ADDR_OFFSET + (inode.extra + 1) * 4;
            let data = inode.node[start..start + capacity].to_vec();
            out.extend(parse_dentries(&data, entries)?);
        } else {
            let data = self.file_data(inode)?;
            for block in data.chunks(BLOCK_SIZE) {
                if block.len() != BLOCK_SIZE { continue; }
                out.extend(parse_dentries(block, 214)?);
            }
        }
        Ok(out)
    }

    pub fn directory(&mut self, inode: &F2fsInode) -> Result<Vec<(Vec<u8>, u32)>> {
        if !inode.is_dir() { return Err(CoreError::format("目录项指向非目录")); }
        let r = self.dentries(inode)?;
        Ok(r)
    }

    pub fn read_link(&mut self, inode: &F2fsInode) -> Result<Vec<u8>> {
        self.file_data(inode)
    }

    pub fn write_file(&mut self, inode: &F2fsInode, output: &Path) -> Result<()> {
        let data = self.file_data(inode)?;
        let mut out = OpenOptions::new().write(true).create(true).truncate(true).open(output)?;
        out.write_all(&data)?;
        Ok(())
    }
}

fn parse_dentries(data: &[u8], entries: usize) -> Result<Vec<(Vec<u8>, u32)>> {
    let bitmap_size = (entries + 7) / 8;
    let entry_start = data.len().checked_sub(entries * 19).ok_or_else(|| CoreError::format("目录布局无效"))?;
    let names_start = entry_start + entries * 11;
    if entry_start < bitmap_size { return Err(CoreError::format("目录布局无效")); }
    let mut out = Vec::new();
    let mut index = 0usize;
    while index < entries {
        if data[index / 8] & (1 << (index % 8)) == 0 { index += 1; continue; }
        let offset = entry_start + index * 11;
        let nid = u32at(data, offset + 4);
        let length = u16at(data, offset + 8) as usize;
        let slots = (length + 7) / 8;
        if nid == 0 || !(1..=255).contains(&length) || index + slots > entries {
            return Err(CoreError::format("F2FS 目录项无效"));
        }
        let name = &data[names_start + index * 8..names_start + index * 8 + length];
        if name.contains(&b'/') || name.contains(&b'\0') { return Err(CoreError::format("F2FS 文件名无效")); }
        if name != b"." && name != b".." { out.push((name.to_vec(), nid)); }
        index += slots;
    }
    Ok(out)
}

/// 提取 F2FS 镜像到目录
pub fn extract_f2fs(image: &Path, output_dir: &Path) -> Result<usize> {
    let mut fs = F2fsFs::open(image)?;
    let root = fs.inode(fs.root_ino)?;
    if !root.is_dir() { return Err(CoreError::format("F2FS root 不是目录")); }
    std::fs::create_dir_all(output_dir)?;
    let mut visited: HashSet<u32> = HashSet::new();
    visited.insert(fs.root_ino);
    let mut pending = vec![(fs.root_ino, output_dir.to_path_buf())];
    let mut count = 0usize;
    while let Some((dir_nid, dest)) = pending.pop() {
        let dir = fs.inode(dir_nid)?;
        let entries = fs.directory(&dir)?;
        for (name_bytes, nid) in entries {
            let name = String::from_utf8_lossy(&name_bytes).into_owned();
            if name.contains('/') || name.contains('\0') { continue; }
            let inode = match fs.inode(nid) { Ok(i) => i, Err(_) => continue };
            let path = dest.join(&name);
            if inode.is_dir() {
                if !visited.insert(nid) { continue; }
                if std::fs::create_dir(&path).is_err() { continue; }
                pending.push((nid, path));
            } else if inode.is_file() {
                let r = fs.write_file(&inode, &path);
                if r.is_ok() { count += 1; }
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
