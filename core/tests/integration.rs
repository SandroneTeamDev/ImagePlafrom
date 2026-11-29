use imageplafrom_core::{detect_from_bytes, ImageFormat};
use imageplafrom_core::image::proto::{parse_fields, get_varint, FieldValue};
use imageplafrom_core::dsu::check_alignment;

#[test]
fn test_detect_formats() {
    assert_eq!(detect_from_bytes(&[0x3A, 0xFF, 0x26, 0xED]), ImageFormat::AndroidSparse);
    assert_eq!(detect_from_bytes(b"CrAU........................"), ImageFormat::OtaPayload);
    assert_eq!(detect_from_bytes(&[0x1F, 0x8B, 0x08, 0x00]), ImageFormat::Gzip);
    let mut ext4 = vec![0u8; 1082];
    ext4[1080] = 0x53; ext4[1081] = 0xEF;
    assert_eq!(detect_from_bytes(&ext4), ImageFormat::Ext4);
    assert_eq!(detect_from_bytes(b"random data"), ImageFormat::Raw);
}

#[test]
fn test_proto_varint() {
    // 一条简单的 protobuf: field 1 (varint) = 150 → key=0x08, value=0x96 0x01
    let data = [0x08, 0x96, 0x01];
    let fields = parse_fields(&data).unwrap();
    assert_eq!(fields.len(), 1);
    assert_eq!(get_varint(&fields, 1), Some(150));
}

#[test]
fn test_proto_length_delimited() {
    // field 2 (bytes) = "abc" → key=0x12, len=3, bytes
    let data = [0x12, 0x03, b'a', b'b', b'c'];
    let fields = parse_fields(&data).unwrap();
    match &fields[0].1 {
        FieldValue::Bytes(b) => assert_eq!(b, b"abc"),
        _ => panic!("expected bytes"),
    }
}

#[test]
fn test_alignment() {
    assert!(check_alignment(512).is_ok());
    assert!(check_alignment(4096).is_ok());
    assert!(check_alignment(513).is_err());
}

#[test]
fn test_banner() {
    let b = imageplafrom_core::banner();
    assert!(b.contains("ImagePlafrom Core"));
}
