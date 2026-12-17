//! Decode compact representations without borrowing untrusted lengths as capacities.
use super::{Data, bad, count, io, string, take};
fn slice<'a>(r: &mut &'a [u8], n: usize) -> io::Result<&'a [u8]> {
    let (v, tail) = r.split_at_checked(n).ok_or_else(bad)?;
    *r = tail;
    Ok(v)
}
fn byte(r: &mut &[u8]) -> io::Result<usize> {
    Ok(take::<1>(r)?[0] as usize)
}
pub fn lzf(r: &mut &[u8]) -> io::Result<Vec<u8>> {
    let n = count(r)?;
    let target = count(r)?;
    if target > 512 << 20 {
        return Err(bad());
    }
    let mut input = slice(r, n)?;
    let mut out = vec![];
    while !input.is_empty() {
        let b = byte(&mut input)?;
        if b < 32 {
            out.extend_from_slice(slice(&mut input, b + 1)?)
        } else {
            let mut len = b >> 5;
            if len == 7 {
                len += byte(&mut input)?
            }
            let offset = 1 + ((b & 31) << 8) + byte(&mut input)?;
            if offset > out.len() {
                return Err(bad());
            }
            for _ in 0..len + 2 {
                out.push(out[out.len() - offset])
            }
        }
        if out.len() > target {
            return Err(bad());
        }
    }
    if out.len() != target {
        return Err(bad());
    }
    Ok(out)
}
fn signed(r: &mut &[u8], width: usize) -> io::Result<Vec<u8>> {
    let b = slice(r, width)?;
    let mut a = [if b[width - 1] & 128 != 0 { 255 } else { 0 }; 8];
    a[..width].copy_from_slice(b);
    Ok(i64::from_le_bytes(a).to_string().into_bytes())
}
pub(crate) fn unpack(mut r: &[u8]) -> io::Result<Vec<Vec<u8>>> {
    let bytes = r.len();
    if u32::from_le_bytes(take(&mut r)?) as usize != bytes {
        return Err(bad());
    }
    let expected = u16::from_le_bytes(take(&mut r)?);
    let mut values = vec![];
    loop {
        let before = r.len();
        let tag = byte(&mut r)?;
        let value = match tag {
            0..=127 => tag.to_string().into_bytes(),
            128..=191 => slice(&mut r, tag & 63)?.to_vec(),
            192..=223 => {
                let x = ((tag & 31) << 8) + byte(&mut r)?;
                ((x as i16) << 3 >> 3).to_string().into_bytes()
            }
            224..=239 => {
                let n = ((tag & 15) << 8) + byte(&mut r)?;
                slice(&mut r, n)?.to_vec()
            }
            240 => {
                let n = u32::from_le_bytes(take(&mut r)?) as usize;
                slice(&mut r, n)?.to_vec()
            }
            241..=244 => signed(&mut r, [2, 3, 4, 8][tag - 241])?,
            255 if r.is_empty() => break,
            _ => return Err(bad()),
        };
        let len = before - r.len();
        let width = match len {
            0..=127 => 1,
            128..=16382 => 2,
            16383..=2097150 => 3,
            2097151..=268435454 => 4,
            _ => 5,
        };
        let mut decoded = 0;
        for i in 0..width {
            let b = byte(&mut r)?;
            if (b >= 128) != (i > 0) {
                return Err(bad());
            }
            decoded = (decoded << 7) | (b & 127)
        }
        if decoded != len {
            return Err(bad());
        }
        values.push(value)
    }
    if expected != u16::MAX && expected as usize != values.len() {
        return Err(bad());
    }
    Ok(values)
}
pub fn read(tag: u8, r: &mut &[u8]) -> io::Result<Data> {
    if tag == 18 {
        let nodes = count(r)?;
        let mut list = std::collections::VecDeque::new();
        for _ in 0..nodes {
            match count(r)? {
                1 => list.push_back(string(r)?),
                2 => list.extend(unpack(&string(r)?)?),
                _ => return Err(bad()),
            }
        }
        if list.is_empty() {
            return Err(bad());
        }
        return Ok(Data::List(list));
    }
    let bytes = string(r)?;
    if tag == 11 {
        let mut a = bytes.as_slice();
        let width = u32::from_le_bytes(take(&mut a)?) as usize;
        let n = u32::from_le_bytes(take(&mut a)?) as usize;
        if !matches!(width, 2 | 4 | 8) || n.checked_mul(width) != Some(a.len()) {
            return Err(bad());
        }
        return Ok(Data::Set(
            (0..n)
                .map(|_| signed(&mut a, width))
                .collect::<io::Result<_>>()?,
        ));
    }
    let items = unpack(&bytes)?;
    if tag == 20 {
        return Ok(Data::Set(items.into_iter().collect()));
    }
    let mut it = items.into_iter();
    let mut hash = std::collections::BTreeMap::new();
    let mut zset = std::collections::BTreeMap::new();
    while let Some(k) = it.next() {
        let v = it.next().ok_or_else(bad)?;
        if tag == 16 {
            hash.insert(k, v);
        } else {
            let x = std::str::from_utf8(&v)
                .ok()
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|x| !x.is_nan())
                .ok_or_else(bad)?;
            zset.insert(k, x);
        }
    }
    Ok(if tag == 16 {
        Data::Hash(hash)
    } else {
        Data::Zset(zset)
    })
}

