use rr_kernel::LogSequence;
use rr_persistence::{Invalid, Prefix};
#[test]
fn no_false_ack() {
    let mut p = Prefix::default();
    let a = LogSequence(1);
    let b = LogSequence(2);
    assert_eq!(p.written(b), Err(Invalid::Gap));
    p.written(a).unwrap();
    assert!(!p.durable(a));
    assert_eq!(p.synced_through(b), Err(Invalid::Unwritten));
    p.synced_through(a).unwrap();
    assert!(p.durable(a));
    assert_eq!(p.synced_through(LogSequence(0)), Err(Invalid::Regression));
}
