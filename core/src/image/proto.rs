//! 最小 protobuf wire-format 解析器
//!
//! 只实现解析 OTA payload manifest 所需的字段类型（varint / fixed64 / length-delimited / fixed32）。
//! 目的：避免依赖 protoc 与 prost 生成代码，让 core 保持纯 Rust、零外部构建工具。

use crate::error::{CoreError, Result};

#[derive(Debug, Clone)]
pub enum FieldValue {
    Varint(u64),
    Fixed64(u64),
    Fixed32(u32),
    Bytes(Vec<u8>),
}

/// 解析一段 protobuf 消息，返回 (字段号, 值) 列表
pub fn parse_fields(data: &[u8]) -> Result<Vec<(u32, FieldValue)>> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < data.len() {
        let key = read_varint(data, &mut pos)?;
        let field_number = (key >> 3) as u32;
        let wire_type = (key & 0x7) as u8;
        if field_number == 0 {
            return Err(CoreError::format("protobuf 字段号不能为 0"));
        }
        let value = match wire_type {
            0 => FieldValue::Varint(read_varint(data, &mut pos)?),
            1 => {
                if pos + 8 > data.len() { return Err(CoreError::format("protobuf fixed64 截断")); }
                let mut b = [0u8; 8];
                b.copy_from_slice(&data[pos..pos + 8]);
                pos += 8;
                FieldValue::Fixed64(u64::from_le_bytes(b))
            }
            2 => {
                let len = read_varint(data, &mut pos)? as usize;
                if pos + len > data.len() { return Err(CoreError::format("protobuf bytes 截断")); }
                let bytes = data[pos..pos + len].to_vec();
                pos += len;
                FieldValue::Bytes(bytes)
            }
            5 => {
                if pos + 4 > data.len() { return Err(CoreError::format("protobuf fixed32 截断")); }
                let mut b = [0u8; 4];
                b.copy_from_slice(&data[pos..pos + 4]);
                pos += 4;
                FieldValue::Fixed32(u32::from_le_bytes(b))
            }
            _ => return Err(CoreError::format(format!("不支持的 protobuf wire type: {}", wire_type))),
        };
        out.push((field_number, value));
    }
    Ok(out)
}

fn read_varint(data: &[u8], pos: &mut usize) -> Result<u64> {
    let mut result = 0u64;
    let mut shift = 0;
    while *pos < data.len() && shift < 64 {
        let byte = data[*pos];
        *pos += 1;
        result |= ((byte & 0x7F) as u64) << shift;
        if byte & 0x80 == 0 {
            return Ok(result);
        }
        shift += 7;
    }
    Err(CoreError::format("protobuf varint 截断"))
}

/// 取某字段的 varint 值（最后一个）
pub fn get_varint(fields: &[(u32, FieldValue)], num: u32) -> Option<u64> {
    fields.iter().rev().find_map(|(n, v)| match (n, v) {
        (&n, FieldValue::Varint(x)) if n == num => Some(*x),
        _ => None,
    })
}

/// 取某字段的 bytes 值（最后一个）
pub fn get_bytes(fields: &[(u32, FieldValue)], num: u32) -> Option<&[u8]> {
    fields.iter().rev().find_map(|(n, v)| match (n, v) {
        (&n, FieldValue::Bytes(x)) if n == num => Some(x.as_slice()),
        _ => None,
    })
}

/// 取某字段的所有 length-delimited 子消息
pub fn get_messages(fields: &[(u32, FieldValue)], num: u32) -> Result<Vec<Vec<(u32, FieldValue)>>> {
    let mut out = Vec::new();
    for (n, v) in fields {
        if *n == num {
            if let FieldValue::Bytes(b) = v {
                out.push(parse_fields(b)?);
            }
        }
    }
    Ok(out)
}
