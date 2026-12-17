//! Explicit lease authority with monotonic fencing tokens and bounded handoff.
use super::*;
use rr_kernel::{ClockError, Reply};
use std::collections::BTreeMap;

#[derive(Clone)]
pub(crate) struct Lease {
    pub token: u64,
    pub deadline_ms: i64,
    pub ttl_ms: u64,
}

#[derive(Default)]
pub(crate) struct LockTable {
    leases: BTreeMap<Vec<u8>, Lease>,
}

fn parse_u64(b: &[u8]) -> Option<u64> {
    std::str::from_utf8(b).ok()?.parse::<u64>().ok()
}
fn parse_i64(b: &[u8]) -> Option<i64> {
    rr_kernel::integer(b)
}

fn lease_reply(lease: &Lease, valid: Option<bool>, state: &str) -> Reply {
    let mut out = vec![
        Reply::bulk("token"),
        Reply::Bulk(lease.token.to_string().into_bytes()),
        Reply::bulk("deadline_ms"),
        Reply::Int(lease.deadline_ms),
        Reply::bulk("ttl_ms"),
        Reply::Int(lease.ttl_ms as i64),
        Reply::bulk("state"),
        Reply::bulk(state),
    ];
    if let Some(valid) = valid {
        out.push(Reply::bulk("valid"));
        out.push(Reply::Int(i64::from(valid)));
    }
    Reply::Map(out)
}

impl Engine {
    pub fn clear_locks(&self) {
        self.locks.lock().unwrap().leases.clear();
    }
    pub fn locks_command(&self, a: &[Vec<u8>]) -> Reply {
        let sub = a.get(1).map(|x| x.to_ascii_uppercase()).unwrap_or_default();
        match sub.as_slice() {
            b"ACQUIRE" if a.len() == 4 => {
                let Some(ttl) = parse_i64(&a[3]).filter(|v| *v > 0) else {
                    return Reply::err("ERR invalid ttl");
                };
                let sample = self.clock.sample();
                if !sample.trusted() {
                    return Reply::Error(ClockError::Untrusted(sample.state).to_string());
                }
                let mut table = self.locks.lock().unwrap();
                if let Some(old) = table.leases.get(&a[2]) {
                    let expired = sample.earliest_ns > old.deadline_ms.saturating_mul(1_000_000);
                    if !expired {
                        return Reply::Error(
                            "LOCK_HELD resource is already held by an active lease".into(),
                        );
                    }
                }
                let token = match self.clock.fencing_token() {
                    Ok(t) => t,
                    Err(e) => return Reply::Error(e.to_string()),
                };
                let deadline = sample.latest_ms().saturating_add(ttl);
                let lease = Lease {
                    token,
                    deadline_ms: deadline,
                    ttl_ms: ttl as u64,
                };
                table.leases.insert(a[2].clone(), lease.clone());
                lease_reply(&lease, None, sample.state.as_str())
            }
            b"RENEW" if a.len() == 5 => {
                let Some(token) = parse_u64(&a[3]) else {
                    return Reply::err("ERR invalid token");
                };
                let Some(ttl) = parse_i64(&a[4]).filter(|v| *v > 0) else {
                    return Reply::err("ERR invalid ttl");
                };
                let sample = self.clock.sample();
                if !sample.trusted() {
                    return Reply::Error(ClockError::Untrusted(sample.state).to_string());
                }
                let mut table = self.locks.lock().unwrap();
                let Some(lease) = table.leases.get_mut(&a[2]) else {
                    return Reply::err("LOCK_NOT_HELD resource is not locked");
                };
                if lease.token != token {
                    return Reply::err("LOCK_TOKEN_MISMATCH token is not the active holder");
                }
                if sample.earliest_ns > lease.deadline_ms.saturating_mul(1_000_000) {
                    table.leases.remove(&a[2]);
                    return Reply::err("LOCK_EXPIRED lease has definitely expired");
                }
                lease.deadline_ms = sample.latest_ms().saturating_add(ttl);
                lease.ttl_ms = ttl as u64;
                let out = lease.clone();
                lease_reply(&out, None, sample.state.as_str())
            }
            b"RELEASE" if a.len() == 4 => {
                let Some(token) = parse_u64(&a[3]) else {
                    return Reply::err("ERR invalid token");
                };
                let mut table = self.locks.lock().unwrap();
                match table.leases.get(&a[2]) {
                    None => Reply::Int(0),
                    Some(lease) if lease.token != token => {
                        Reply::err("LOCK_TOKEN_MISMATCH token is not the active holder")
                    }
                    Some(_) => {
                        table.leases.remove(&a[2]);
                        Reply::Int(1)
                    }
                }
            }
            b"INSPECT" if a.len() == 3 => {
                let sample = self.clock.sample();
                let table = self.locks.lock().unwrap();
                match table.leases.get(&a[2]) {
                    None => Reply::Map(vec![
                        Reply::bulk("held"),
                        Reply::Int(0),
                        Reply::bulk("state"),
                        Reply::bulk(sample.state.as_str()),
                    ]),
                    Some(lease) => {
                        let valid = if !sample.trusted() {
                            None
                        } else {
                            Some(sample.earliest_ns <= lease.deadline_ms.saturating_mul(1_000_000))
                        };
                        let mut out = vec![Reply::bulk("held"), Reply::Int(1)];
                        if let Reply::Map(mut items) =
                            lease_reply(lease, valid, sample.state.as_str())
                        {
                            out.append(&mut items);
                        }
                        Reply::Map(out)
                    }
                }
            }
            b"HELP" => Reply::Array(vec![
                Reply::bulk("ACQUIRE <resource> <ttl_ms>"),
                Reply::bulk("RENEW <resource> <token> <ttl_ms>"),
                Reply::bulk("RELEASE <resource> <token>"),
                Reply::bulk("INSPECT <resource>"),
            ]),
            _ => Reply::err("ERR unknown subcommand or wrong number of arguments for 'redix.lock'"),
        }
    }
}
