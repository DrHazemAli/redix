use rr_commands::Op;
use rr_engine::Engine;
use rr_kernel::Reply::{self, *};

fn op(line: &str) -> Op {
    Op::parse(
        line.split_whitespace()
            .map(|s| s.as_bytes().to_vec())
            .collect(),
    )
    .unwrap()
}

#[test]
fn read_your_writes_and_respect_tombstones() {
    let engine = Engine::open(4, None).unwrap();
    let mut conn = engine.connect(1);
    assert_eq!(conn.execute(0, vec![op("HSET h f old")], false), Int(1));
    let ops = [
        "HSET h f new",
        "HGET h f",
        "DEL h",
        "HGET h f",
        "EXISTS h",
        "RPUSH h left right",
        "LINDEX h -1",
        "SADD s a b",
        "SMISMEMBER s a c",
        "ZADD z 42 a",
        "ZCARD z",
        "MGET h s z",
    ]
    .map(op);
    let got = conn.execute(0, ops.into(), true);
    assert_eq!(
        got,
        Array(vec![
            Int(0),
            Bulk(b"new".to_vec()),
            Int(1),
            Null,
            Int(0),
            Int(2),
            Bulk(b"right".to_vec()),
            Int(2),
            Array(vec![Int(1), Int(0)]),
            Int(1),
            Int(1),
            Array(vec![Null, Null, Null])
        ])
    );
    assert_eq!(
        conn.execute(0, vec![op("LRANGE h 0 0")], false),
        Array(vec![Bulk(b"left".to_vec())])
    );
}

#[test]
fn wrong_type_and_missing_collections() {
    let engine = Engine::open(4, None).unwrap();
    let mut conn = engine.connect(1);
    let mut run = |line: &str| conn.execute(0, vec![op(line)], false);
    for name in ["HLEN", "SCARD", "LLEN", "ZCARD"] {
        assert_eq!(run(&format!("{name} missing")), Int(0));
    }
    assert_eq!(run("SET k v"), Reply::Status("OK"));
    for cmd in ["HGET k f", "SISMEMBER k a", "ZSCORE k a", "LINDEX k -1"] {
        assert!(matches!(run(cmd),Error(e) if e.starts_with("WRONGTYPE")));
    }
}

#[test]
fn overwrite_clears_expiry_and_invalidates_watch() {
    let engine = Engine::open(4, None).unwrap();
    let mut writer = engine.connect(1);
    let mut watcher = engine.connect(2);
    let set = |line| vec![op(line)];
    assert_eq!(
        writer.execute_prechecked("default", 0, set("SET k old EX 60"), false),
        Reply::Status("OK")
    );
    watcher.watch(0, &[b"k".to_vec()]);
    assert_eq!(
        writer.execute_prechecked("default", 0, set("SET k new"), false),
        Reply::Status("OK")
    );
    assert_eq!(watcher.execute(0, set("GET k"), true), Abort);
    assert_eq!(writer.execute(0, set("TTL k"), false), Int(-1));
    assert_eq!(
        writer.execute_prechecked("default", 0, set("SET k ignored NX"), false),
        Null
    );
    assert_eq!(
        writer.execute(0, set("GET k"), false),
        Bulk(b"new".to_vec())
    );
}
