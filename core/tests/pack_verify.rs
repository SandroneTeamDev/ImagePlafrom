//! 打包功能综合验证：覆盖各种边界情况
use imageplafrom_core::image::sparse::{sparse_file, unsparse_file, is_sparse};
use imageplafrom_core::dat::{img2sdat, sdat2img, compress_br, decompress_br};
use tempfile::tempdir;
use std::fs;

fn roundtrip_sparse(data: &[u8], bs: u32, label: &str) {
    let dir = tempdir().unwrap();
    let raw = dir.path().join("in.img");
    let sp = dir.path().join("out.sparse");
    let out = dir.path().join("out.img");
    fs::write(&raw, data).unwrap();
    sparse_file(&raw, &sp, bs).unwrap();
    assert!(is_sparse(&sp).unwrap());
    unsparse_file(&sp, &out).unwrap();
    let restored = fs::read(&out).unwrap();
    // 补齐到块对齐后比较
    let mut expected = data.to_vec();
    let align = bs as usize;
    if expected.len() % align != 0 { expected.resize((expected.len() + align - 1) / align * align, 0); }
    assert_eq!(restored, expected, "sparse 往返失败: {}", label);
}

#[test]
fn test_sparse_edge_cases() {
    // 空文件
    roundtrip_sparse(b"", 4096, "空文件");
    // 不足一块
    roundtrip_sparse(b"hello", 4096, "小文件");
    // 整块全零
    roundtrip_sparse(&vec![0u8; 4096], 4096, "全零块");
    // 整块填充
    roundtrip_sparse(&vec![0x5Au8; 4096], 4096, "填充块");
    // 混合 + 非整块尾部
    let mut d = vec![0u8; 4096];
    d.extend(vec![0x11u8; 4096]);
    d.extend((0..1000).map(|i| (i % 256) as u8));
    roundtrip_sparse(&d, 4096, "混合非对齐");
    // 不同块大小
    roundtrip_sparse(&vec![0x33u8; 2048], 2048, "2048块");
}

fn roundtrip_dat(data: &[u8], label: &str) {
    let dir = tempdir().unwrap();
    let img = dir.path().join("in.img");
    let dat = dir.path().join("x.new.dat");
    let list = dir.path().join("x.transfer.list");
    let out = dir.path().join("out.img");
    let br = dir.path().join("x.new.dat.br");
    let dat2 = dir.path().join("x.dec.dat");
    fs::write(&img, data).unwrap();
    img2sdat(&img, &list, &dat).unwrap();
    sdat2img(&list, &dat, &out).unwrap();
    let mut expected = data.to_vec();
    if expected.len() % 4096 != 0 { expected.resize((expected.len() + 4095) / 4096 * 4096, 0); }
    assert_eq!(fs::read(&out).unwrap(), expected, "dat 往返失败: {}", label);
    // br 往返
    compress_br(&dat, &br, 5).unwrap();
    decompress_br(&br, &dat2).unwrap();
    assert_eq!(fs::read(&dat2).unwrap(), fs::read(&dat).unwrap(), "br 往返失败: {}", label);
}

#[test]
fn test_dat_edge_cases() {
    roundtrip_dat(b"", "空文件");
    roundtrip_dat(b"x", "1字节");
    roundtrip_dat(&vec![0u8; 4096], "全零");
    roundtrip_dat(&vec![0xABu8; 4096 * 3], "3块填充");
    let mut d = vec![0u8; 4096];
    d.extend((0..5000).map(|i| (i * 7 % 256) as u8));
    roundtrip_dat(&d, "混合非对齐");
}
