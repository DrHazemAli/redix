//! Only binary identifiers and strongly typed coordinates belong here.
mod truetime;
pub use truetime::{
    ClockError, ClockInterval, ClockState, LeapHandling, TimeBounds, TrueTime, TrueTimeConfig,
    monotonic_unix_ms,
};
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Key<'a> {
    pub db: u32,
    pub bytes: &'a [u8],
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Owner(pub u16);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TxId {
    pub epoch: u64,
    pub home: Owner,
    pub serial: u64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct UnixMillis(pub u64);
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct LogSequence(pub u64);

pub type Args = Vec<Vec<u8>>;
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    Simple(String),
    Status(&'static str),
    Error(String),
    Int(i64),
    Bulk(Vec<u8>),
    Null,
    Abort,
    Array(Vec<Self>),
    Map(Vec<Self>),
    Pairs(Vec<Self>),
    Set(Vec<Self>),
    Double(f64),
    Bool(bool),
    BigNumber(String),
    Verbatim(Vec<u8>, Vec<u8>),
    Attribute(Vec<Self>),
    Scored(Vec<Self>),
    Push(Vec<Self>),
    Multi(Vec<Self>),
}
impl Reply {
    pub fn err(msg: &str) -> Self {
        Self::Error(msg.into())
    }
    pub fn bulk(x: impl Into<Vec<u8>>) -> Self {
        Self::Bulk(x.into())
    }
    pub fn number(x: usize) -> Self {
        Self::Int(x as i64)
    }
}
pub const OK: Reply = Reply::Status("OK");
/// Fast, process-seeded key hash used for shard and page placement.
/// Dictionary collision resistance remains with the standard `HashMap` hasher.
pub fn key_hash(db: u8, key: &[u8]) -> u64 {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    use std::sync::OnceLock;
    static SEED: OnceLock<u64> = OnceLock::new();
    let seed = *SEED.get_or_init(|| {
        let mut h = RandomState::new().build_hasher();
        h.write_u64(0x9e37_79b9_7f4a_7c15);
        h.finish()
    });
    let mut h = seed ^ (db as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ (key.len() as u64);
    let mut chunks = key.chunks_exact(8);
    for chunk in &mut chunks {
        let v = u64::from_le_bytes(chunk.try_into().unwrap());
        h = (h ^ v).wrapping_mul(0xa076_1d64_78bd_642f);
        h ^= h >> 32;
    }
    let mut tail = 0u64;
    for &b in chunks.remainder() {
        tail = (tail << 8) | b as u64;
    }
    h = (h ^ tail.wrapping_mul(0xe703_7ed1_a0b4_28db)).wrapping_mul(0x8ebc_6af0_9c88_c6e3);
    h ^= h >> 32;
    h = h.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    h ^ (h >> 29)
}
pub fn integer(b: &[u8]) -> Option<i64> {
    let (neg, digits) = match b {
        [b'-', rest @ ..] => (true, rest),
        _ => (false, b),
    };
    if digits.is_empty()
        || (digits.len() > 1 && digits[0] == b'0')
        || (neg && digits == b"0")
        || !digits[0].is_ascii_digit()
    {
        return None;
    }
    let mut acc = 0u64;
    for &c in digits {
        if !c.is_ascii_digit() {
            return None;
        }
        acc = acc.checked_mul(10)?.checked_add((c - b'0') as u64)?;
    }
    if neg {
        if acc == 1u64 << 63 {
            Some(i64::MIN)
        } else if acc <= i64::MAX as u64 {
            Some(-(acc as i64))
        } else {
            None
        }
    } else if acc <= i64::MAX as u64 {
        Some(acc as i64)
    } else {
        None
    }
}
