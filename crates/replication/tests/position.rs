use rr_replication::Position;
#[test]
fn histories_do_not_mix() {
    let target = Position {
        history: [0; 40],
        offset: 5,
    };
    assert!(
        !Position {
            history: [1; 40],
            offset: 100
        }
        .covers(target)
    );
}