fn ziplist_prev(p: &mut &[u8]) -> io::Result<()> {
    let b = byte(p)?;
    if b == 254 {
        slice(p, 4)?;
    }
    Ok(())
}
pub fn ziplist(blob: &[u8]) -> io::Result<Vec<Vec<u8>>> {
    if blob.len() < 11 {
        return Err(bad());
    }
    let total = u32::from_le_bytes(blob[0..4].try_into().unwrap()) as usize;
    if total != blob.len() {
        return Err(bad());
    }
    let mut r = &blob[10..];
    let mut out = vec![];
    while !r.is_empty() {
        if r[0] == 255 {
            if r.len() != 1 {
                return Err(bad());
            }
            return Ok(out);
        }
        ziplist_prev(&mut r)?;
        let enc = byte(&mut r)?;
        let val = match enc & 0xc0 {
            0x00 => slice(&mut r, enc & 0x3f)?.to_vec(),
            0x40 => {
                let b = byte(&mut r)?;
                let len = ((enc & 0x3f) << 8) | b;
                slice(&mut r, len)?.to_vec()
            }
            0x80 if enc == 0x80 => {
                let len = u32::from_be_bytes(take::<4>(&mut r)?) as usize;
                slice(&mut r, len)?.to_vec()
            }
            0x80 => return Err(bad()),
            _ => match enc {
                0xc0 => signed(&mut r, 2)?,
                0xd0 => signed(&mut r, 4)?,
                0xe0 => signed(&mut r, 8)?,
                0xf0 => {
                    let b = slice(&mut r, 3)?;
                    let mut a = [if b[2] & 0x80 != 0 { 255 } else { 0 }; 8];
                    a[..3].copy_from_slice(b);
                    i64::from_le_bytes(a).to_string().into_bytes()
                }
                0xfe => {
                    let b = byte(&mut r)? as u8 as i8;
                    b.to_string().into_bytes()
                }
                0xf1..=0xfd => ((enc & 0x0f) - 1).to_string().into_bytes(),
                _ => return Err(bad()),
            },
        };
        out.push(val);
    }
    Err(bad())
}
fn zipmap_len(p: &mut &[u8]) -> io::Result<Option<usize>> {
    let b = byte(p)?;
    if b == 255 {
        return Ok(None);
    }
    if b < 254 {
        return Ok(Some(b));
    }
    if b == 254 {
        return Ok(Some(u32::from_le_bytes(take::<4>(p)?) as usize));
    }
    Err(bad())
}
pub fn zipmap(blob: &[u8]) -> io::Result<Vec<(Vec<u8>, Vec<u8>)>> {
    if blob.is_empty() {
        return Err(bad());
    }
    let mut r = &blob[1..];
    let mut out = vec![];
    while let Some(klen) = zipmap_len(&mut r)? {
        let key = slice(&mut r, klen)?.to_vec();
        let Some(vlen) = zipmap_len(&mut r)? else {
            return Err(bad());
        };
        let _free = byte(&mut r)?;
        let val = slice(&mut r, vlen)?.to_vec();
        slice(&mut r, _free)?;
        out.push((key, val));
    }
    if !r.is_empty() {
        return Err(bad());
    }
    Ok(out)
}
