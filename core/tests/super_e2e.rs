//! super.img / LP metadata 端到端测试：人工构造最小 LP 镜像
use imageplafrom_core::superimg::{read_lp_metadata, unpack_super, LpExtent};
use sha2::{Digest, Sha256};
use std::fs;
use tempfile::tempdir;

fn put_u32(buf: &mut [u8], off: usize, v: u32) { buf[off..off+4].copy_from_slice(&v.to_le_bytes()); }
fn put_u64(buf: &mut [u8], off: usize, v: u64) { buf[off..off+8].copy_from_slice(&v.to_le_bytes()); }

/// 构造一个最小 super.img：
/// - offset 4096: geometry (magic=0x616C4467, max_size=4096, slots=1)
/// - offset 4096+8192 = 12288: metadata header + tables (1 extent, 1 partition "system_a")
#[test]
fn test_read_lp_metadata() {
    let dir = tempdir().unwrap();
    let img = dir.path().join("super.img");
    const GEO_OFF: usize = 4096;
    const META_OFF: usize = GEO_OFF + 8192; // reserved + 2*geometry_size
    const HEADER_SIZE: usize = 128;
    const EXT_OFF: usize = 0;    // extent table 相对 tables 起始
    const PART_OFF: usize = 32;  // partition table 相对 tables 起始
    let mut data = vec![0u8; META_OFF + 4096];

    // --- geometry (52 字节) ---
    put_u32(&mut data, GEO_OFF, 0x616C4467);       // magic
    put_u32(&mut data, GEO_OFF + 40, 4096);        // max_size
    put_u32(&mut data, GEO_OFF + 44, 1);           // slot_count

    // --- extent table (24 字节) ---
    // 1 extent: num_sectors=8 (4096 bytes), LINEAR, target_data=100 (sector) => file offset 51200
    let ext = META_OFF + HEADER_SIZE + EXT_OFF;
    put_u64(&mut data, ext, 8);                    // num_sectors
    put_u32(&mut data, ext + 8, 0);                // LINEAR
    put_u64(&mut data, ext + 12, 100);             // target_data (sector)
    put_u32(&mut data, ext + 20, 0);               // target_source

    // --- partition table (52 字节) ---
    let part = META_OFF + HEADER_SIZE + PART_OFF;
    data[part..part+8].copy_from_slice(b"system_a"); // name
    put_u32(&mut data, part + 36, 0);              // first_extent
    put_u32(&mut data, part + 40, 1);              // num_extents

    // --- tables checksum: offset 48 in header ---
    let tables_start = META_OFF + HEADER_SIZE;
    let tables = &data[tables_start..tables_start + 84]; // 32 + 52
    let tables_sum = Sha256::digest(tables);
    data[META_OFF+48..META_OFF+80].copy_from_slice(&tables_sum);

    // --- header (128 字节) ---
    put_u32(&mut data, META_OFF, 0x414C5030);      // magic
    put_u32(&mut data, META_OFF + 8, HEADER_SIZE as u32);
    put_u32(&mut data, META_OFF + 44, 84);         // tables_size
    put_u32(&mut data, META_OFF + 80, PART_OFF as u32);   // part_offset
    put_u32(&mut data, META_OFF + 84, 1);          // part_num
    put_u32(&mut data, META_OFF + 88, 52);         // part_entry_size
    put_u32(&mut data, META_OFF + 92, EXT_OFF as u32);    // ext_offset
    put_u32(&mut data, META_OFF + 96, 1);          // ext_num
    put_u32(&mut data, META_OFF + 100, 24);        // ext_entry_size
    // header checksum: [12..44] 置零后 sha256
    let mut hsal = data[META_OFF..META_OFF+HEADER_SIZE].to_vec();
    hsal[12..44].fill(0);
    let hsum = Sha256::digest(&hsal);
    data[META_OFF+12..META_OFF+44].copy_from_slice(&hsum);

    // 填入 extent 指向的实际数据
    let file_off = 100 * 512;
    if file_off + 4096 > data.len() { data.resize(file_off + 4096, 0); }
    for i in 0..4096 { data[file_off + i] = 0x5A; }

    fs::write(&img, &data).unwrap();
    let meta = read_lp_metadata(&img).unwrap().expect("应解析出 metadata");
    assert_eq!(meta.partitions.len(), 1);
    let p = &meta.partitions[0];
    assert_eq!(p.name, "system_a");
    assert_eq!(p.extents.len(), 1);
    assert_eq!(p.extents[0], LpExtent { num_sectors: 8, target_type: 0, target_data: 100, target_source: 0 });
    assert_eq!(p.num_bytes(), 4096);

    // 提取
    let out = dir.path().join("out");
    let files = unpack_super(&img, &out, None).unwrap();
    assert_eq!(files.len(), 1);
    let extracted = fs::read(&files[0]).unwrap();
    assert_eq!(extracted.len(), 4096);
    assert!(extracted.iter().all(|&b| b == 0x5A));
}
