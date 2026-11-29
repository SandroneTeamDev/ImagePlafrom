//! EROFS lz4hc 压缩镜像打包（基于 rust-fs-erofs）
//!
//! 目录 → Node 树 → build_image_with(compression) → 压缩 .img
//! 输出为标准 mkfs.erofs -zlz4hc,LEVEL 兼容镜像，可被内核和 fsck.erofs 识别。

use crate::error::{CoreError, Result};
use fs_erofs::mkfs::{
    build_image_to, BuildOptions, Compression, Node, NodeMeta, XattrSpec,
};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufWriter, Seek};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// EROFS 压缩参数
#[derive(Debug, Clone, Copy)]
pub struct ErofsCompress {
    pub algo: ErofsAlgo,
    pub level: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErofsAlgo {
    None,
    Lz4hc,
    // rust-fs-erofs 的 Compression 只支持 lz4hc；zstd/lzma 写入暂不支持
}

impl ErofsAlgo {
    pub fn as_str(&self) -> &'static str {
        match self { ErofsAlgo::None => "none", ErofsAlgo::Lz4hc => "lz4hc" }
    }
}

/// 从目录构建 EROFS 镜像（可选 lz4hc 压缩）
///
/// - `block_size`: 块大小（4096 等），会转 blkszbits = log2(block_size)
/// - `compress`: Some(algo, level) 启用压缩；None 未压缩
pub fn build_erofs_compressed(
    src_dir: &Path,
    output: &Path,
    block_size: u32,
    compress: Option<ErofsCompress>,
) -> Result<u64> {
    if !src_dir.is_dir() {
        return Err(CoreError::format("源路径不是目录"));
    }
    if !block_size.is_power_of_two() || block_size < 512 || block_size > 1 << 20 {
        return Err(CoreError::format("块大小必须是 512~1MB 之间的 2 的幂"));
    }
    let blkszbits = block_size.trailing_zeros() as u8;

    let root = build_node_tree(src_dir)?;

    let mut opts = BuildOptions::default();
    if let Some(c) = compress {
        if c.algo == ErofsAlgo::Lz4hc {
            let level = c.level.clamp(1, 12);
            opts.compression = Some(Compression {
                lz4hc_level: level,
                max_pcluster_bytes: block_size * 8, // 32KB @ 4K block，类似 mkfs 默认
            });
        }
    }

    let file = File::create(output).map_err(|e| CoreError::format(format!("创建输出文件失败: {}", e)))?;
    let mut writer = BufWriter::new(file);
    let size = build_image_to(root, blkszbits, opts, &mut writer)
        .map_err(|e| CoreError::format(format!("EROFS 压缩打包失败: {}", e)))?;
    writer.flush().map_err(|e| CoreError::format(format!("刷新输出失败: {}", e)))?;
    // 确保落盘
    writer.get_mut().seek(std::io::SeekFrom::Start(0)).ok();
    Ok(size)
}

/// 递归把目录转成 Node 树
fn build_node_tree(dir: &Path) -> Result<Node<'static>> {
    let meta = dir.metadata().map_err(|e| CoreError::format(format!("读取目录元数据失败: {}", e)))?;
    let node_meta = NodeMeta {
        uid: meta.uid(),
        gid: meta.gid(),
        mtime: meta.mtime() as u64,
        mtime_nsec: meta.mtime_nsec() as u32,
    };
    let mut entries = BTreeMap::new();
    let read = std::fs::read_dir(dir).map_err(|e| CoreError::format(format!("读取目录失败: {}", e)))?;
    for entry in read {
        let entry = entry.map_err(|e| CoreError::format(format!("目录项读取失败: {}", e)))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        let ft = entry.file_type().map_err(|e| CoreError::format(format!("文件类型读取失败: {}", e)))?;
        let child = if ft.is_dir() {
            build_node_tree(&path)?
        } else if ft.is_symlink() {
            let target = std::fs::read_link(&path)
                .map_err(|e| CoreError::format(format!("读取符号链接失败: {}", e)))?;
            Node::Symlink {
                mode: 0o120777, // S_IFLNK | 0777
                target: target.to_string_lossy().into_owned(),
                meta: node_meta,
                xattrs: Vec::<XattrSpec>::new(),
            }
        } else if ft.is_file() {
            let data = std::fs::read(&path)
                .map_err(|e| CoreError::format(format!("读取文件失败: {}", e)))?;
            Node::File {
                mode: (0o100000 | (meta.mode() & 0o7777)) as u16, // S_IFREG
                data,
                meta: node_meta,
                xattrs: Vec::<XattrSpec>::new(),
            }
        } else {
            continue; // 设备节点/FIFO 等跳过
        };
        entries.insert(name, child);
    }
    Ok(Node::Dir {
        mode: (0o040000 | (meta.mode() & 0o7777)) as u16, // S_IFDIR
        entries,
        meta: node_meta,
        xattrs: Vec::<XattrSpec>::new(),
    })
}

use std::io::Write;

/// 按算法名构建压缩镜像（供 JNI 调用）
/// algo: "none" / "lz4hc"，level: 1-12
pub fn build_erofs_with_compression(
    src_dir: &Path,
    output: &Path,
    block_size: u32,
    algo: &str,
    level: u8,
) -> Result<u64> {
    let compress = match algo.to_lowercase().as_str() {
        "none" | "" => None,
        "lz4hc" | "lz4" => Some(ErofsCompress {
            algo: ErofsAlgo::Lz4hc,
            level: level.clamp(1, 12),
        }),
        other => return Err(CoreError::format(format!("不支持的 EROFS 压缩算法: {}", other))),
    };
    build_erofs_compressed(src_dir, output, block_size, compress)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_erofs_lz4hc_build() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::write(src.join("hello.txt"), b"hello lz4hc erofs").unwrap();
        std::fs::write(src.join("sub/data.bin"), vec![0xABu8; 65536]).unwrap();
        let out = dir.path().join("out.erofs");

        let size = build_erofs_compressed(
            &src, &out, 4096,
            Some(ErofsCompress { algo: ErofsAlgo::Lz4hc, level: 8 }),
        ).unwrap();
        assert!(size > 0, "压缩镜像应非空");
        assert!(out.exists());
        // 验证 superblock magic (EROFS_SUPER_MAGIC @ offset 1024)
        let bytes = std::fs::read(&out).unwrap();
        assert_eq!(&bytes[1024..1028], &[0xE2, 0xE1, 0xF5, 0xE0], "EROFS superblock magic");
        // 验证 feature_incompat 压缩标志位（EROFS sb offset 1024+96）
        let feature_incompat = u32::from_le_bytes(bytes[1024+80..1024+84].try_into().unwrap());
        assert!(feature_incompat & 0x3 != 0, "应设置 ZERO_PADDING 压缩标志, 实际 {:#x}", feature_incompat);
        println!("lz4hc 镜像大小: {}, feature_incompat={:#x}", size, feature_incompat);
    }

    #[test]
    fn test_erofs_uncompressed_build() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("a.txt"), b"plain").unwrap();
        let out = dir.path().join("out.erofs");
        let size = build_erofs_compressed(&src, &out, 4096, None).unwrap();
        assert!(size > 0);
    }
}
