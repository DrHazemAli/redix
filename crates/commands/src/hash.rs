use crate::operation::*;
use rr_kernel::{Args, OK, Reply as R};
use rr_keyspace::{Data, Entry};
use std::collections::BTreeMap;
type Hash = BTreeMap<Vec<u8>, Vec<u8>>;
fn load(s: &mut (impl Dataset + ?Sized), k: &[u8]) -> Result<(Hash, Option<i64>), R> {
    match s.get(k) {
        None => Ok((BTreeMap::new(), None)),
        Some(Entry {
            data: Data::Hash(m),
            deadline,
            ..
        }) => Ok((m, deadline)),
        _ => Err(R::err(WRONG)),
    }
}
fn save(s: &mut (impl Dataset + ?Sized), k: &[u8], m: Hash, deadline: Option<i64>) {
    if m.is_empty() {
        s.put(k, None)
    } else {
        s.put(k, Some(Entry::with_deadline(Data::Hash(m), deadline)))
    }
}
pub fn run(name: &str, a: &Args, s: &mut (impl Dataset + ?Sized), t: i64) -> Result<R, R> {
    let k = &a[0];
    if matches!(
        name,
        "HLEN" | "HGET" | "HSTRLEN" | "HEXISTS" | "HKEYS" | "HVALS" | "HGETALL" | "HMGET"
    ) {
        return read(name, a, s);
    }
    let (mut m, deadline) = load(s, k)?;
    match name {
        "HDEL" => {
            let count = a[1..].iter().filter(|f| m.remove(*f).is_some()).count();
            if count == 0 {
                return Ok(R::Int(0));
            }
            save(s, k, m, deadline);
            Ok(R::number(count))
        }
        "HINCRBY" => {
            let x = m.get(&a[1]).map_or(Ok(0), |b| {
                num(b).map_err(|_| R::err("ERR hash value is not an integer"))
            })?;
            let y = x
                .checked_add(num(&a[2])?)
                .ok_or_else(|| R::err("ERR increment or decrement would overflow"))?;
            m.insert(a[1].clone(), y.to_string().into_bytes());
            save(s, k, m, deadline);
            Ok(R::Int(y))
        }
        "HINCRBYFLOAT" => {
            let x = m.get(&a[1]).map_or(Ok(0.0), |b| {
                float(b).map_err(|_| R::err("ERR hash value is not a float"))
            })?;
            if !x.is_finite() {
                return Err(R::err("ERR hash value is not a float"));
            }
            let delta = float(&a[2])?;
            if !delta.is_finite() {
                return Err(R::err("ERR value is not a finite float"));
            }
            let y = x + delta;
            if !y.is_finite() {
                return Err(R::err("ERR increment would produce NaN or Infinity"));
            }
            let out = format_float(y).into_bytes();
            m.insert(a[1].clone(), out.clone());
            save(s, k, m, deadline);
            Ok(R::Bulk(out))
        }
        "HSET" | "HMSET" | "HSETNX" => {
            if name == "HSETNX" && m.contains_key(&a[1]) {
                return Ok(R::Int(0));
            }
            let old = m.len();
            for p in a[1..].chunks_exact(2) {
                m.insert(p[0].clone(), p[1].clone());
            }
            let added = m.len() - old;
            save(s, k, m, deadline);
            if name == "HMSET" {
                Ok(OK)
            } else {
                Ok(R::number(added))
            }
        }
        "HRANDFIELD" => {
            if a.len() >= 2 {
                let count = num(&a[1])?;
                let withvalues = if a.len() == 3 {
                    if !a[2].eq_ignore_ascii_case(b"WITHVALUES") {
                        return Err(R::err(SYNTAX));
                    }
                    true
                } else {
                    false
                };
                if count == 0 || m.is_empty() {
                    return Ok(R::Array(vec![]));
                }
                let fields: Vec<_> = m.iter().collect();
                let len = fields.len();
                let mut out = vec![];
                if count > 0 {
                    let take = (count as usize).min(len);
                    let start = (t.unsigned_abs() as usize) % len;
                    for i in 0..take {
                        let (f, v) = fields[(start + i) % len];
                        out.push(R::Bulk(f.clone()));
                        if withvalues {
                            out.push(R::Bulk(v.clone()));
                        }
                    }
                } else {
                    let total = usize::try_from(count.unsigned_abs()).map_err(|_| R::err(INT))?;
                    if total > 16 << 20 {
                        return Err(R::err("ERR count is out of range"));
                    }
                    let start = (t.unsigned_abs() as usize) % len;
                    for i in 0..total {
                        let (f, v) = fields[(start + i) % len];
                        out.push(R::Bulk(f.clone()));
                        if withvalues {
                            out.push(R::Bulk(v.clone()));
                        }
                    }
                }
                return Ok(R::Pairs(out));
            }
            Ok(match m.iter().next() {
                Some((f, v)) => {
                    if t.unsigned_abs().is_multiple_of(2) {
                        R::Bulk(f.clone())
                    } else {
                        R::Bulk(v.clone())
                    }
                }
                None => R::Null,
            })
        }
        "HSCAN" => {
            let cursor = parse_cursor(&a[1])?;
            let refs: Vec<&[u8]> = a.iter().map(Vec::as_slice).collect();
            let opts = scan_options(&refs, 2, false, true)?;
            let (pattern, count, novalues) = (opts.pattern, opts.count, opts.novalues);
            let mut items: Vec<(Vec<u8>, Vec<u8>)> = m
                .into_iter()
                .filter(|(f, _)| pattern.as_ref().is_none_or(|p| glob(p, f)))
                .collect();
            items.sort();
            let (next, page) = scan_page(items, cursor, count);
            let mut out = vec![];
            for (f, v) in page {
                out.push(R::Bulk(f));
                if !novalues {
                    out.push(R::Bulk(v));
                }
            }
            Ok(R::Array(vec![R::Bulk(next), R::Array(out)]))
        }
        _ => Err(R::err(SYNTAX)),
    }
}
fn read(name: &str, a: &Args, s: &(impl Dataset + ?Sized)) -> Result<R, R> {
    let empty = Hash::new();
    let m = match s.view(&a[0]).map(|e| &e.data) {
        None => &empty,
        Some(Data::Hash(m)) => m,
        _ => return Err(R::err(WRONG)),
    };
    match name {
        "HLEN" => Ok(R::number(m.len())),
        "HGET" => Ok(m.get(&a[1]).cloned().map_or(R::Null, R::Bulk)),
        "HSTRLEN" => Ok(R::number(m.get(&a[1]).map_or(0, Vec::len))),
        "HEXISTS" => Ok(R::Int(m.contains_key(&a[1]) as i64)),
        "HKEYS" => Ok(R::Array(m.keys().cloned().map(R::Bulk).collect())),
        "HVALS" => Ok(R::Array(m.values().cloned().map(R::Bulk).collect())),
        "HGETALL" => Ok(R::Map(
            m.iter()
                .flat_map(|(k, b)| [R::Bulk(k.clone()), R::Bulk(b.clone())])
                .collect(),
        )),
        "HMGET" => Ok(R::Array(
            a[1..]
                .iter()
                .map(|k| m.get(k).cloned().map_or(R::Null, R::Bulk))
                .collect(),
        )),

        _ => Err(R::err(SYNTAX)),
    }
}
