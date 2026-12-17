use rr_kernel::integer;

fn check(b: &[u8]) {
    let old = std::str::from_utf8(b)
        .ok()
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|n| n.to_string().as_bytes() == b);
    assert_eq!(integer(b), old, "{b:?}");
}

#[test]
fn canonical_integers_match_round_trip_validation() {
    check(b"");
    for a in 0..=255 {
        check(&[a]);
        for b in 0..=255 {
            check(&[a, b]);
        }
    }
    for n in -65536..=65536 {
        check(n.to_string().as_bytes());
    }
    for s in [
        "-9223372036854775808",
        "9223372036854775807",
        "-9223372036854775809",
        "9223372036854775808",
        "00001",
        "-01",
        "+12",
        "1\0",
        "123\r\n",
        "1_2",
    ] {
        check(s.as_bytes());
    }
}
