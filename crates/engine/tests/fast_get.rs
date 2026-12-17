use rr_commands::Op;
use rr_engine::{Connection, Engine};
use rr_kernel::Reply::{self, *};
use std::time::Duration;

fn op(line: &str) -> Op {
    Op::parse(
        line.split_whitespace()
            .map(|s| s.as_bytes().to_vec())
            .collect(),
    )
    .unwrap()
}

fn prechecked(conn: &mut Connection, line: &str) -> Reply {
    conn.execute_prechecked("default", 0, vec![op(line)], false)
}

#[test]
fn prechecked_get_fast_path_matches_full_path() {
    let engine = Engine::open(4, None).unwrap();
    let mut conn = engine.connect(1);
    assert_eq!(prechecked(&mut conn, "SET k value"), Status("OK"));
    assert_eq!(prechecked(&mut conn, "GET k"), Bulk(b"value".to_vec()));
    assert_eq!(prechecked(&mut conn, "GET missing"), Null);
    assert_eq!(
        conn.execute(0, vec![op("GET k")], false),
        Bulk(b"value".to_vec())
    );
    assert_eq!(prechecked(&mut conn, "HSET h f v"), Int(1));
    assert!(matches!(
        prechecked(&mut conn, "GET h"),
        Error(e) if e.starts_with("WRONGTYPE")
    ));
    assert_eq!(prechecked(&mut conn, "DEL k"), Int(1));
    assert_eq!(prechecked(&mut conn, "GET k"), Null);
}

#[test]
fn prechecked_get_fast_path_respects_expiry() {
    let engine = Engine::open(4, None).unwrap();
    let mut conn = engine.connect(1);
    assert_eq!(prechecked(&mut conn, "SET k value PX 5"), Status("OK"));
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(prechecked(&mut conn, "GET k"), Null);
    assert_eq!(prechecked(&mut conn, "EXISTS k"), Int(0));
}
