//! Per-transaction state on the coordinator, after an irreversible commit decision.
//! Slots are local owner ordinals. No shared atomics or process-wide counter.
use rr_kernel::{Owner, TxId};
#[derive(Debug, PartialEq, Eq)]
pub enum InstallError {
    Empty,
    OutOfRange,
    Foreign,
    Stale,
}
#[derive(Debug)]
pub struct ReleasePermit(TxId);
impl ReleasePermit {
    pub fn transaction(&self) -> TxId {
        self.0
    }
}
#[derive(Debug)]
pub struct Installation {
    id: TxId,
    participants: u64,
    pending: u64,
}
fn bit(owner: Owner) -> Result<u64, InstallError> {
    1u64.checked_shl(u32::from(owner.0))
        .ok_or(InstallError::OutOfRange)
}
impl Installation {
    pub fn new(id: TxId, owners: &[Owner]) -> Result<Self, InstallError> {
        let mut mask = 0;
        for &owner in owners {
            mask |= bit(owner)?;
        }
        if mask == 0 {
            return Err(InstallError::Empty);
        }
        Ok(Self {
            id,
            participants: mask,
            pending: mask,
        })
    }
    pub fn installed(&mut self, id: TxId, owner: Owner) -> Result<(), InstallError> {
        if id != self.id {
            return Err(InstallError::Stale);
        }
        let mask = bit(owner)?;
        if self.participants & mask == 0 {
            return Err(InstallError::Foreign);
        }
        self.pending &= !mask;
        Ok(())
    }
    pub fn finish(self) -> Result<ReleasePermit, Self> {
        if self.pending != 0 {
            return Err(self);
        }
        Ok(ReleasePermit(self.id))
    }
}
