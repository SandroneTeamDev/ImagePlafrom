//! raw → sparse → raw 往返测试
use imageplafrom_core::image::sparse::{sparse_file, unsparse_file, is_sparse};
use tempfile::tempdir;
use std::fs;

#[test]
fn test_raw_sparse_roundtrip() {
    let dir = tempdir().unwrap();
    let raw = dir.path().join("in.img");
    let sparse = dir.path().join("out.sparse");
    let raw2 = dir.path().join("out.img");
    const BS: usize = 4096;

    // 构造：块0 全0(DONTCARE) + 块1-2 填充0xAA(FILL) + 块3 随机(RAW) + 块4 全0
    let mut data = vec![0u8; BS];
    data.extend(std::iter::repeat(0xAAu8).take(BS * 2));
    for i in 0..BS { data.push((i % 251) as u8); }
    data.extend(vec![0u8; BS]);
    fs::write(&raw, &data).unwrap();

    let sparse_size = sparse_file(&raw, &sparse, BS as u32).unwrap();
    assert!(is_sparse(&sparse).unwrap());
    assert!(sparse_size < data.len() as u64, "sparse 应比 raw 小");

    let size = unsparse_file(&sparse, &raw2).unwrap();
    assert_eq!(size, data.len() as u64);
    let restored = fs::read(&raw2).unwrap();
    assert_eq!(restored, data, "往返后数据应完全一致");
}
