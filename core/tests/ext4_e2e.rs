//! ext4 解包端到端测试：人工构造最小 ext4 镜像
//! 布局：block_size=1024, 1 block/group, 16 inodes/group, inode_size=128
//!   block0=boot, block1=super, block2=group desc, block3=inode bitmap, block4=block bitmap, block5=inode table
//!   block6=root dir data, block7=file data
use imageplafrom_core::fs::ext4::{Ext4Fs, extract_ext4};
use std::fs;
use tempfile::tempdir;

const BS: usize = 1024;
fn u16le(b: &mut [u8], o: usize, v: u16) { b[o..o+2].copy_from_slice(&v.to_le_bytes()); }
fn u32le(b: &mut [u8], o: usize, v: u32) { b[o..o+4].copy_from_slice(&v.to_le_bytes()); }

fn make_ext4(path: &std::path::Path) {
    let mut img = vec![0u8; BS * 32];
    // superblock @ 1024
    let sb = 1024;
    u32le(&mut img, sb+0, 16);      // inodes_count
    u32le(&mut img, sb+4, 16);      // blocks_count_lo
    u32le(&mut img, sb+20, 1);      // first_data_block
    u32le(&mut img, sb+24, 0);      // log_block_size -> 1024
    u32le(&mut img, sb+32, 16);     // blocks_per_group
    u32le(&mut img, sb+40, 16);     // inodes_per_group
    u16le(&mut img, sb+0x38, 0xEF53); // magic
    u32le(&mut img, sb+0x4C, 1);    // rev_level >= 1
    u16le(&mut img, sb+0x58, 128);  // inode_size
    u32le(&mut img, sb+0x5C, 0);       // compat
    u32le(&mut img, sb+0x60, 0x42);    // incompat = FILETYPE | EXTENTS
    // group desc @ block 2 = 2048
    u32le(&mut img, 2048+8, 5);     // inode_table block

    // inode table @ block 5 = 5120, inode 2 (root) at index 1 -> 5120+128
    let root = 5120 + 128;
    u16le(&mut img, root+0, 0x41ED); // mode = dir 0755
    u32le(&mut img, root+4, 60);     // size = 60 (one dirent block used partially)
    u32le(&mut img, root+32, 0x80000); // EXTENTS_FL
    // extent header in i_block @ root+0x28
    let ib = root + 0x28;
    u16le(&mut img, ib, 0xF30A);     // extent magic
    u16le(&mut img, ib+2, 1);        // entries
    u16le(&mut img, ib+4, 1);        // max
    u16le(&mut img, ib+6, 0);        // depth=0
    // extent: logical=0, length=1, start=6
    u32le(&mut img, ib+12, 0);
    u16le(&mut img, ib+16, 1);
    u16le(&mut img, ib+18, 0);
    u32le(&mut img, ib+20, 6);

    // root dir data @ block 6 = 6144
    // "." entry
    let d = 6144;
    u32le(&mut img, d, 2);
    u16le(&mut img, d+4, 12);
    img[d+6] = 1; img[d+7] = 0x02; // name_len=1, filetype=dir
    img[d+8] = b'.';
    // ".." entry
    u32le(&mut img, d+12, 2);
    u16le(&mut img, d+16, 12);
    img[d+18] = 2; img[d+19] = 0x02;
    img[d+20] = b'.'; img[d+21] = b'.';
    // "hello.txt" entry -> inode 3
    u32le(&mut img, d+24, 3);
    u16le(&mut img, d+28, BS as u16 - 24); // rec_len 覆盖到块尾（pos=24）
    img[d+30] = 9; img[d+31] = 0x01; // name_len=9, filetype=reg
    img[d+32..d+41].copy_from_slice(b"hello.txt");

    // inode 3 (file) @ index 2 -> 5120+256
    let fi = 5120 + 256;
    u16le(&mut img, fi+0, 0x81A4);   // mode = reg 0644
    u32le(&mut img, fi+4, 5);        // size = 5 ("world")
    u32le(&mut img, fi+32, 0x80000); // EXTENTS_FL
    let fib = fi + 0x28;
    u16le(&mut img, fib, 0xF30A);
    u16le(&mut img, fib+2, 1);
    u16le(&mut img, fib+4, 1);
    u16le(&mut img, fib+6, 0);
    u32le(&mut img, fib+12, 0);
    u16le(&mut img, fib+16, 1);
    u16le(&mut img, fib+18, 0);
    u32le(&mut img, fib+20, 7);      // data @ block 7

    // file data @ block 7 = 7168
    img[7168..7173].copy_from_slice(b"world");

    fs::write(path, &img).unwrap();
}

#[test]
fn test_ext4_read_inode_and_dir() {
    let dir = tempdir().unwrap();
    let img = dir.path().join("test.ext4");
    make_ext4(&img);
    let mut fs = Ext4Fs::open(&img).unwrap();
    let root = fs.read_inode(2).unwrap();
    assert!(root.is_dir());
    assert_eq!(root.size, 60);
    let entries = fs.iter_dir(&root).unwrap();
    assert_eq!(entries.len(), 1, "应有一个 hello.txt（. 和 .. 被过滤）");
    assert_eq!(entries[0].0, b"hello.txt");
    let file = fs.read_inode(3).unwrap();
    assert!(file.is_file());
    assert_eq!(file.size, 5);
}

#[test]
fn test_ext4_extract_tree() {
    let dir = tempdir().unwrap();
    let img = dir.path().join("test.ext4");
    let out = dir.path().join("out");
    make_ext4(&img);
    let count = extract_ext4(&img, &out).unwrap();
    assert_eq!(count, 1);
    assert_eq!(fs::read(out.join("hello.txt")).unwrap(), b"world");
}
