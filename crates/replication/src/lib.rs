//! A byte offset in one replication history is not a journal sequence.
use rr_kernel::LogSequence;
use rr_transactions::Sink;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    pub history: [u8; 40],
    pub offset: u64,
}
impl Position {
    pub fn covers(self, target: Self) -> bool {
        self.history == target.history && self.offset >= target.offset
    }
}
pub trait ReplicaStream: Sink {
    fn boundary(&self, seq: LogSequence) -> Option<Position>;
}

mod feed;
pub use feed::{Feed, Subscription, Upstream, connect, connect_addr, connect_addr_port};
