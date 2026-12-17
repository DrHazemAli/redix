use rr_kernel::Reply;
use rr_resp::{Protocol, write};

fn encoded(protocol: Protocol, reply: &Reply) -> Vec<u8> {
    let mut out = Vec::new();
    write(&mut out, protocol, reply).unwrap();
    out
}

#[test]
fn writes_common_replies_without_formatting_path() {
    assert_eq!(encoded(Protocol::Resp2, &Reply::Status("OK")), b"+OK\r\n");
    assert_eq!(
        encoded(Protocol::Resp2, &Reply::Error("ERR bad\r\nline".into())),
        b"-ERR bad  line\r\n"
    );
    assert_eq!(encoded(Protocol::Resp2, &Reply::Int(0)), b":0\r\n");
    assert_eq!(encoded(Protocol::Resp2, &Reply::Int(-123)), b":-123\r\n");
    assert_eq!(
        encoded(Protocol::Resp2, &Reply::Int(i64::MIN)),
        b":-9223372036854775808\r\n"
    );
    assert_eq!(
        encoded(Protocol::Resp2, &Reply::Int(i64::MAX)),
        b":9223372036854775807\r\n"
    );
    assert_eq!(
        encoded(Protocol::Resp2, &Reply::Bulk(b"abc".to_vec())),
        b"$3\r\nabc\r\n"
    );
    assert_eq!(
        encoded(Protocol::Resp2, &Reply::Bulk(vec![])),
        b"$0\r\n\r\n"
    );
    assert_eq!(encoded(Protocol::Resp2, &Reply::Null), b"$-1\r\n");
    assert_eq!(encoded(Protocol::Resp3, &Reply::Null), b"_\r\n");
    assert_eq!(
        encoded(
            Protocol::Resp2,
            &Reply::Multi(vec![Reply::Status("OK"), Reply::Int(2)])
        ),
        b"+OK\r\n:2\r\n"
    );
}
