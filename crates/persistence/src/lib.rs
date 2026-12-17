//! Only the contiguous synced prefix can satisfy strict durability.
use rr_kernel::LogSequence;
use rr_transactions::Sink;
#[derive(Default)]
pub struct Prefix {
    written: u64,
    synced: u64,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Invalid {
    Gap,
    Unwritten,
    Regression,
}
impl Prefix {
    pub fn written(&mut self, n: LogSequence) -> Result<(), Invalid> {
        if self.written.checked_add(1) != Some(n.0) {
            return Err(Invalid::Gap);
        }
        self.written = n.0;
        Ok(())
    }
    pub fn synced_through(&mut self, n: LogSequence) -> Result<(), Invalid> {
        if n.0 > self.written {
            return Err(Invalid::Unwritten);
        }
        if n.0 < self.synced {
            return Err(Invalid::Regression);
        }
        self.synced = n.0;
        Ok(())
    }
    pub fn durable(&self, n: LogSequence) -> bool {
        n.0 != 0 && n.0 <= self.synced
    }
}
pub trait Journal: Sink {
    fn progress(&self) -> &Prefix;
}

mod journal;
pub use journal::Journal as FileJournal;
pub mod aof;
pub use rr_rdb as rdb;
