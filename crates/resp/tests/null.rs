use rr_resp::{Protocol, null_frame};
use rr_sessions::Outcome;
#[test]
fn distinguish_nulls() {
    assert_ne!(
        null_frame(Protocol::Resp2, &Outcome::AbortedWatch),
        null_frame(Protocol::Resp2, &Outcome::NullValue)
    );
    assert_eq!(
        null_frame(Protocol::Resp3, &Outcome::AbortedWatch),
        Some(&b"_\r\n"[..])
    );
    assert!(null_frame(Protocol::Resp2, &Outcome::Discarded).is_none());
}
