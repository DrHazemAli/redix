//! lua-struct compatible pack/unpack/size library.
use mlua::{Error, Lua, MultiValue, Result, Table, Value};

const MAX_ALIGN: usize = 8;

#[derive(Clone, Copy)]
struct Header {
    big: bool,
    align: usize,
}
impl Header {
    fn native() -> Self {
        Self {
            big: cfg!(target_endian = "big"),
            align: 1,
        }
    }
}

struct Fmt<'a> {
    b: &'a [u8],
    pos: usize,
}
impl<'a> Fmt<'a> {
    fn new(s: &'a [u8]) -> Self {
        Self { b: s, pos: 0 }
    }
    fn peek(&self) -> Option<u8> {
        self.b.get(self.pos).copied()
    }
    fn take(&mut self) -> Option<u8> {
        let c = self.peek()?;
        self.pos += 1;
        Some(c)
    }
    fn num(&mut self, default: usize) -> Result<usize> {
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.pos += 1;
        }
        if start == self.pos {
            return Ok(default);
        }
        let s = std::str::from_utf8(&self.b[start..self.pos])
            .map_err(|_| Error::runtime("invalid number"))?;
        s.parse::<usize>()
            .map_err(|_| Error::runtime("integral size overflow"))
    }
    fn control(&mut self, opt: u8, h: &mut Header) -> Result<()> {
        match opt {
            b' ' => {}
            b'>' => h.big = true,
            b'<' => h.big = false,
            b'=' => h.big = cfg!(target_endian = "big"),
            b'!' => {
                let a = self.num(MAX_ALIGN)?;
                if a == 0 || !a.is_power_of_two() {
                    return Err(Error::runtime(format!("alignment {a} is not a power of 2")));
                }
                h.align = a;
            }
            _ => {
                return Err(Error::runtime(format!(
                    "invalid format option '{}'",
                    opt as char
                )));
            }
        }
        Ok(())
    }
}

fn optsize(f: &mut Fmt, opt: u8) -> Result<Option<usize>> {
    Ok(match opt {
        b'B' | b'b' => Some(1),
        b'H' | b'h' => Some(2),
        b'L' | b'l' => Some(std::mem::size_of::<std::ffi::c_long>()),
        b'T' => Some(std::mem::size_of::<usize>()),
        b'f' => Some(4),
        b'd' => Some(8),
        b'x' => Some(1),
        b'c' => Some(f.num(1)?),
        b'i' | b'I' => {
            let n = f.num(4)?;
            if n > 32 {
                return Err(Error::runtime(format!(
                    "integral size {n} is larger than limit of 32"
                )));
            }
            Some(n)
        }
        b's' => Some(0),
        _ => None,
    })
}

fn align_pad(pos: usize, h: Header, opt: u8, size: usize) -> usize {
    if size == 0 || opt == b'c' {
        return 0;
    }
    let a = size.min(h.align);
    (a - (pos & (a - 1))) & (a - 1)
}

fn value_number(lua: &Lua, v: &Value) -> Result<f64> {
    match v {
        Value::Integer(i) => Ok(*i as f64),
        Value::Number(n) => Ok(*n),
        Value::String(s) => s
            .to_str()
            .ok()
            .and_then(|x| x.trim().parse::<f64>().ok())
            .ok_or_else(|| Error::runtime("number expected")),
        _ => {
            let s = lua.coerce_string(v.clone())?;
            s.and_then(|x| x.to_str().ok().and_then(|s| s.trim().parse::<f64>().ok()))
                .ok_or_else(|| Error::runtime("number expected"))
        }
    }
}

fn value_bytes(lua: &Lua, v: &Value) -> Result<Vec<u8>> {
    match v {
        Value::String(s) => Ok(s.as_bytes().to_vec()),
        _ => {
            let s = lua
                .coerce_string(v.clone())?
                .ok_or_else(|| Error::runtime("string expected"))?;
            Ok(s.as_bytes().to_vec())
        }
    }
}

pub fn install(lua: &Lua, env: &Table) -> Result<()> {
    let lib = lua.create_table()?;
    lib.set(
        "pack",
        lua.create_function(|l, (fmt, args): (mlua::String, MultiValue)| {
            pack(l, &fmt.as_bytes(), &args.into_vec())
        })?,
    )?;
    lib.set(
        "unpack",
        lua.create_function(
            |l, (fmt, data, offset): (mlua::String, mlua::String, Option<i64>)| {
                let off = offset.unwrap_or(1);
                if off < 1 {
                    return Err(Error::runtime("offset must be 1 or greater"));
                }
                let pos = (off - 1) as usize;
                let (mut out, end) = unpack(l, &fmt.as_bytes(), &data.as_bytes(), pos)?;
                out.push_back(Value::Integer((end as i64) + 1));
                Ok(out)
            },
        )?,
    )?;
    lib.set(
        "size",
        lua.create_function(|_, fmt: mlua::String| {
            let fmt_bytes = fmt.as_bytes();
            let mut f = Fmt::new(&fmt_bytes);
            let mut h = Header::native();
            let mut pos = 0usize;
            while let Some(opt) = f.take() {
                let size = optsize(&mut f, opt)?.unwrap_or(0);
                if opt == b's' {
                    return Err(Error::runtime("option 's' has no fixed size"));
                }
                if opt == b'c' && size == 0 {
                    return Err(Error::runtime("option 'c0' has no fixed size"));
                }
                if size == 0 && !opt.is_ascii_alphanumeric() {
                    f.control(opt, &mut h)?;
                    continue;
                }
                pos += align_pad(pos, h, opt, size) + size;
            }
            Ok(Value::Integer(pos as i64))
        })?,
    )?;
    env.set("struct", lib)
}

