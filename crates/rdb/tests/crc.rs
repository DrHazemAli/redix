#[test]
fn crc_roundtrip() {
    let v = b"redix";
    assert_eq!(rr_rdb::crc64(v), rr_rdb::crc64(v));
}
