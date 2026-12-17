use super::Protocol;
use rr_kernel::{Args, Reply, integer};
use std::io::{self, BufRead, Read, Write};
fn bad() -> io::Error {
    io::ErrorKind::InvalidData.into()
}
fn line(r: &mut impl BufRead) -> io::Result<Vec<u8>> {
    let mut v = vec![];
    r.take(65536).read_until(b'\n', &mut v)?;
    if v.pop() != Some(b'\n') {
        return Err(bad());
    }
    if v.last() == Some(&13) {
        v.pop();
    }
    Ok(v)
}
fn size(b: &[u8]) -> io::Result<usize> {
    integer(b).and_then(|x| x.try_into().ok()).ok_or_else(bad)
}
fn scan_line(buf: &[u8], start: usize) -> io::Result<Option<(&[u8], usize)>> {
    let limit = start.saturating_add(65536);
    let end = limit.min(buf.len());
    let slice = &buf[start..end];
    if let Some(pos) = slice.iter().position(|&b| b == b'\n') {
        let mut content_end = start + pos;
        let next = content_end + 1;
        if content_end > start && buf[content_end - 1] == b'\r' {
            content_end -= 1;
        }
        return Ok(Some((&buf[start..content_end], next)));
    }
    if buf.len() >= limit {
        return Err(bad());
    }
    Ok(None)
}
/// Parse one complete command from `buf` starting at `start`, returning the
/// command and the cursor immediately after it. The caller compacts the buffer
/// once per read batch instead of shifting the suffix for every command.
pub fn parse_buffer(buf: &[u8], start: usize) -> io::Result<Option<(Args, usize)>> {
    if start >= buf.len() {
        return Ok(None);
    }
    let Some((head, mut pos)) = scan_line(buf, start)? else {
        return Ok(None);
    };
    let args = if let Some(c) = head.strip_prefix(b"*") {
        let n = size(c)?;
        if n > 65536 {
            return Err(bad());
        }
        let mut total = 0usize;
        let mut args = Vec::with_capacity(n);
        for _ in 0..n {
            let Some((line, next)) = scan_line(buf, pos)? else {
                return Ok(None);
            };
            pos = next;
            let len = size(line.strip_prefix(b"$").ok_or_else(bad)?)?;
            total = total.checked_add(len).ok_or_else(bad)?;
            if total > 16 * 1024 * 1024 {
                return Err(bad());
            }
            let end = pos.checked_add(len).ok_or_else(bad)?;
            if buf.len() < end.saturating_add(2) {
                return Ok(None);
            }
            if buf[end] != b'\r' || buf[end + 1] != b'\n' {
                return Err(bad());
            }
            args.push(buf[pos..end].to_vec());
            pos = end + 2;
        }
        args
    } else {
        head.split(u8::is_ascii_whitespace)
            .filter(|x| !x.is_empty())
            .map(Vec::from)
            .collect()
    };
    Ok(Some((args, pos)))
}
pub fn read(r: &mut impl BufRead) -> io::Result<Option<Args>> {
    if r.fill_buf()?.is_empty() {
        return Ok(None);
    }
    let h = line(r)?;
    let Some(c) = h.strip_prefix(b"*") else {
        return Ok(Some(
            h.split(u8::is_ascii_whitespace)
                .filter(|x| !x.is_empty())
                .map(Vec::from)
                .collect(),
        ));
    };
    let n = size(c)?;
    if n > 65536 {
        return Err(bad());
    }
    let mut total = 0;
    let mut a = vec![];
    for _ in 0..n {
        let len = size(line(r)?.strip_prefix(b"$").ok_or_else(bad)?)?;
        total += len;
        if total > 16 * 1024 * 1024 {
            return Err(bad());
        }
        let mut b = vec![0; len];
        r.read_exact(&mut b)?;
        let mut crlf = [0; 2];
        r.read_exact(&mut crlf)?;
        if crlf != *b"\r\n" {
            return Err(bad());
        }
        a.push(b);
    }
    Ok(Some(a))
}
fn write_u64(w: &mut impl Write, mut n: u64) -> io::Result<()> {
    let mut buf = [0u8; 20];
    let mut i = 20;
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    w.write_all(&buf[i..])
}
pub fn write(w: &mut impl Write, p: Protocol, r: &Reply) -> io::Result<()> {
    use Reply::*;
    let three = matches!(p, Protocol::Resp3);
    match r {
        Multi(items) => {
            for x in items {
                write(w, p, x)?;
            }
            Ok(())
        }
        Simple(s) => {
            w.write_all(b"+")?;
            w.write_all(s.replace(['\r', '\n'], " ").as_bytes())?;
            w.write_all(b"\r\n")
        }
        Status(x) => {
            w.write_all(b"+")?;
            w.write_all(x.as_bytes())?;
            w.write_all(b"\r\n")
        }
        Error(x) => {
            w.write_all(b"-")?;
            w.write_all(x.replace(['\r', '\n'], " ").as_bytes())?;
            w.write_all(b"\r\n")
        }
        Int(i) => {
            w.write_all(b":")?;
            if *i < 0 {
                w.write_all(b"-")?;
            }
            write_u64(w, i.unsigned_abs())?;
            w.write_all(b"\r\n")
        }
        Bulk(b) => {
            w.write_all(b"$")?;
            write_u64(w, b.len() as u64)?;
            w.write_all(b"\r\n")?;
            w.write_all(b)?;
            w.write_all(b"\r\n")
        }
        Null | Abort if three => w.write_all(b"_\r\n"),
        Null => w.write_all(b"$-1\r\n"),
        Abort => w.write_all(b"*-1\r\n"),
        Double(f) if three => write!(w, ",{f}\r\n"),
        Double(f) => write(w, p, &Bulk(f.to_string().into_bytes())),
        Bool(b) if three => write!(w, "#{}\r\n", if *b { 't' } else { 'f' }),
        Bool(b) => write!(w, ":{}\r\n", if *b { 1 } else { 0 }),
        BigNumber(s) if three => write!(w, "({s}\r\n"),
        BigNumber(s) => write(w, p, &Bulk(s.clone().into_bytes())),
        Verbatim(format, data) if three => {
            let len = format.len() + 1 + data.len();
            write!(w, "={len}\r\n")?;
            w.write_all(format)?;
            w.write_all(b":")?;
            w.write_all(data)?;
            w.write_all(b"\r\n")
        }
        Verbatim(_, data) => write(w, p, &Bulk(data.clone())),
        Attribute(a) if three => {
            write!(w, "|{}\r\n", a.len() / 2)?;
            for x in a {
                write(w, p, x)?
            }
            Ok(())
        }
        Attribute(_) => Ok(()),
        Scored(a) if three => {
            write!(w, "*{}\r\n", a.len() / 2)?;
            for pair in a.chunks_exact(2) {
                w.write_all(b"*2\r\n")?;
                write(w, p, &pair[0])?;
                write(w, p, &pair[1])?;
            }
            Ok(())
        }
        Pairs(a) if three => {
            write!(w, "*{}\r\n", a.len() / 2)?;
            for pair in a.chunks_exact(2) {
                w.write_all(b"*2\r\n")?;
                write(w, p, &pair[0])?;
                write(w, p, &pair[1])?;
            }
            Ok(())
        }
        Push(a) if three => {
            write!(w, ">{}\r\n", a.len())?;
            for x in a {
                write(w, p, x)?
            }
            Ok(())
        }
        Pairs(a) | Push(a) | Scored(a) | Array(a) | Map(a) | Set(a) => {
            let (prefix, n) = match r {
                Map(_) if three => ('%', a.len() / 2),
                Set(_) if three => ('~', a.len()),
                _ => ('*', a.len()),
            };
            write!(w, "{prefix}{n}\r\n")?;
            for x in a {
                write(w, p, x)?
            }
            Ok(())
        }
    }
}
