//! Session outcomes are independent of wire version.
use rr_commands::Command;
use rr_kernel::UnixMillis;
use rr_transactions::Exec;
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome<'a> {
    NullValue,
    AbortedWatch,
    Discarded,
    Bytes(&'a [u8]),
    Execute,
}
impl From<Exec> for Outcome<'_> {
    fn from(d: Exec) -> Self {
        match d {
            Exec::QueueError => Self::Discarded,
            Exec::WatchConflict => Self::AbortedWatch,
            Exec::Run => Self::Execute,
        }
    }
}
pub trait Dispatcher {
    type Error;
    fn submit(
        &mut self,
        sequence: u64,
        at: UnixMillis,
        command: Command<'_>,
    ) -> Result<(), Self::Error>;
}
mod client;
pub use client::{Backend, Session};
