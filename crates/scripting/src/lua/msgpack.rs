//! cmsgpack library implementing MessagePack encode/decode for Lua values.
use mlua::{Error, Lua, MultiValue, Result, Table, Value};

pub fn install(lua: &Lua, env: &Table) -> Result<()> {
    let lib = lua.create_table()?;
    lib.set(
        "pack",
        lua.create_function(|l, args: MultiValue| {
            let mut out = Vec::new();
            for v in args {
                pack_value(&v, &mut out, 0)?;
            }
            Ok(l.create_string(out))
        })?,
    )?;
    lib.set(
        "unpack",
        lua.create_function(|l, s: mlua::String| {
            let data = s.as_bytes().to_vec();
            let mut pos = 0usize;
            let mut values = Vec::new();
            while pos < data.len() {
                let v = unpack_value(l, &data, &mut pos, 0)?;
                values.push(v);
            }
            Ok(MultiValue::from_vec(values))
        })?,
    )?;
    env.set("cmsgpack", lib)
}

fn pack_value(v: &Value, out: &mut Vec<u8>, depth: usize) -> Result<()> {
    if depth > 64 {
        return Err(Error::runtime("cmsgpack.nest limit reached"));
    }
    match v {
        Value::Nil | Value::LightUserData(_) => out.push(0xc0),
        Value::Boolean(b) => out.push(if *b { 0xc3 } else { 0xc2 }),
        Value::Integer(i) => pack_int(*i, out),
        Value::Number(n) => {
            if n.fract() == 0.0 && *n >= i64::MIN as f64 && *n <= i64::MAX as f64 {
                pack_int(*n as i64, out);
            } else {
                out.push(0xcb);
                out.extend(n.to_be_bytes());
            }
        }
        Value::String(s) => pack_string(&s.as_bytes(), out),
        Value::Table(t) => {
            let len = t.raw_len();
            let mut array = true;
            let mut count = 0usize;
            for pair in t.pairs::<Value, Value>() {
                let (k, _) = pair?;
                count += 1;
                match k {
                    Value::Integer(i) if i >= 1 && (i as usize) <= len => {}
                    Value::Number(n) if n.fract() == 0.0 && n >= 1.0 && (n as usize) <= len => {}
                    _ => array = false,
                }
            }
            if array && count == len {
                if len < 16 {
                    out.push(0x90 | len as u8);
                } else if len <= u16::MAX as usize {
                    out.push(0xdc);
                    out.extend((len as u16).to_be_bytes());
                } else {
                    out.push(0xdd);
                    out.extend((len as u32).to_be_bytes());
                }
                for i in 1..=len {
                    let x: Value = t.raw_get(i)?;
                    pack_value(&x, out, depth + 1)?;
                }
            } else {
                if count < 16 {
                    out.push(0x80 | count as u8);
                } else if count <= u16::MAX as usize {
                    out.push(0xde);
                    out.extend((count as u16).to_be_bytes());
                } else {
                    out.push(0xdf);
                    out.extend((count as u32).to_be_bytes());
                }
                for pair in t.pairs::<Value, Value>() {
                    let (k, val) = pair?;
                    pack_value(&k, out, depth + 1)?;
                    pack_value(&val, out, depth + 1)?;
                }
            }
        }
        other => {
            return Err(Error::runtime(format!(
                "cmsgpack.pack: can't pack {}",
                other.type_name()
            )));
        }
    }
    Ok(())
}

fn pack_int(i: i64, out: &mut Vec<u8>) {
    if (0..=127).contains(&i) {
        out.push(i as u8);
    } else if (-32..=-1).contains(&i) {
        out.push(i as i8 as u8);
    } else if (0..=u8::MAX as i64).contains(&i) {
        out.push(0xcc);
        out.push(i as u8);
    } else if (0..=u16::MAX as i64).contains(&i) {
        out.push(0xcd);
        out.extend((i as u16).to_be_bytes());
    } else if (0..=u32::MAX as i64).contains(&i) {
        out.push(0xce);
        out.extend((i as u32).to_be_bytes());
    } else if i >= 0 {
        out.push(0xcf);
        out.extend((i as u64).to_be_bytes());
    } else if i >= i8::MIN as i64 {
        out.push(0xd0);
        out.push(i as i8 as u8);
    } else if i >= i16::MIN as i64 {
        out.push(0xd1);
        out.extend((i as i16).to_be_bytes());
    } else if i >= i32::MIN as i64 {
        out.push(0xd2);
        out.extend((i as i32).to_be_bytes());
    } else {
        out.push(0xd3);
        out.extend(i.to_be_bytes());
    }
}
fn pack_string(s: &[u8], out: &mut Vec<u8>) {
    let n = s.len();
    if n < 32 {
        out.push(0xa0 | n as u8);
    } else if n <= u8::MAX as usize {
        out.push(0xd9);
        out.push(n as u8);
    } else if n <= u16::MAX as usize {
        out.push(0xda);
        out.extend((n as u16).to_be_bytes());
    } else {
        out.push(0xdb);
        out.extend((n as u32).to_be_bytes());
    }
    out.extend_from_slice(s);
}

fn take<'a>(data: &'a [u8], pos: &mut usize, n: usize) -> Result<&'a [u8]> {
    if *pos + n > data.len() {
        return Err(Error::runtime("cmsgpack: missing bytes"));
    }
    let s = &data[*pos..*pos + n];
    *pos += n;
    Ok(s)
}
fn be16(d: &[u8], p: &mut usize) -> Result<u16> {
    Ok(u16::from_be_bytes(take(d, p, 2)?.try_into().unwrap()))
}
fn be32(d: &[u8], p: &mut usize) -> Result<u32> {
    Ok(u32::from_be_bytes(take(d, p, 4)?.try_into().unwrap()))
}
fn be64(d: &[u8], p: &mut usize) -> Result<u64> {
    Ok(u64::from_be_bytes(take(d, p, 8)?.try_into().unwrap()))
}

