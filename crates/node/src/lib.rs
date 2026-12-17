//! Public routing contracts. The binary composes sessions, storage and transport.
use rr_commands::Command;
use rr_kernel::{Key, Owner};
use rr_sharding::{Dispatch, dispatch};
pub fn route(home: Owner, command: &Command<'_>, locate: impl FnMut(Key<'_>) -> Owner) -> Dispatch {
    dispatch(home, &rr_transactions::plan(command.access(), locate))
}
