use rr_kernel::Owner;
use rr_sharding::{Dispatch, dispatch};
use rr_transactions::Route;
#[test]
fn remote() {
    assert_eq!(
        dispatch(Owner(0), &Route::Local(Owner(1))),
        Dispatch::Message(Owner(1))
    );
}
