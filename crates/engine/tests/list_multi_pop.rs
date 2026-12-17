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

fn popped(key: &str, items: &[&str]) -> Reply {
    Array(vec![
        Bulk(key.as_bytes().to_vec()),
        Array(items.iter().map(|x| Bulk(x.as_bytes().to_vec())).collect()),
    ])
}

#[test]
fn lmpop_reads_the_named_key_on_every_shard() {
    let engine = Engine::open(4, None).unwrap();
    let mut conn = engine.connect(1);
    for i in 0..16 {
        let key = format!("list{i}");
        assert_eq!(
            conn.execute(0, vec![op(&format!("RPUSH {key} a b c"))], false),
            Int(3)
        );
        assert_eq!(
            conn.execute(0, vec![op(&format!("LMPOP 2 missing {key} LEFT"))], false),
            popped(&key, &["a"])
        );
        assert_eq!(
            conn.execute(0, vec![op(&format!("LMPOP 1 {key} RIGHT COUNT 5"))], false),
            popped(&key, &["c", "b"])
        );
        assert_eq!(
            conn.execute(0, vec![op(&format!("EXISTS {key}"))], false),
            Int(0)
        );
    }
}

#[test]
fn blmpop_accepts_the_form_without_count() {
    let engine = Engine::open(4, None).unwrap();
    let mut conn = engine.connect(1);
    assert_eq!(conn.execute(0, vec![op("RPUSH l a b")], false), Int(2));
    assert_eq!(
        conn.execute(0, vec![op("BLMPOP 0 1 l LEFT")], false),
        popped("l", &["a"])
    );
}

#[test]
fn lmpop_with_one_key_routes_by_that_key() {
    assert_eq!(op("LMPOP 1 l LEFT").single_key(), Some(&b"l"[..]));
    assert_eq!(op("LMPOP 1 l RIGHT COUNT 2").single_key(), Some(&b"l"[..]));
    assert_eq!(op("LMPOP 2 a b LEFT").single_key(), None);
}
