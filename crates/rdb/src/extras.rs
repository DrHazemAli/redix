//! Module payloads, key metadata and function dump helpers.
use super::{bad, bytes, crc64, io, string, take};

pub(crate) const RDB_VERSION: u16 = 12;

pub(crate) fn len_any(r: &mut &[u8]) -> io::Result<u64> {
    let b = take::<1>(r)?[0];
    let top = b >> 6;
    Ok(match top {
        0 => b as u64,
        1 => {
            let lo = take::<1>(r)?[0] as u64;
            (((b & 63) as u64) << 8) | lo
        }
        2 => match b {
            128 => u32::from_be_bytes(take(r)?) as u64,
            129 => u64::from_be_bytes(take(r)?),
            _ => return Err(bad()),
        },
        _ => (b & 63) as u64,
    })
}

fn skip_module_io(r: &mut &[u8]) -> io::Result<Vec<u8>> {
    let original_len = r.len();
    let mut work = *r;
    let eof_at;
    loop {
        let op = len_any(&mut work)?;
        match op {
            0 => {
                eof_at = original_len - work.len() - 1;
                break;
            }
            1 | 2 => {
                len_any(&mut work)?;
            }
            3 => {
                take::<4>(&mut work)?;
            }
            4 => {
                take::<8>(&mut work)?;
            }
            5 => {
                string(&mut work)?;
            }
            _ => return Err(bad()),
        }
    }
    let body = r[..eof_at].to_vec();
    *r = work;
    Ok(body)
}

pub(crate) fn read_module_body(r: &mut &[u8], require_eof: bool) -> io::Result<Vec<u8>> {
    let body = skip_module_io(r)?;
    let _ = require_eof;
    Ok(body)
}

pub(crate) fn skip_key_meta(r: &mut &[u8]) -> io::Result<()> {
    let classes = len_any(r)?;
    if classes > 64 {
        return Err(bad());
    }
    for _ in 0..classes {
        take::<4>(r)?;
        let _ = skip_module_io(r)?;
    }
    Ok(())
}

pub(crate) fn skip_hash_template(r: &mut &[u8]) -> io::Result<()> {
    let _id = len_any(r)?;
    let n = len_any(r)?;
    if n == 0 || n > 1_000_000 {
        return Err(bad());
    }
    let mut prev: Option<Vec<u8>> = None;
    for _ in 0..n {
        let field = string(r)?;
        if let Some(p) = &prev
            && field <= *p
        {
            return Err(bad());
        }
        prev = Some(field);
    }
    Ok(())
}

pub(crate) fn skip_slot_info(r: &mut &[u8]) -> io::Result<()> {
    let slot = len_any(r)?;
    let _size = len_any(r)?;
    let _expires = len_any(r)?;
    if slot >= 16384 {
        return Err(bad());
    }
    Ok(())
}

pub(crate) fn skip_module_aux(r: &mut &[u8]) -> io::Result<()> {
    let _module = len_any(r)?;
    let when_op = len_any(r)?;
    if when_op != 2 {
        return Err(bad());
    }
    let _when = len_any(r)?;
    let _ = skip_module_io(r)?;
    Ok(())
}

pub fn encode_functions_dump(codes: &[Vec<u8>]) -> Vec<u8> {
    let mut v = Vec::new();
    for code in codes {
        v.push(245);
        bytes(&mut v, code);
    }
    v.extend_from_slice(&RDB_VERSION.to_le_bytes());
    let c = crc64(&v);
    v.extend_from_slice(&c.to_le_bytes());
    v
}

pub fn decode_functions_dump(payload: &[u8]) -> io::Result<Vec<Vec<u8>>> {
    if payload.len() < 10 {
        return Err(bad());
    }
    let body_len = payload.len() - 10;
    let expected = u64::from_le_bytes(payload[payload.len() - 8..].try_into().unwrap());
    if expected != 0 && expected != crc64(&payload[..payload.len() - 8]) {
        return Err(bad());
    }
    let mut r = &payload[..body_len];
    let mut codes = Vec::new();
    while !r.is_empty() {
        let tag = take::<1>(&mut r)?[0];
        if tag != 245 && tag != 246 {
            return Err(bad());
        }
        codes.push(string(&mut r)?);
    }
    Ok(codes)
}
