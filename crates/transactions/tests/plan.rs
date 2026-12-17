use rr_commands::Access;
use rr_kernel::{Key, Owner, UnixMillis};
use rr_transactions::{Exec, Route, decide, plan};
fn k(b: &[u8]) -> Key<'_> {
    Key { db: 0, bytes: b }
}
#[test]
fn canonical() {
    let keys = [k(b"z"), k(b"a"), k(b"z")];
    assert_eq!(
        plan(Access::Known(&keys), |k| Owner(k.bytes[0] as u16)),
        Route::Coordinated(vec![Owner(97), Owner(122)])
    );
}
#[test]
fn global() {
    assert_eq!(plan(Access::Global, |_| panic!()), Route::Global);
}
#[test]
fn one_owner() {
    assert_eq!(
        plan(Access::Known(&[k(b"a"), k(b"b")]), |_| Owner(2)),
        Route::Local(Owner(2))
    );
}
#[test]
fn queue_error_wins() {
    assert_eq!(decide(true, [], UnixMillis(1)), Exec::QueueError);
}
