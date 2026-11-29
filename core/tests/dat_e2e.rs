//! dat/br 解打包端到端测试：img → dat → img 与 img → dat → br → img 往返
use imageplafrom_core::dat::{img2sdat, sdat2img, compress_br, decompress_br, parse_transfer_list};
use tempfile::tempdir;
use std::fs;

/// 构造一个非整块对齐的测试镜像（验证尾部补零）
fn make_test_img(path: &std::path::Path) -> Vec<u8> {
    let mut data = Vec::new();
    // 1.5 块：4096 字节 0xAA + 2048 字节 0xBB
    data.extend(std::iter::repeat(0xAAu8).take(4096));
    data.extend(std::iter::repeat(0xBBu8).take(2048));
    fs::write(path, &data).unwrap();
    data
}

#[test]
fn test_img_dat_roundtrip() {
    let dir = tempdir().unwrap();
    let img = dir.path().join("system.img");
    let dat = dir.path().join("system.new.dat");
    let list = dir.path().join("system.transfer.list");
    let out = dir.path().join("restored.img");

    let original = make_test_img(&img);
    let blocks = img2sdat(&img, &list, &dat).unwrap();
    assert_eq!(blocks, 2, "1.5 块应向上取整为 2 块");

    // 验证 transfer.list 内容
    let text = fs::read_to_string(&list).unwrap();
    let parsed = parse_transfer_list(&text).unwrap();
    assert_eq!(parsed.version, 4);
    assert_eq!(parsed.total_blocks, 2);
    assert_eq!(parsed.commands.len(), 1);

    let size = sdat2img(&list, &dat, &out).unwrap();
    assert_eq!(size, 8192, "还原后应为 2 块 = 8192 字节");

    let restored = fs::read(&out).unwrap();
    assert_eq!(&restored[..4096], &original[..4096], "第一块应一致");
    assert_eq!(&restored[4096..6144], &original[4096..], "有效数据应一致");
    assert!(restored[6144..].iter().all(|&b| b == 0), "尾部应补零");
}

#[test]
fn test_img_dat_br_roundtrip() {
    let dir = tempdir().unwrap();
    let img = dir.path().join("vendor.img");
    let dat = dir.path().join("vendor.new.dat");
    let list = dir.path().join("vendor.transfer.list");
    let br = dir.path().join("vendor.new.dat.br");
    let dat2 = dir.path().join("vendor.dec.dat");
    let out = dir.path().join("restored.img");

    let original = make_test_img(&img);
    img2sdat(&img, &list, &dat).unwrap();
    let br_size = compress_br(&dat, &br, 6).unwrap();
    assert!(br_size > 0);

    decompress_br(&br, &dat2).unwrap();
    let dat_bytes = fs::read(&dat).unwrap();
    let dat2_bytes = fs::read(&dat2).unwrap();
    assert_eq!(dat_bytes, dat2_bytes, "brotli 解压后 dat 应完全一致");

    sdat2img(&list, &dat2, &out).unwrap();
    let restored = fs::read(&out).unwrap();
    assert_eq!(&restored[..original.len()], &original[..], "往返后有效数据应一致");
}

#[test]
fn test_transfer_list_zero_command() {
    let dir = tempdir().unwrap();
    let list = dir.path().join("test.transfer.list");
    let dat = dir.path().join("test.new.dat");
    let out = dir.path().join("out.img");

    // version 4, total 2 blocks, 一条 zero 命令覆盖 [0,2)
    fs::write(&list, "4\n2\n0\n0\nzero 1,0,2\n").unwrap();
    // new.dat 可以为空（zero 命令不读数据）
    fs::write(&dat, b"").unwrap();

    let size = sdat2img(&list, &dat, &out).unwrap();
    assert_eq!(size, 8192);
    let data = fs::read(&out).unwrap();
    assert!(data.iter().all(|&b| b == 0), "zero 命令应产出全零镜像");
}

#[test]
fn test_pack_img_to_br_onestep() {
    use imageplafrom_core::dat::pack_img_to_br;
    let dir = tempdir().unwrap();
    let img = dir.path().join("product.img");
    let dat = dir.path().join("product.new.dat");
    let list = dir.path().join("product.transfer.list");
    let br = dir.path().join("product.new.dat.br");
    let out = dir.path().join("restored.img");

    let original = make_test_img(&img);
    let (blocks, compressed) = pack_img_to_br(&img, &list, &dat, &br, 1).unwrap();
    assert_eq!(blocks, 2);
    assert!(compressed > 0, "br 应非空");

    // 用一步解包还原验证
    use imageplafrom_core::dat::unpack_br_to_img;
    let size = unpack_br_to_img(&br, &list, &out).unwrap();
    assert_eq!(size, 8192);
    assert_eq!(&fs::read(&out).unwrap()[..6144], &original[..]);
}
