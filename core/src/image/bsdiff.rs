//! BSDIFF / BSDF2 patch 应用（bspatch），纯 Rust 实现
//!
//! 参考 payload-dumper/dumper.py 的 bsdf2_read_patch + bsdiff4.core.patch。
//! 用于 OTA 增量操作的 SOURCE_BSDIFF / BROTLI_BSDIFF。
//!
//! patch 格式：
//!   BSDIFF40: magic + len_ctrl(8) + len_diff(8) + len_new(8) + 控制块(bzip2) + diff块(bzip2) + extra块(bzip2)
//!   BSDF2:    "BSDF2\x00\x01\x01\x01"(9字节,后3字节为压缩算法) + 三个 int64 长度 + 三块(按算法压缩)
//!   控制三元组: (add_len, copy_len, seek_delta)，int64 有符号变体编码

use crate::error::{CoreError, Result};
use std::io::Read;

const BSDIFF_MAGIC: &[u8] = b"BSDIFF40";
const BSDF2_MAGIC: &[u8] = b"BSDF2\x00";

/// 解压算法（BSDF2 header 里的 alg 字节）
/// 0=none, 1=bzip2, 2=brotli（payload-dumper 的 bsdf2_decompress）
#[derive(Clone, Copy)]
enum Alg { None, Bzip2, Brotli }

fn alg_from_byte(b: u8) -> Result<Alg> {
    match b {
        0 => Ok(Alg::None),
        1 => Ok(Alg::Bzip2),
        2 => Ok(Alg::Brotli),
        _ => Err(CoreError::format(format!("BSDF2 未知压缩算法: {}", b))),
    }
}

fn decompress(data: &[u8], alg: Alg) -> Result<Vec<u8>> {
    match alg {
        Alg::None => Ok(data.to_vec()),
        Alg::Bzip2 => {
            let mut dec = bzip2_rs::DecoderReader::new(data);
            let mut out = Vec::new();
            dec.read_to_end(&mut out).map_err(|e| CoreError::compression(format!("bzip2 解压失败: {}", e)))?;
            Ok(out)
        }
        Alg::Brotli => {
            let mut out = Vec::new();
            brotli::Decompressor::new(data, 4096)
                .read_to_end(&mut out)
                .map_err(|e| CoreError::compression(format!("brotli 解压失败: {}", e)))?;
            Ok(out)
        }
    }
}

/// 解码 bsdiff 的有符号 int64（zigzag-ish 变体：每字节7位，最高位续位，结果按符号调整）
fn decode_int64(buf: &[u8]) -> i64 {
    let mut value: u64 = 0;
    let mut shift = 0;
    for &b in buf {
        value |= ((b & 0x7F) as u64) << shift;
        shift += 7;
    }
    // bsdiff 的 offtin：最高有效位的符号位决定正负
    if shift > 0 && shift < 64 {
        let sign_bit = 1u64 << (shift - 7 + 6); // 最后一个字节的 bit6
        if buf.last().unwrap() & 0x40 != 0 {
            // 扩展符号
            value |= (!0u64) << shift;
        }
        let _ = sign_bit;
    }
    value as i64
}

