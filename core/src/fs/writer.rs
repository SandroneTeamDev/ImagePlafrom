//! 文件系统镜像打包（目录 → .img）
//!
//! 纯 Rust 实现，无外部进程调用。
//! - ext2/3/4：通过 fstool（MIT，纯 Rust）从目录构建
//! - erofs：自研 writer（待实现）
//! - f2fs：社区无纯 Rust writer，明确不支持

use crate::error::{CoreError, Result};
use std::path::Path;

/// 文件系统类型（打包目标）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsType {
    Ext2,
    Ext3,
    Ext4,
    Erofs,
    F2fs,
}

impl FsType {
    pub fn as_str(&self) -> &'static str {
        match self {
            FsType::Ext2 => "ext2",
            FsType::Ext3 => "ext3",
            FsType::Ext4 => "ext4",
            FsType::Erofs => "erofs",
            FsType::F2fs => "f2fs",
        }
    }
}

/// 从目录构建 ext2/3/4 镜像
///
/// - `src_dir`: 源目录（解包后的文件系统树）
/// - `output`: 输出 .img 路径
/// - `fs_type`: Ext2/Ext3/Ext4
/// - `block_size`: 块大小（通常 4096）
/// - `size_mb`: 镜像大小（MB），需足够容纳源目录
#[cfg(feature = "writer")]
pub fn build_ext_image(
    src_dir: &Path,
    output: &Path,
    fs_type: FsType,
    block_size: u32,
    size_mb: u64,
) -> Result<u64> {
    use fstool::block::file::FileBackend;
    use fstool::fs::ext::{Ext, FsKind};

    let kind = match fs_type {
        FsType::Ext2 => FsKind::Ext2,
        FsType::Ext3 => FsKind::Ext3,
        FsType::Ext4 => FsKind::Ext4,
        _ => return Err(CoreError::format("build_ext_image 只接受 ext2/3/4")),
    };
    let mut dev = FileBackend::create(output, size_mb * 1024 * 1024)
        .map_err(|e| CoreError::format(format!("创建镜像文件失败: {}", e)))?;
    Ext::build_from_host_dir(&mut dev, src_dir, kind, block_size)
        .map_err(|e| CoreError::format(format!("构建 ext 镜像失败: {}", e)))?;
    Ok(std::fs::metadata(output)?.len())
}

/// 无 writer feature 时的占位
#[cfg(not(feature = "writer"))]
pub fn build_ext_image(
    _src_dir: &Path,
    _output: &Path,
    _fs_type: FsType,
    _block_size: u32,
    _size_mb: u64,
) -> Result<u64> {
    Err(CoreError::unsupported(
        "文件系统打包需要启用 core 的 'writer' feature（Cargo.toml: features = [\"writer\"]）"
    ))
}

/// 从目录构建 EROFS 镜像（纯 Rust，erofs-builder）
#[cfg(feature = "writer-erofs")]
pub fn build_erofs_image(src_dir: &Path, output: &Path) -> Result<u64> {
    use erofs_builder::{CreateOptions, Writer};
    use std::io::Cursor;

    if !src_dir.is_dir() {
        return Err(CoreError::format("源路径不是目录"));
    }

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| CoreError::format(format!("创建 tokio runtime 失败: {}", e)))?;

    rt.block_on(async {
        let sink: Cursor<Vec<u8>> = Cursor::new(Vec::new());
        let opts = CreateOptions::default();
        let mut writer = Writer::new(sink, opts)
            .await
            .map_err(|e| CoreError::format(format!("EROFS writer 初始化失败: {}", e)))?;

        // 递归遍历源目录（同步 IO，读入内存后交给 async writer）
        write_erofs_tree(&mut writer, src_dir, "")
            .await
            .map_err(|e| CoreError::format(format!("EROFS 打包失败: {}", e)))?;

        let cursor = writer
            .finish()
            .await
            .map_err(|e| CoreError::format(format!("EROFS 镜像收尾失败: {}", e)))?;
        let data = cursor.into_inner();
        std::fs::write(output, &data)?;
        Ok(data.len() as u64)
    })
}

#[cfg(feature = "writer-erofs")]
fn write_erofs_tree<'a, W>(
    writer: &'a mut erofs_builder::Writer<W>,
    dir: &'a Path,
    prefix: &'a str,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = std::io::Result<()>> + Send + 'a>>
where W: tokio::io::AsyncWrite + tokio::io::AsyncSeek + Unpin + Send {
    Box::pin(async move {
    use erofs_builder::InodeMeta;
    use std::io::Cursor;
    use std::os::unix::fs::MetadataExt;

    let mut entries: Vec<_> = std::fs::read_dir(dir)?.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = if prefix.is_empty() { name.clone() } else { format!("{}/{}", prefix, name) };
        let meta = entry.metadata()?;
        let ft = meta.file_type();

        if ft.is_dir() {
            write_erofs_tree(writer, &entry.path(), &path).await?;
        } else if ft.is_file() {
            let data = std::fs::read(entry.path())?;
            let mut im = InodeMeta::reg((meta.mode() & 0o7777) as u16);
            im.mtime = meta.mtime() as u64;
            let mut cursor: Cursor<&[u8]> = Cursor::new(data.as_slice());
            writer.add_file(&path, im, data.len() as u64, &mut cursor).await?;
        } else if ft.is_symlink() {
            let target = std::fs::read_link(entry.path())?;
            let mut im = InodeMeta::symlink();
            im.mtime = meta.mtime() as u64;
            writer.symlink(&path, &target.as_os_str().as_encoded_bytes(), im).await?;
        }
        // 设备节点/FIFO 等跳过（Android 系统镜像一般不含）
    }
        Ok(())
    })
}

/// 无 writer-erofs feature 时的占位
#[cfg(not(feature = "writer-erofs"))]
pub fn build_erofs_image(_src_dir: &Path, _output: &Path) -> Result<u64> {
    Err(CoreError::unsupported(
        "EROFS 打包需要启用 core 的 'writer-erofs' feature"
    ))
}

/// F2FS 打包：自研 mkfs.f2fs 纯 Rust 实现
pub fn build_f2fs_image(src_dir: &Path, output: &Path, size_mb: u64) -> Result<u64> {
    crate::fs::f2fs_writer::build_f2fs_image(src_dir, output, size_mb)
}

/// 自动计算目录大小（MB），用于"自动大小"打包选项
/// 加上 20% 余量和最小 16MB（ext4/f2fs 需要足够元数据空间）
pub fn auto_size_mb(src_dir: &Path) -> Result<u64> {
    fn dir_size(path: &Path) -> u64 {
        let mut total = 0u64;
        if let Ok(entries) = std::fs::read_dir(path) {
            for e in entries.flatten() {
                if let Ok(meta) = e.metadata() {
                    if meta.is_dir() { total += dir_size(&e.path()); }
                    else { total += meta.len(); }
                }
            }
        }
        total
    }
    let bytes = dir_size(src_dir);
    let mb = bytes / 1024 / 1024;
    Ok((mb * 120 / 100).max(16).min(40960)) // 16MB ~ 40GB
}

/// 通用打包入口：按 fs_type 分派
pub fn build_image(
    src_dir: &Path,
    output: &Path,
    fs_type: FsType,
    block_size: u32,
    size_mb: u64,
) -> Result<u64> {
    match fs_type {
        FsType::Ext2 | FsType::Ext3 | FsType::Ext4 => {
            build_ext_image(src_dir, output, fs_type, block_size, size_mb)
        }
        FsType::Erofs => build_erofs_image(src_dir, output),
        FsType::F2fs => build_f2fs_image(src_dir, output, size_mb),
    }
}
