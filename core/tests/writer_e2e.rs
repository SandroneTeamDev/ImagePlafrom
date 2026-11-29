//! 文件系统打包端到端：目录 → ext4 img → 目录 往返
#![cfg(feature = "writer")]
use imageplafrom_core::fs::{build_image, extract_ext4, FsType};
use tempfile::tempdir;
use std::fs;

#[test]
fn test_ext4_pack_unpack_roundtrip() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("src");
    let img = dir.path().join("out.img");
    let out = dir.path().join("out_dir");

    fs::create_dir_all(src.join("sub")).unwrap();
    fs::write(src.join("hello.txt"), b"hello from writer").unwrap();
    fs::write(src.join("sub/nested.bin"), vec![0xCDu8; 5000]).unwrap();

    let size = build_image(&src, &img, FsType::Ext4, 4096, 16).unwrap();
    assert!(size > 0);

    let count = extract_ext4(&img, &out).unwrap();
    assert!(count >= 2, "应至少提取 2 个文件，实际 {}", count);
    assert_eq!(fs::read(out.join("hello.txt")).unwrap(), b"hello from writer");
    assert_eq!(fs::read(out.join("sub/nested.bin")).unwrap(), vec![0xCDu8; 5000]);
}

#[test]
fn test_f2fs_pack_unsupported() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("src");
    let img = dir.path().join("out.img");
    fs::create_dir_all(&src).unwrap();
    // EROFS writer 已支持打包，此处只验证 F2FS 仍明确拒绝
    assert!(build_image(&src, &img, FsType::F2fs, 4096, 16).is_err());
}

#[cfg(feature = "writer-erofs")]
#[test]
fn test_erofs_pack_unpack_roundtrip() {
    use imageplafrom_core::fs::{build_erofs_image, extract_erofs};
    let dir = tempdir().unwrap();
    let src = dir.path().join("src");
    let img = dir.path().join("out.erofs");
    let out = dir.path().join("out_dir");

    fs::create_dir_all(src.join("sub")).unwrap();
    fs::write(src.join("hello.txt"), b"hello erofs writer").unwrap();
    fs::write(src.join("sub/nested.bin"), vec![0xEFu8; 3000]).unwrap();
    std::os::unix::fs::symlink("hello.txt", src.join("link")).unwrap();

    let size = build_erofs_image(&src, &img).unwrap();
    assert!(size > 0, "EROFS 镜像应非空");
    println!("EROFS 镜像大小: {}", size);

    let count = extract_erofs(&img, &out).unwrap();
    println!("提取文件数: {}", count);
    assert!(count >= 2, "应至少提取 2 个文件");
    assert_eq!(fs::read(out.join("hello.txt")).unwrap(), b"hello erofs writer");
    assert_eq!(fs::read(out.join("sub/nested.bin")).unwrap(), vec![0xEFu8; 3000]);
}

