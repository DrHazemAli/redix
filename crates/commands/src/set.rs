use crate::operation::*;
use rr_kernel::{Args, Reply as R};
use rr_keyspace::{Data, Entry};
use std::collections::BTreeSet;
type Set = BTreeSet<Vec<u8>>;
fn load(s: &mut (impl Dataset + ?Sized), k: &[u8]) -> Result<(Set, Option<i64>, bool), R> {
    match s.get(k) {
        None => Ok((BTreeSet::new(), None, false)),
        Some(Entry {
            data: Data::Set(m),
            deadline,
            ..
        }) => Ok((m, deadline, true)),
        _ => Err(R::err(WRONG)),
    }
}
fn save(s: &mut (impl Dataset + ?Sized), k: &[u8], m: Set, deadline: Option<i64>) {
    if m.is_empty() {
        s.put(k, None)
    } else {
        s.put(k, Some(Entry::with_deadline(Data::Set(m), deadline)))
    }
}
fn load_set(s: &mut (impl Dataset + ?Sized), k: &[u8]) -> Result<Set, R> {
    Ok(load(s, k)?.0)
}
pub fn run(name: &str, a: &Args, s: &mut (impl Dataset + ?Sized), t: i64) -> Result<R, R> {
    let k = &a[0];
    match name {
        "SDIFF" | "SINTER" | "SUNION" | "SDIFFSTORE" | "SINTERSTORE" | "SUNIONSTORE" => {
            let is_store = name.ends_with("STORE");
            let (start, dest) = if is_store {
                (1, Some(&a[0]))
            } else {
                (0, None)
            };
            let mut iter = a[start..].iter();
            let first = load_set(s, iter.next().ok_or_else(|| R::err(SYNTAX))?)?;
            let mut result = first;
            for key in iter {
                let other = load_set(s, key)?;
                match name {
                    "SDIFF" | "SDIFFSTORE" => {
                        result.retain(|x| !other.contains(x));
                    }
                    "SINTER" | "SINTERSTORE" => {
                        result.retain(|x| other.contains(x));
                    }
                    _ => {
                        result.extend(other);
                    }
                }
            }
            if let Some(dest) = dest {
                let len = result.len();
                save(s, dest, result, None);
                Ok(R::number(len))
            } else {
                Ok(R::Set(result.into_iter().map(R::Bulk).collect()))
            }
        }
        "SINTERCARD" => {
            let numkeys = num(&a[0])?;
            if numkeys <= 0 {
                return Err(R::err("ERR numkeys should be greater than 0"));
            }
            let n = usize::try_from(numkeys).map_err(|_| R::err(INT))?;
            if 1 + n > a.len() {
                return Err(R::err(SYNTAX));
            }
            let mut limit = 0usize;
            let rest = &a[1 + n..];
            if !rest.is_empty() {
                if rest.len() != 2 || !rest[0].eq_ignore_ascii_case(b"LIMIT") {
                    return Err(R::err(SYNTAX));
                }
                let l = num(&rest[1])?;
                if l < 0 {
                    return Err(R::err("ERR LIMIT can't be negative"));
                }
                limit = usize::try_from(l).map_err(|_| R::err(INT))?;
            }
            let mut result = load_set(s, &a[1])?;
            for key in &a[2..1 + n] {
                let other = load_set(s, key)?;
                result.retain(|x| other.contains(x));
            }
            let len = if limit > 0 {
                result.len().min(limit)
            } else {
                result.len()
            };
            Ok(R::number(len))
        }
        "SSCAN" => {
            let cursor = parse_cursor(&a[1])?;
            let refs: Vec<&[u8]> = a.iter().map(Vec::as_slice).collect();
            let opts = scan_options(&refs, 2, false, false)?;
            let (pattern, count) = (opts.pattern, opts.count);
            let (m, _, _) = load(s, k)?;
            let items: Vec<Vec<u8>> = m
                .into_iter()
                .filter(|x| pattern.as_ref().is_none_or(|p| glob(p, x)))
                .collect();
            let (next, page) = scan_page(items, cursor, count);
            Ok(R::Array(vec![
                R::Bulk(next),
                R::Array(page.into_iter().map(R::Bulk).collect()),
            ]))
        }
        _ => run_mut(name, k, a, s, t),
    }
}
fn run_mut(
    name: &str,
    k: &[u8],
    a: &Args,
    s: &mut (impl Dataset + ?Sized),
    t: i64,
) -> Result<R, R> {
    if matches!(name, "SCARD" | "SISMEMBER" | "SMISMEMBER" | "SMEMBERS") {
        return read(name, a, s);
    }
    let (mut m, deadline, exists) = load(s, k)?;
    match name {
        "SADD" | "SREM" => {
            let count = a[1..]
                .iter()
                .filter(|x| {
                    if name == "SADD" {
                        m.insert(x.to_vec())
                    } else {
                        m.remove(*x)
                    }
                })
                .count();
            if count == 0 {
                return Ok(R::Int(0));
            }
            save(s, k, m, deadline);
            Ok(R::number(count))
        }
        "SPOP" => {
            let count = if a.len() == 2 {
                let c = num(&a[1])?;
                Some(
                    usize::try_from(c)
                        .map_err(|_| R::err("ERR value is out of range, must be positive"))?,
                )
            } else {
                None
            };
            if !exists {
                return Ok(if count.is_some() {
                    R::Array(vec![])
                } else {
                    R::Null
                });
            }
            let mut items: Vec<_> = m.iter().cloned().collect();
            let start = (t.unsigned_abs() as usize) % items.len().max(1);
            items.rotate_left(start);
            match count {
                Some(c) => {
                    if c == 0 {
                        return Ok(R::Array(vec![]));
                    }
                    let take = c.min(items.len());
                    let picked: Vec<_> = items.drain(..take).collect();
                    for x in &picked {
                        m.remove(x);
                    }
                    save(s, k, m, deadline);
                    Ok(R::Array(picked.into_iter().map(R::Bulk).collect()))
                }
                None => {
                    let x = items.remove(0);
                    m.remove(&x);
                    save(s, k, m, deadline);
                    Ok(R::Bulk(x))
                }
            }
        }
        "SRANDMEMBER" => {
            if a.len() == 2 {
                let count = num(&a[1])?;
                if !exists || m.is_empty() || count == 0 {
                    return Ok(R::Array(vec![]));
                }
                let items: Vec<_> = m.iter().cloned().collect();
                let len = items.len();
                let start = (t.unsigned_abs() as usize) % len;
                if count > 0 {
                    let take = (count as usize).min(len);
                    return Ok(R::Array(
                        (0..take)
                            .map(|i| R::Bulk(items[(start + i) % len].clone()))
                            .collect(),
                    ));
                }
                let total = usize::try_from(count.unsigned_abs()).map_err(|_| R::err(INT))?;
                if total > 16 << 20 {
                    return Err(R::err("ERR count is out of range"));
                }
                return Ok(R::Array(
                    (0..total)
                        .map(|i| R::Bulk(items[(start + i) % len].clone()))
                        .collect(),
                ));
            }
            if !exists || m.is_empty() {
                return Ok(R::Null);
            }
            let items: Vec<_> = m.iter().collect();
            Ok(R::Bulk(
                items[(t.unsigned_abs() as usize) % items.len()].clone(),
            ))
        }
        "SMOVE" => {
            let source = &a[0];
            let dest = &a[1];
            let member = &a[2];
            if !exists {
                return Ok(R::Int(0));
            }
            if !m.remove(member) {
                return Ok(R::Int(0));
            }
            if source == dest {
                m.insert(member.clone());
                return Ok(R::Int(1));
            }
            save(s, source, m, deadline);
            let (mut dm, ddeadline, _de) = load(s, dest)?;
            dm.insert(member.clone());
            save(s, dest, dm, ddeadline);
            Ok(R::Int(1))
        }
        _ => Err(R::err(SYNTAX)),
    }
}
fn read(name: &str, a: &Args, s: &(impl Dataset + ?Sized)) -> Result<R, R> {
    let empty = Set::new();
    let m = match s.view(&a[0]).map(|e| &e.data) {
        None => &empty,
        Some(Data::Set(m)) => m,
        _ => return Err(R::err(WRONG)),
    };
    match name {
        "SCARD" => Ok(R::number(m.len())),
        "SISMEMBER" => Ok(R::Int(m.contains(&a[1]) as i64)),
        "SMISMEMBER" => Ok(R::Array(
            a[1..]
                .iter()
                .map(|x| R::Int(m.contains(x) as i64))
                .collect(),
        )),
        "SMEMBERS" => Ok(R::Set(m.iter().cloned().map(R::Bulk).collect())),

        _ => Err(R::err(SYNTAX)),
    }
}
