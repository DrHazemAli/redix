use rr_kernel::{Owner, TxId};
use rr_transactions::{InstallError, Installation};
const ID: TxId = TxId {
    epoch: 2,
    home: Owner(0),
    serial: 4,
};
#[test]
fn duplicates_and_reordering() {
    let mut state = Installation::new(ID, &[Owner(0), Owner(63)]).unwrap();
    for _ in 0..2 {
        state.installed(ID, Owner(63)).unwrap();
    }
    let mut state = state.finish().unwrap_err();
    assert_eq!(
        state.installed(TxId { epoch: 1, ..ID }, Owner(0)),
        Err(InstallError::Stale)
    );
    assert_eq!(state.installed(ID, Owner(7)), Err(InstallError::Foreign));
    let mut state = state.finish().unwrap_err();
    state.installed(ID, Owner(0)).unwrap();
    assert_eq!(state.finish().unwrap().transaction(), ID);
}
#[test]
fn every_subset_must_wait() {
    let owners = [Owner(0), Owner(1), Owner(2), Owner(3)];
    for mask in 0..16 {
        let mut state = Installation::new(ID, &owners).unwrap();
        for o in owners {
            if mask & (1 << o.0) != 0 {
                state.installed(ID, o).unwrap();
            }
        }
        assert_eq!(state.finish().is_ok(), mask == 15);
    }
}
#[test]
fn invalid_owners() {
    assert!(Installation::new(ID, &[]).is_err());
    assert!(Installation::new(ID, &[Owner(64)]).is_err());
}
