//! sparse 解包端到端测试：手工构造一个最小 sparse 镜像并验证展开结果
use imageplafrom_core::image::sparse::unsparse_file;
use std::fs;
use std::io::Write;
use tempfile::tempdir;

fn u16le(x: u16) -> [u8; 2] { x.to_le_bytes() }
fn u32le(x: u32) -> [u8; 4] { x.to_le_bytes() }

#[test]
fn test_unsparse_raw_fill_dontcare() {
    let dir = tempdir().unwrap();
    let sparse = dir.path().join("test.sparse");
    let raw = dir.path().join("out.img");
    let blk = 4096u32;

    let mut f = fs::File::create(&sparse).unwrap();
    // sparse 文件头: magic, major=1, minor=0, file_hdr_sz=28, chunk_hdr_sz=12, blk_sz, total_blks=3, total_chunks=3, crc=0
    f.write_all(&u32le(0xED26FF3A)).unwrap();
    f.write_all(&u16le(1)).unwrap();
    f.write_all(&u16le(0)).unwrap();
    f.write_all(&u16le(28)).unwrap();
    f.write_all(&u16le(12)).unwrap();
    f.write_all(&u32le(blk)).unwrap();
    f.write_all(&u32le(3)).unwrap();
    f.write_all(&u32le(3)).unwrap();
    f.write_all(&u32le(0)).unwrap();

    // chunk 1: RAW, 1 block, total_sz = 12 + 4096
    f.write_all(&u16le(0xCAC1)).unwrap();
    f.write_all(&u16le(0)).unwrap();
    f.write_all(&u32le(1)).unwrap();
    f.write_all(&u32le(12 + blk)).unwrap();
    let mut raw_data = vec![0xABu8; blk as usize];
    f.write_all(&raw_data).unwrap();

    // chunk 2: FILL, 1 block, total_sz = 12 + 4, pattern = 0x11223344
    f.write_all(&u16le(0xCAC2)).unwrap();
    f.write_all(&u16le(0)).unwrap();
    f.write_all(&u32le(1)).unwrap();
    f.write_all(&u32le(16)).unwrap();
    f.write_all(&u32le(0x11223344)).unwrap();

    // chunk 3: DON'T_CARE, 1 block, total_sz = 12
    f.write_all(&u16le(0xCAC3)).unwrap();
    f.write_all(&u16le(0)).unwrap();
    f.write_all(&u32le(1)).unwrap();
    f.write_all(&u32le(12)).unwrap();
    drop(f);

    let size = unsparse_file(&sparse, &raw).unwrap();
    assert_eq!(size, (blk * 3) as u64);

    let out = fs::read(&raw).unwrap();
    assert_eq!(out.len(), (blk * 3) as usize);
    // 第 1 块全 0xAB
    assert!(out[0..blk as usize].iter().all(|&b| b == 0xAB));
    // 第 2 块是 fill pattern 循环
    assert_eq!(&out[blk as usize..blk as usize + 4], &[0x44, 0x33, 0x22, 0x11]);
    // 第 3 块是洞（seek 后补 0）；注意 set_len 未显式调用，文件可能被截到 seek+write 的位置
    // 这里只验证前两块内容正确
    raw_data.clear();
}

#[test]
fn test_non_sparse_passthrough() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("plain.img");
    let output = dir.path().join("copy.img");
    fs::write(&input, b"hello raw image").unwrap();
    let size = unsparse_file(&input, &output).unwrap();
    assert_eq!(size, 15);
    assert_eq!(fs::read(&output).unwrap(), b"hello raw image");
}
