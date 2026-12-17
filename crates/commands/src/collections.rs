use crate::operation::*;
use rr_kernel::{Args, OK, Reply as R};
use rr_keyspace::{Data, Entry};
pub fn run(n: &str, a: &Args, s: &mut (impl Dataset + ?Sized)) -> Result<R, R> {
    let key = &a[0];
    let old = s.get(key);
    let exists = old.is_some();
    let mut v = old.unwrap_or_else(|| {
        Entry::new(match n.as_bytes()[0] {
            b'H' => Data::Hash(Default::default()),
            b'S' => Data::Set(Default::default()),
            b'Z' => Data::Zset(Default::default()),
            _ => Data::List(Default::default()),
        })
    });
    let wrong = || R::err(WRONG);
    let (result, empty) = match &mut v.data {
        Data::Hash(m) => {
            let r = match n {
                "HLEN" => return Ok(R::number(m.len())),
                "HGET" => return Ok(m.get(&a[1]).cloned().map_or(R::Null, R::Bulk)),
                "HSTRLEN" => return Ok(R::number(m.get(&a[1]).map_or(0, Vec::len))),
                "HEXISTS" => return Ok(R::Int(m.contains_key(&a[1]) as i64)),
                "HKEYS" => return Ok(R::Array(m.keys().cloned().map(R::Bulk).collect())),
                "HVALS" => return Ok(R::Array(m.values().cloned().map(R::Bulk).collect())),
                "HGETALL" => {
                    return Ok(R::Map(
                        m.iter()
                            .flat_map(|(k, b)| [R::Bulk(k.clone()), R::Bulk(b.clone())])
                            .collect(),
                    ));
                }
                "HMGET" => {
                    return Ok(R::Array(
                        a[1..]
                            .iter()
                            .map(|k| m.get(k).cloned().map_or(R::Null, R::Bulk))
                            .collect(),
                    ));
                }
                "HDEL" => {
                    let count = a[1..].iter().filter(|f| m.remove(*f).is_some()).count();
                    if count == 0 {
                        return Ok(R::Int(0));
                    }
                    R::number(count)
                }
                "HINCRBY" => {
                    let x = m.get(&a[1]).map_or(Ok(0), |b| {
                        num(b).map_err(|_| R::err("ERR hash value is not an integer"))
                    })?;
                    let y = x
                        .checked_add(num(&a[2])?)
                        .ok_or_else(|| R::err("ERR increment or decrement would overflow"))?;
                    m.insert(a[1].clone(), y.to_string().into_bytes());
                    R::Int(y)
                }
                "HSET" | "HMSET" | "HSETNX" => {
                    if n == "HSETNX" && m.contains_key(&a[1]) {
                        return Ok(R::Int(0));
                    }
                    let old = m.len();
                    for p in a[1..].chunks_exact(2) {
                        m.insert(p[0].clone(), p[1].clone());
                    }
                    if n == "HMSET" {
                        OK
                    } else {
                        R::number(m.len() - old)
                    }
                }
                _ => return Err(wrong()),
            };
            (r, m.is_empty())
        }
        Data::Set(m) => match n {
            "SCARD" => return Ok(R::number(m.len())),
            "SISMEMBER" => return Ok(R::Int(m.contains(&a[1]) as i64)),
            "SMEMBERS" => return Ok(R::Set(m.iter().cloned().map(R::Bulk).collect())),
            "SADD" | "SREM" => {
                let count = a[1..]
                    .iter()
                    .filter(|k| {
                        if n == "SADD" {
                            m.insert(k.to_vec())
                        } else {
                            m.remove(*k)
                        }
                    })
                    .count();
                if count == 0 {
                    return Ok(R::Int(0));
                }
                (R::number(count), m.is_empty())
            }
            _ => return Err(wrong()),
        },
        Data::List(m) => {
            let r = match n {
                "LLEN" => return Ok(R::number(m.len())),
                "LPOP" | "RPOP" => {
                    let count = if a.len() == 2 {
                        usize::try_from(num(&a[1])?)
                            .map_err(|_| R::err("ERR value is out of range, must be positive"))?
                    } else {
                        1
                    };
                    if !exists {
                        return Ok(R::Null);
                    }
                    if count == 0 {
                        return Ok(R::Array(vec![]));
                    }
                    let mut items = (0..count.min(m.len()))
                        .map(|_| {
                            R::Bulk(
                                if n == "LPOP" {
                                    m.pop_front()
                                } else {
                                    m.pop_back()
                                }
                                .unwrap(),
                            )
                        })
                        .collect::<Vec<_>>();
                    if a.len() == 2 {
                        R::Array(items)
                    } else {
                        items.remove(0)
                    }
                }
                "LPUSH" | "RPUSH" | "LPUSHX" | "RPUSHX" => {
                    if n.ends_with('X') && !exists {
                        return Ok(R::Int(0));
                    }
                    for x in &a[1..] {
                        if n.starts_with('L') {
                            m.push_front(x.clone())
                        } else {
                            m.push_back(x.clone())
                        }
                    }
                    R::number(m.len())
                }
                "LRANGE" | "LTRIM" => {
                    let range = span(m.len(), num(&a[1])?, num(&a[2])?);
                    if n == "LRANGE" {
                        return Ok(R::Array(m.range(range).cloned().map(R::Bulk).collect()));
                    }
                    if !exists {
                        return Ok(OK);
                    }
                    *m = m.range(range).cloned().collect();
                    OK
                }
                "LINDEX" | "LSET" => {
                    let mut i = num(&a[1])?;
                    if i < 0 {
                        i += m.len() as i64
                    }
                    if n == "LINDEX" {
                        return Ok(m.get(i as usize).cloned().map_or(R::Null, R::Bulk));
                    }
                    if !exists {
                        return Err(R::err("ERR no such key"));
                    }
                    *m.get_mut(i as usize)
                        .ok_or_else(|| R::err("ERR index out of range"))? = a[2].clone();
                    OK
                }
                _ => return Err(wrong()),
            };
            (r, m.is_empty())
        }
        Data::Zset(m) => {
            let r = match n {
                "ZCARD" => return Ok(R::number(m.len())),
                "ZSCORE" => return Ok(m.get(&a[1]).copied().map_or(R::Null, R::Double)),
                "ZADD" => {
                    let old = m.len();
                    let mut changed = false;
                    for kv in a[1..].chunks_exact(2) {
                        let score = std::str::from_utf8(&kv[0])
                            .ok()
                            .and_then(|b| b.parse::<f64>().ok())
                            .filter(|x| !x.is_nan())
                            .ok_or_else(|| R::err("ERR value is not a valid float"))?;
                        changed |= m.insert(kv[1].clone(), score) != Some(score);
                    }
                    if !changed {
                        return Ok(R::Int(0));
                    }
                    R::number(m.len() - old)
                }
                "ZREM" => {
                    let count = a[1..].iter().filter(|k| m.remove(*k).is_some()).count();
                    if count == 0 {
                        return Ok(R::Int(0));
                    }
                    R::number(count)
                }
                "ZRANGE" | "ZREVRANGE" => {
                    let scores = a.len() == 4;
                    if scores && !a[3].eq_ignore_ascii_case(b"WITHSCORES") {
                        return Err(R::err(SYNTAX));
                    }
                    let range = span(m.len(), num(&a[1])?, num(&a[2])?);
                    let mut list = m.iter().collect::<Vec<_>>();
                    list.sort_by(|(k, x), (l, y)| x.partial_cmp(y).unwrap().then(k.cmp(l)));
                    if n == "ZREVRANGE" {
                        list.reverse()
                    }
                    let mut out = vec![];
                    for &(k, x) in &list[range] {
                        out.push(R::Bulk(k.clone()));
                        if scores {
                            out.push(R::Double(*x))
                        }
                    }
                    return Ok(if scores {
                        R::Scored(out)
                    } else {
                        R::Array(out)
                    });
                }
                _ => return Err(wrong()),
            };
            (r, m.is_empty())
        }
        _ => return Err(wrong()),
    };
    s.put(key, (!empty).then_some(v));
    Ok(result)
}
