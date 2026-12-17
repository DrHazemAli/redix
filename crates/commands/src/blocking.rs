use crate::operation::*;
use rr_kernel::{Args, Reply as R};
use std::time::Duration;
pub fn parse_timeout(b: &[u8]) -> Result<Duration, R> {
    let s =
        std::str::from_utf8(b).map_err(|_| R::err("ERR timeout is not a float or out of range"))?;
    let x: f64 = s
        .parse()
        .map_err(|_| R::err("ERR timeout is not a float or out of range"))?;
    if !x.is_finite() || x < 0.0 {
        return Err(R::err("ERR timeout is not a float or out of range"));
    }
    Duration::try_from_secs_f64(x).map_err(|_| R::err("ERR timeout is not a float or out of range"))
}
fn op(args: &[&[u8]]) -> Vec<Vec<u8>> {
    args.iter().map(|x| x.to_vec()).collect()
}
pub fn run(name: &str, a: &Args, s: &mut (impl Dataset + ?Sized), t: i64) -> Result<R, R> {
    match name {
        "BLPOP" | "BRPOP" => {
            let _ = parse_timeout(&a[a.len() - 1])?;
            let (inner, from_left) = (if name == "BLPOP" { "LPOP" } else { "RPOP" }, true);
            let _ = from_left;
            for key in &a[..a.len() - 1] {
                let r = super::list::run(inner, &vec![key.clone()], s)?;
                match r {
                    R::Null => continue,
                    R::Error(_) => return Err(r),
                    v => return Ok(R::Array(vec![R::Bulk(key.clone()), v])),
                }
            }
            Ok(R::Abort)
        }
        "BLMOVE" | "BRPOPLPUSH" => {
            let timeout_arg = if name == "BLMOVE" { &a[4] } else { &a[2] };
            parse_timeout(timeout_arg)?;
            let args = if name == "BLMOVE" {
                a[..4].to_vec()
            } else {
                vec![
                    a[0].clone(),
                    a[1].clone(),
                    b"RIGHT".to_vec(),
                    b"LEFT".to_vec(),
                ]
            };
            match super::list::run("LMOVE", &args, s)? {
                R::Null => Ok(R::Abort),
                v @ R::Error(_) => Err(v),
                v => Ok(v),
            }
        }
        "BLMPOP" => {
            parse_timeout(&a[0])?;
            let args = a[1..].to_vec();
            match super::list::run("LMPOP", &args, s)? {
                R::Null => Ok(R::Abort),
                v @ R::Error(_) => Err(v),
                v => Ok(v),
            }
        }
        "BZPOPMIN" | "BZPOPMAX" => {
            let _ = parse_timeout(&a[a.len() - 1])?;
            let inner = if name == "BZPOPMIN" {
                "ZPOPMIN"
            } else {
                "ZPOPMAX"
            };
            for key in &a[..a.len() - 1] {
                let r = super::zset::run(inner, &op(&[key, b"1"]), s, t)?;
                match r {
                    R::Scored(items) if items.is_empty() => continue,
                    R::Scored(mut items) => {
                        let score = items.remove(1);
                        let member = items.remove(0);
                        return Ok(R::Array(vec![R::Bulk(key.clone()), member, score]));
                    }
                    R::Error(_) => return Err(r),
                    _ => continue,
                }
            }
            Ok(R::Abort)
        }
        "BZMPOP" => {
            parse_timeout(&a[0])?;
            let numkeys = num(&a[1])?;
            if numkeys <= 0 {
                return Err(R::err("ERR numkeys should be greater than 0"));
            }
            let n = usize::try_from(numkeys).map_err(|_| R::err(INT))?;
            if 2 + n >= a.len() {
                return Err(R::err(SYNTAX));
            }
            let dir = a[2 + n].to_ascii_uppercase();
            let inner = match dir.as_slice() {
                b"MIN" => "ZPOPMIN",
                b"MAX" => "ZPOPMAX",
                _ => return Err(R::err(SYNTAX)),
            };
            let rest = &a[3 + n..];
            let count = if rest.is_empty() {
                1usize
            } else if rest.len() == 2 && rest[0].eq_ignore_ascii_case(b"COUNT") {
                let c = num(&rest[1])?;
                if c <= 0 {
                    return Err(R::err("ERR count should be greater than 0"));
                }
                usize::try_from(c).map_err(|_| R::err(INT))?
            } else {
                return Err(R::err(SYNTAX));
            };
            let cs = count.to_string().into_bytes();
            for key in &a[2..2 + n] {
                let r = super::zset::run(inner, &op(&[key, &cs]), s, t)?;
                match r {
                    R::Scored(items) if items.is_empty() => continue,
                    R::Scored(items) => {
                        let mut pairs = vec![];
                        for pair in items.chunks_exact(2) {
                            pairs.push(R::Array(vec![pair[0].clone(), pair[1].clone()]));
                        }
                        return Ok(R::Array(vec![R::Bulk(key.clone()), R::Array(pairs)]));
                    }
                    R::Error(_) => return Err(r),
                    _ => continue,
                }
            }
            Ok(R::Abort)
        }
        _ => Err(R::err(SYNTAX)),
    }
}