fn pack(lua: &Lua, fmt: &[u8], args: &[Value]) -> Result<mlua::String> {
    let mut f = Fmt::new(fmt);
    let mut h = Header::native();
    let mut out = Vec::new();
    let mut arg = 0usize;
    while let Some(opt) = f.take() {
        let size_opt = optsize(&mut f, opt)?;
        let size = size_opt.unwrap_or(0);
        let pad = align_pad(out.len(), h, opt, size);
        out.extend(std::iter::repeat_n(0, pad));
        match opt {
            b'b' | b'B' | b'h' | b'H' | b'l' | b'L' | b'T' | b'i' | b'I' => {
                let v = args
                    .get(arg)
                    .ok_or_else(|| Error::runtime("missing integer argument"))?;
                arg += 1;
                let n = value_number(lua, v)? as i64;
                let mut u = n as u64;
                let mut buf = vec![0u8; size];
                if h.big {
                    for i in (0..size).rev() {
                        buf[i] = (u & 0xff) as u8;
                        u >>= 8;
                    }
                } else {
                    for b in buf.iter_mut().take(size) {
                        *b = (u & 0xff) as u8;
                        u >>= 8;
                    }
                }
                out.extend_from_slice(&buf);
            }
            b'x' => out.push(0),
            b'f' => {
                let v = args
                    .get(arg)
                    .ok_or_else(|| Error::runtime("missing float argument"))?;
                arg += 1;
                let x = value_number(lua, v)? as f32;
                let mut b = x.to_bits().to_be_bytes();
                if !h.big {
                    b.reverse();
                }
                out.extend_from_slice(&b[..size.min(4)]);
            }
            b'd' => {
                let v = args
                    .get(arg)
                    .ok_or_else(|| Error::runtime("missing double argument"))?;
                arg += 1;
                let x = value_number(lua, v)?;
                let mut b = x.to_bits().to_be_bytes();
                if !h.big {
                    b.reverse();
                }
                out.extend_from_slice(&b[..size.min(8)]);
            }
            b'c' | b's' => {
                let v = args
                    .get(arg)
                    .ok_or_else(|| Error::runtime("missing string argument"))?;
                arg += 1;
                let bytes = value_bytes(lua, v)?;
                let take = if size == 0 { bytes.len() } else { size };
                if bytes.len() < take {
                    return Err(Error::runtime("string too short"));
                }
                out.extend_from_slice(&bytes[..take]);
                if opt == b's' {
                    out.push(0);
                }
            }
            _ => f.control(opt, &mut h)?,
        }
    }
    lua.create_string(out)
}

fn unpack(lua: &Lua, fmt: &[u8], data: &[u8], start: usize) -> Result<(MultiValue, usize)> {
    let mut f = Fmt::new(fmt);
    let mut h = Header::native();
    let mut pos = start;
    let mut out: Vec<Value> = vec![];
    let too_short = || Error::runtime("data string too short");
    while let Some(opt) = f.take() {
        let size0 = optsize(&mut f, opt)?;
        let size = size0.unwrap_or(0);
        pos += align_pad(pos, h, opt, size);
        match opt {
            b'b' | b'B' | b'h' | b'H' | b'l' | b'L' | b'T' | b'i' | b'I' => {
                if pos + size > data.len() {
                    return Err(too_short());
                }
                let mut u: u64 = 0;
                if h.big {
                    for &b in &data[pos..pos + size] {
                        u = (u << 8) | b as u64;
                    }
                } else {
                    for &b in data[pos..pos + size].iter().rev() {
                        u = (u << 8) | b as u64;
                    }
                }
                if opt.is_ascii_lowercase() && size > 0 && size < 8 {
                    let bits = size * 8;
                    let sign = 1u64 << (bits - 1);
                    if u & sign != 0 {
                        u |= !((1u64 << bits) - 1);
                    }
                }
                let value = if opt.is_ascii_lowercase() {
                    Value::Integer(u as i64)
                } else {
                    Value::Number(u as f64)
                };
                out.push(value);
                pos += size;
            }
            b'x' => {
                if pos >= data.len() {
                    return Err(too_short());
                }
                pos += 1;
            }
            b'f' => {
                if pos + 4 > data.len() {
                    return Err(too_short());
                }
                let b: [u8; 4] = data[pos..pos + 4].try_into().unwrap();
                let x = if h.big {
                    f32::from_be_bytes(b)
                } else {
                    f32::from_le_bytes(b)
                };
                out.push(Value::Number(x as f64));
                pos += 4;
            }
            b'd' => {
                if pos + 8 > data.len() {
                    return Err(too_short());
                }
                let b: [u8; 8] = data[pos..pos + 8].try_into().unwrap();
                let x = if h.big {
                    f64::from_be_bytes(b)
                } else {
                    f64::from_le_bytes(b)
                };
                out.push(Value::Number(x));
                pos += 8;
            }
            b'c' => {
                let n = if size == 0 {
                    let Some(last) = out.last() else {
                        return Err(Error::runtime("format 'c0' needs a previous size"));
                    };
                    let n = value_number(lua, last)? as usize;
                    out.pop();
                    n
                } else {
                    size
                };
                if pos + n > data.len() {
                    return Err(too_short());
                }
                out.push(Value::String(lua.create_string(&data[pos..pos + n])?));
                pos += n;
            }
            b's' => {
                let end = data[pos..]
                    .iter()
                    .position(|&b| b == 0)
                    .ok_or_else(|| Error::runtime("unfinished string in data"))?;
                out.push(Value::String(lua.create_string(&data[pos..pos + end])?));
                pos += end + 1;
            }
            _ => f.control(opt, &mut h)?,
        }
    }
    Ok((MultiValue::from_vec(out), pos))
}
