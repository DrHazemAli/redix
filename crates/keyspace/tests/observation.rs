use rr_kernel::UnixMillis;
use rr_keyspace::Observation;
const X: Observation = Observation {
    db_generation: 1,
    key_generation: 2,
    deadline: Some(UnixMillis(10)),
};
#[test]
fn lazy_expiry() {
    assert!(!X.expired(UnixMillis(10)));
    assert!(X.changed_since(X, UnixMillis(9), UnixMillis(11)));
}
#[test]
fn already_expired() {
    assert!(!X.changed_since(X, UnixMillis(11), UnixMillis(20)));
}
#[test]
fn aba() {
    assert!(
        Observation {
            key_generation: 4,
            ..X
        }
        .changed_since(X, UnixMillis(8), UnixMillis(9))
    );
}
