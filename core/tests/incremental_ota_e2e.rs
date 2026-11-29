//! 增量 OTA 端到端测试：SOURCE_COPY / BSDIFF 操作
use imageplafrom_core::image::payload::{extract_partition_diff, Extent, InstallOperation, PartitionInfo, PayloadManifest};
use tempfile::tempdir;
use std::fs;

fn op(op_type: u64, src: Vec<Extent>, dst: Vec<Extent>) -> InstallOperation {
    InstallOperation {
        op_type, data_offset: 0, data_length: 0,
        src_extents: src, dst_extents: dst, data_sha256: vec![],
    }
}

#[test]
fn test_source_copy() {
    let dir = tempdir().unwrap();
    let old = dir.path().join("old.img");
    let out = dir.path().join("new.img");
    let payload = dir.path().join("payload.bin");
    // dummy payload 文件（SOURCE_COPY 不读 payload 数据区）
    fs::write(&payload, b"CrAUdummy").unwrap();
    // 旧镜像 8KB：块0=AA, 块1=BB
    let mut old_data = vec![0xAAu8; 4096];
    old_data.extend(vec![0xBBu8; 4096]);
    fs::write(&old, &old_data).unwrap();

    let manifest = PayloadManifest { block_size: 4096, data_offset: 0, partitions: vec![] };
    let part = PartitionInfo {
        name: "system".into(), size: 8192, hash: vec![],
        operations: vec![
            // 把旧块1(BB) 复制到新块0
            op(4, vec![Extent{start_block:1,num_blocks:1}], vec![Extent{start_block:0,num_blocks:1}]),
            // 把旧块0(AA) 复制到新块1
            op(4, vec![Extent{start_block:0,num_blocks:1}], vec![Extent{start_block:1,num_blocks:1}]),
        ],
    };
    extract_partition_diff(&payload, &manifest, &part, &old, &out).unwrap();
    let result = fs::read(&out).unwrap();
    assert_eq!(&result[..4096], &[0xBBu8; 4096]);
    assert_eq!(&result[4096..], &[0xAAu8; 4096]);
}


/// 构造一个 BSDF2 patch (alg=none)，把 old 数据按 bspatch 规则变成 target
fn make_bsdf2_patch(old: &[u8], target: &[u8]) -> Vec<u8> {
    // 控制三元组: (add_len, copy_len, seek_delta)
    // 这里最简单：add=target.len() (diff存target, extra全0), copy=0, seek=0
    let mut patch = Vec::new();
    patch.extend_from_slice(b"BSDF2\x00");  // 6 字节 magic
    patch.extend_from_slice(&[0, 0, 0]);     // alg: ctrl/diff/extra 全 none
    let add_len = target.len() as i64;
    let mut ctrl = Vec::new();
    for v in [add_len, 0i64, 0i64] {
        let mut enc = [0u8; 8];
        let mut val = v as u64;
        for i in 0..8 { enc[i] = (val & 0x7F) as u8; val >>= 7; }
        ctrl.extend_from_slice(&enc);
    }
    // len 字段用同样的 8 字节编码
    for len in [ctrl.len() as i64, target.len() as i64, target.len() as i64] {
        let mut enc = [0u8; 8];
        let mut val = len as u64;
        for i in 0..8 { enc[i] = (val & 0x7F) as u8; val >>= 7; }
        patch.extend_from_slice(&enc);
    }
    patch.extend_from_slice(&ctrl);
    patch.extend_from_slice(target); // diff = target 值
    patch.extend(vec![0u8; target.len()]); // extra = 0
    let _ = old;
    patch
}

#[test]
fn test_bsdiff_operation() {
    let dir = tempdir().unwrap();
    let old = dir.path().join("old.img");
    let out = dir.path().join("new.img");
    let payload = dir.path().join("payload.bin");
    fs::write(&old, vec![0x00u8; 4096]).unwrap(); // old 块全0

    // 目标：新块 = "hello world" + 补零到 4096
    let mut target = b"hello world".to_vec();
    target.resize(4096, 0);
    let patch = make_bsdf2_patch(&vec![0u8;4096], &target);

    // payload 文件：CrAU + dummy header + patch 数据（data_offset 指向 patch）
    // extract_partition_diff 会从 data_offset + op.data_offset 读 patch
    let mut payload_data = vec![0u8; 16]; // 前16字节占位（data_offset=16）
    payload_data.extend_from_slice(&patch);
    fs::write(&payload, &payload_data).unwrap();

    let manifest = PayloadManifest { block_size: 4096, data_offset: 16, partitions: vec![] };
    let part = PartitionInfo {
        name: "vendor".into(), size: 4096, hash: vec![],
        operations: vec![InstallOperation {
            op_type: 5, // SOURCE_BSDIFF
            data_offset: 0, data_length: patch.len() as u64,
            src_extents: vec![Extent{start_block:0,num_blocks:1}],
            dst_extents: vec![Extent{start_block:0,num_blocks:1}],
            data_sha256: vec![],
        }],
    };
    extract_partition_diff(&payload, &manifest, &part, &old, &out).unwrap();
    let result = fs::read(&out).unwrap();
    assert_eq!(&result[..11], b"hello world");
}
