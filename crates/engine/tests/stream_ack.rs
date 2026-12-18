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

fn replies(line: &str) -> Vec<Reply> {
    let engine = Engine::open(1, None).unwrap();
    let mut conn = engine.connect(1);
    line.split(" ;; ")
        .map(|cmd| conn.execute(0, vec![op(cmd)], false))
        .collect()
}

const READ: &str =
    "XADD s 1-0 a 1 ;; XADD s 2-0 a 1 ;; XGROUP CREATE s g 0 ;; XREADGROUP GROUP g c STREAMS s >";

#[test]
fn xack_acknowledges_several_ids() {
    let r = replies(&format!(
        "{READ} ;; XACK s g 1-0 2-0 ;; XPENDING s g - + 10"
    ));
    assert_eq!(r[4..], [Int(2), Array(vec![])]);
}

#[test]
fn xack_counts_a_repeated_id_once() {
    let r = replies(&format!(
        "{READ} ;; XACK s g 2-0 2-0 ;; XACK s g 1-0 2-0 3-0"
    ));
    assert_eq!(r[4..], [Int(1), Int(1)]);
}