/// 应用 bsdiff/BSDF2 patch 到 old 数据，返回新数据
pub fn bspatch(old: &[u8], patch: &[u8]) -> Result<Vec<u8>> {
    if patch.len() < 32 {
        return Err(CoreError::format("patch 过小"));
    }

    let (alg_ctrl, alg_diff, alg_extra, header_len): (Alg, Alg, Alg, usize);
    if patch.starts_with(BSDIFF_MAGIC) {
        alg_ctrl = Alg::Bzip2; alg_diff = Alg::Bzip2; alg_extra = Alg::Bzip2;
        header_len = 8;
    } else if patch.starts_with(BSDF2_MAGIC) && patch.len() >= 9 {
        alg_ctrl = alg_from_byte(patch[6])?;
        alg_diff = alg_from_byte(patch[7])?;
        alg_extra = alg_from_byte(patch[8])?;
        header_len = 9;
    } else {
        return Err(CoreError::format("不是 BSDIFF/BSDF2 patch"));
    }

    let mut p = header_len;
    // 三个长度字段，各 8 字节（编码的 int64）
    let len_ctrl = decode_int64(&patch[p..p+8]) as usize; p += 8;
    let len_diff = decode_int64(&patch[p..p+8]) as usize; p += 8;
    let len_new  = decode_int64(&patch[p..p+8]) as usize; p += 8;

    if p + len_ctrl + len_diff > patch.len() {
        return Err(CoreError::format("patch 长度字段越界"));
    }
    let ctrl_bytes = &patch[p..p+len_ctrl]; p += len_ctrl;
    let diff_bytes = &patch[p..p+len_diff]; p += len_diff;
    let extra_bytes = &patch[p..];

    let ctrl = decompress(ctrl_bytes, alg_ctrl)?;
    let diff = decompress(diff_bytes, alg_diff)?;
    let extra = decompress(extra_bytes, alg_extra)?;

    // 控制块：每 24 字节一个 (add_len, copy_len, seek_delta)
    let mut new = Vec::with_capacity(len_new);
    let mut old_pos: i64 = 0;
    let mut diff_pos = 0usize;
    let mut extra_pos = 0usize;

    for chunk in ctrl.chunks_exact(24) {
        let add_len = decode_int64(&chunk[0..8]);
        let copy_len = decode_int64(&chunk[8..16]);
        let seek_delta = decode_int64(&chunk[16..24]);

        if add_len < 0 || copy_len < 0 {
            return Err(CoreError::format("patch 控制块长度为负"));
        }
        let add_len = add_len as usize;
        let copy_len = copy_len as usize;

        // 1. add: diff 块追加 + extra 块覆盖
        if diff_pos + add_len > diff.len() || extra_pos + add_len > extra.len() {
            return Err(CoreError::format("patch diff/extra 数据不足"));
        }
        for i in 0..add_len {
            let d = diff[diff_pos + i];
            let e = extra[extra_pos + i];
            new.push(d.wrapping_add(e));
        }
        diff_pos += add_len;
        extra_pos += add_len;

        // 2. copy: 从 old[old_pos] 复制
        if copy_len > 0 {
            let start = old_pos as usize;
            if old_pos < 0 || start + copy_len > old.len() {
                return Err(CoreError::format("patch copy 越界 old 数据"));
            }
            new.extend_from_slice(&old[start..start + copy_len]);
            old_pos += copy_len as i64;
        }

        // 3. seek
        old_pos += seek_delta;
    }

    if new.len() != len_new {
        return Err(CoreError::format(format!(
            "bspatch 结果长度 {} 与期望 {} 不符", new.len(), len_new
        )));
    }
    Ok(new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_decode_int64_positive() {
        // 编码 1: 0x81 0x00 (低7位=1, 续位; 然后0)
        assert_eq!(decode_int64(&[0x01]), 1);
        assert_eq!(decode_int64(&[0x80, 0x01]), 128);
    }

    #[test]
    fn test_bspatch_none_alg() {
        // 构造一个 BSDF2 patch (alg=0 none): old="hello", new="hallo"
        // 控制: add=1(diff=-4+? ), copy=4, seek=0
        // 简化：只测 add 全部替换的场景 old="" -> new="abc"
        let mut patch = Vec::new();
        patch.extend_from_slice(b"BSDF2\x00"); // 9 bytes header (含3 alg)
        patch.extend_from_slice(&[0, 0, 0]); // alg: ctrl=0,diff=0,extra=0
        // 控制块: 1 个三元组 (add=3, copy=0, seek=0) 编码为 24 字节
        let mut ctrl = Vec::new();
        for v in [3i64, 0, 0] {
            let mut enc = vec![0u8; 8];
            let mut val = v as u64;
            for i in 0..8 { enc[i] = (val & 0x7F) as u8; val >>= 7; }
            ctrl.extend_from_slice(&enc);
        }
        // diff: a b c + 0 0 0（extra 全0，diff 存实际值）
        let diff = vec![b'a', b'b', b'c'];
        let extra = vec![0u8, 0, 0];
        patch.extend_from_slice(&(ctrl.len() as i64).to_le_bytes()); // len_ctrl 用简化编码
        patch.extend_from_slice(&(diff.len() as i64).to_le_bytes());
        patch.extend_from_slice(&(extra.len() as i64).to_le_bytes());
        patch.extend_from_slice(&ctrl);
        patch.extend_from_slice(&diff);
        patch.extend_from_slice(&extra);

        let result = bspatch(b"", &patch).unwrap();
        assert_eq!(result, b"abc");
    }
}
