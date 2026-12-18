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

// "ab" is 0x61 0x62: 0110_0001 0110_0010.

#[test]
fn bitpos_byte_end_is_inclusive() {
    let r = replies("SET k ab ;; BITPOS k 0 1 1 ;; BITPOS k 1 -1 -1 ;; BITPOS k 1 1 -1 BYTE");
    assert_eq!(r[1..], [Int(8), Int(9), Int(9)]);
}

#[test]
fn bitpos_bit_mode_counts_bits() {
    let r = replies(
        "SET k ab ;; BITPOS k 1 9 9 BIT ;; BITPOS k 1 1 1 BIT ;; BITPOS k 0 0 -1 BIT ;; BITPOS k 1 -7 -1 BIT ;; BITPOS k 0 1 2 BIT",
    );
    assert_eq!(r[1..], [Int(9), Int(1), Int(0), Int(9), Int(-1)]);
}

#[test]
fn bitpos_empty_ranges_return_minus_one() {
    assert_eq!(replies("SET k ab ;; BITPOS k 1 5 2 BIT")[1], Int(-1));
    assert_eq!(
        replies("SETRANGE k 0 x ;; SET k ab ;; BITPOS k 0 100")[2],
        Int(-1)
    );
}

#[test]
fn bitpos_zero_without_end_runs_past_the_string() {
    let r = replies("SET k ab ;; BITPOS k 0 1");
    assert_eq!(r[1], Int(8));
}
