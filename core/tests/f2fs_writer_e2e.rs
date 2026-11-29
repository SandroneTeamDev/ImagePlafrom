//! F2FS 打包端到端：目录 → f2fs img → 目录 往返
use imageplafrom_core::fs::{build_f2fs_image, extract_f2fs};
use tempfile::tempdir;
use std::fs;

#[test]
fn test_f2fs_pack_unpack_roundtrip() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("src");
    let img = dir.path().join("out.f2fs");
    let out = dir.path().join("out_dir");

    fs::create_dir_all(src.join("sub")).unwrap();
    fs::write(src.join("hello.txt"), b"hello f2fs writer").unwrap();
    fs::write(src.join("sub/nested.bin"), vec![0xABu8; 5000]).unwrap();

    let size = build_f2fs_image(&src, &img, 64).unwrap();
    assert!(size > 0);
    println!("F2FS 镜像大小: {}", size);

    let count = extract_f2fs(&img, &out).unwrap();
    println!("提取文件数: {}", count);
    assert!(count >= 2, "应至少提取 2 个文件，实际 {}", count);
    assert_eq!(fs::read(out.join("hello.txt")).unwrap(), b"hello f2fs writer");
    assert_eq!(fs::read(out.join("sub/nested.bin")).unwrap(), vec![0xABu8; 5000]);
}
