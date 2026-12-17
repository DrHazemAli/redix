use rr_commands::Command;
use rr_kernel::{Key, Owner};
use rr_node::route;
use rr_sharding::Dispatch;
#[test]
fn local_and_multi_owner() {
    let keys = [
        Key {
            db: 0,
            bytes: b"\0",
        },
        Key {
            db: 0,
            bytes: b"\x01",
        },
    ];
    let locate = |k: Key<'_>| Owner(k.bytes[0] as u16);
    assert_eq!(
        route(Owner(0), &Command::Get(keys[0]), locate),
        Dispatch::Inline
    );
    assert_eq!(
        route(Owner(0), &Command::MultiGet(&keys), locate),
        Dispatch::Coordinate
    );
}
#[test]
fn watch_to_wire() {
    let null = rr_sessions::Outcome::from(rr_transactions::Exec::WatchConflict);
    assert_eq!(
        rr_resp::null_frame(rr_resp::Protocol::Resp2, &null),
        Some(&b"*-1\r\n"[..])
    );
}
