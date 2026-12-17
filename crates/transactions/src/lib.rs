//! Participant order and acknowledgement boundaries. Internal storage is opaque.
// Protocol and implementation share the same owner coordinates.
mod install;
pub use install::{InstallError, Installation, ReleasePermit};
use rr_commands::Access;
use rr_kernel::{Key, LogSequence, Owner, TxId, UnixMillis};
use rr_keyspace::Observation;
#[derive(Debug, PartialEq, Eq)]
pub enum Route {
    Local(Owner),
    Coordinated(Vec<Owner>),
    Global,
    NoKeys,
}
pub fn plan(access: Access<'_>, mut locate: impl FnMut(Key<'_>) -> Owner) -> Route {
    let Access::Known(keys) = access else {
        return Route::Global;
    };
    let Some((&first, rest)) = keys.split_first() else {
        return Route::NoKeys;
    };
    let first = locate(first);
    let mut owners = Vec::new();
    for &key in rest {
        let o = locate(key);
        if first != o {
            owners.push(o)
        }
    }
    if owners.is_empty() {
        return Route::Local(first);
    }
    owners.push(first);
    owners.sort_unstable();
    owners.dedup();
    Route::Coordinated(owners)
}
#[derive(Debug, PartialEq, Eq)]
pub enum Exec {
    QueueError,
    WatchConflict,
    Run,
}
pub fn decide(
    dirty: bool,
    watches: impl IntoIterator<Item = (Observation, Observation, UnixMillis)>,
    now: UnixMillis,
) -> Exec {
    if dirty {
        Exec::QueueError
    } else if watches
        .into_iter()
        .any(|(old, new, when)| new.changed_since(old, when, now))
    {
        Exec::WatchConflict
    } else {
        Exec::Run
    }
}
/// Opaque token is private to its owner. Implementations must not await disk I/O on the reactor.
pub trait Participant {
    type Grant;
    type Installed;
    type Error;
    fn reserve(&mut self, id: TxId, keys: &[Key<'_>]) -> Result<Self::Grant, Self::Error>;
    fn abort_before_decision(&mut self, grant: Self::Grant);
    fn install(&mut self, grant: Self::Grant, effects: &[Effect<'_>]) -> Self::Installed;
    fn release(&mut self, installed: Self::Installed, permit: &ReleasePermit);
}
pub enum Effect<'a> {
    Put(Key<'a>, &'a [u8], Option<UnixMillis>),
    Delete(Key<'a>),
}
pub struct Batch<'a> {
    pub id: TxId,
    pub effects: &'a [Effect<'a>],
}
/// Enqueue accepts a whole batch or returns an error without accepting any part.
/// The adapter owns retained data before returning.
pub trait Sink {
    type Error;
    fn try_submit(&mut self, batch: &Batch<'_>) -> Result<LogSequence, Self::Error>;
}
