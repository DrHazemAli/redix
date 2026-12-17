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

fn run(line: &str) -> Reply {
    let engine = Engine::open(1, None).unwrap();
    let mut conn = engine.connect(1);
    let mut reply = Int(0);
    for cmd in line.split(" ;; ") {
        reply = conn.execute(0, vec![op(cmd)], false);
    }
    reply
}

#[test]
fn linsert_returns_zero_for_a_missing_key() {
    assert_eq!(run("LINSERT nokey BEFORE a b"), Int(0));
}

#[test]
fn linsert_returns_minus_one_for_a_missing_pivot() {
    assert_eq!(run("RPUSH l a b c ;; LINSERT l AFTER zz y"), Int(-1));
    assert_eq!(run("RPUSH l a b c ;; LINSERT l BEFORE b x"), Int(4));
}

#[test]
fn linsert_checks_the_position_before_the_key() {
    assert_eq!(
        run("LINSERT nokey MIDDLE a b"),
        Error("ERR syntax error".into())
    );
}

#[test]
fn linsert_checks_the_position_before_the_key_type() {
    assert_eq!(
        run("SET k v ;; LINSERT k MIDDLE a b"),
        Error("ERR syntax error".into())
    );
}