fn unpack_value(lua: &Lua, data: &[u8], pos: &mut usize, depth: usize) -> Result<Value> {
    if depth > 64 {
        return Err(Error::runtime("cmsgpack.nest limit reached"));
    }
    let b = take(data, pos, 1)?[0];
    Ok(match b {
        0x00..=0x7f => Value::Integer(b as i64),
        0xe0..=0xff => Value::Integer(b as i8 as i64),
        0xc0 => Value::Nil,
        0xc2 => Value::Boolean(false),
        0xc3 => Value::Boolean(true),
        0xc4 => {
            let n = take(data, pos, 1)?[0] as usize;
            Value::String(lua.create_string(take(data, pos, n)?)?)
        }
        0xc5 => {
            let n = be16(data, pos)? as usize;
            Value::String(lua.create_string(take(data, pos, n)?)?)
        }
        0xc6 => {
            let n = be32(data, pos)? as usize;
            Value::String(lua.create_string(take(data, pos, n)?)?)
        }
        0xca => {
            let bits = be32(data, pos)?;
            Value::Number(f32::from_bits(bits) as f64)
        }
        0xcb => Value::Number(f64::from_bits(be64(data, pos)?)),
        0xcc => Value::Integer(take(data, pos, 1)?[0] as i64),
        0xcd => Value::Integer(be16(data, pos)? as i64),
        0xce => Value::Integer(be32(data, pos)? as i64),
        0xcf => Value::Integer(be64(data, pos)? as i64),
        0xd0 => Value::Integer(take(data, pos, 1)?[0] as i8 as i64),
        0xd1 => Value::Integer(be16(data, pos)? as i16 as i64),
        0xd2 => Value::Integer(be32(data, pos)? as i32 as i64),
        0xd3 => Value::Integer(be64(data, pos)? as i64),
        0xd9 => {
            let n = take(data, pos, 1)?[0] as usize;
            Value::String(lua.create_string(take(data, pos, n)?)?)
        }
        0xda => {
            let n = be16(data, pos)? as usize;
            Value::String(lua.create_string(take(data, pos, n)?)?)
        }
        0xdb => {
            let n = be32(data, pos)? as usize;
            Value::String(lua.create_string(take(data, pos, n)?)?)
        }
        0xdc => {
            let n = be16(data, pos)? as usize;
            let t = lua.create_table()?;
            for i in 1..=n {
                t.raw_set(i, unpack_value(lua, data, pos, depth + 1)?)?;
            }
            Value::Table(t)
        }
        0xdd => {
            let n = be32(data, pos)? as usize;
            if n > 1_000_000 {
                return Err(Error::runtime("cmsgpack: array too large"));
            }
            let t = lua.create_table()?;
            for i in 1..=n {
                t.raw_set(i, unpack_value(lua, data, pos, depth + 1)?)?;
            }
            Value::Table(t)
        }
        0xde => {
            let n = be16(data, pos)? as usize;
            unpack_map(lua, data, pos, n, depth)?
        }
        0xdf => {
            let n = be32(data, pos)? as usize;
            if n > 1_000_000 {
                return Err(Error::runtime("cmsgpack: map too large"));
            }
            unpack_map(lua, data, pos, n, depth)?
        }
        0x80..=0x8f => unpack_map(lua, data, pos, (b & 0x0f) as usize, depth)?,
        0x90..=0x9f => {
            let n = (b & 0x0f) as usize;
            let t = lua.create_table()?;
            for i in 1..=n {
                t.raw_set(i, unpack_value(lua, data, pos, depth + 1)?)?;
            }
            Value::Table(t)
        }
        0xa0..=0xbf => {
            let n = (b & 0x1f) as usize;
            Value::String(lua.create_string(take(data, pos, n)?)?)
        }
        0xd4..=0xd8 => {
            let n = match b {
                0xd4 => 1,
                0xd5 => 2,
                0xd6 => 4,
                0xd7 => 8,
                _ => 16,
            };
            let kind = take(data, pos, 1)?[0];
            let payload = take(data, pos, n)?;
            let t = lua.create_table()?;
            t.raw_set("type", kind)?;
            t.raw_set("data", lua.create_string(payload)?)?;
            Value::Table(t)
        }
        0xc7..=0xc9 => {
            let n = match b {
                0xc7 => take(data, pos, 1)?[0] as usize,
                0xc8 => be16(data, pos)? as usize,
                _ => be32(data, pos)? as usize,
            };
            let kind = take(data, pos, 1)?[0];
            let payload = take(data, pos, n)?;
            let t = lua.create_table()?;
            t.raw_set("type", kind)?;
            t.raw_set("data", lua.create_string(payload)?)?;
            Value::Table(t)
        }
        _ => return Err(Error::runtime("cmsgpack: unknown type byte")),
    })
}

fn unpack_map(lua: &Lua, data: &[u8], pos: &mut usize, n: usize, depth: usize) -> Result<Value> {
    let t = lua.create_table()?;
    for _ in 0..n {
        let k = unpack_value(lua, data, pos, depth + 1)?;
        let v = unpack_value(lua, data, pos, depth + 1)?;
        t.raw_set(k, v)?;
    }
    Ok(Value::Table(t))
}
