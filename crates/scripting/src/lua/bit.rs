//! LuaBitOp-compatible bit library with signed 32-bit semantics.
use mlua::{Error, Lua, Result, Table, Value, Variadic};

fn arg(v: &Value) -> Result<i32> {
    let n = match v {
        Value::Integer(i) => *i as f64,
        Value::Number(n) => *n,
        Value::String(s) => s
            .to_str()
            .ok()
            .and_then(|x| x.parse::<f64>().ok())
            .ok_or_else(|| Error::runtime("bad argument to bit operation"))?,
        _ => return Err(Error::runtime("bad argument to bit operation")),
    };
    if !n.is_finite() {
        return Ok(0);
    }
    Ok((n as i64) as i32)
}
fn val(v: i32) -> Value {
    Value::Integer(v as i64)
}

pub fn install(lua: &Lua, env: &Table) -> Result<()> {
    let lib = lua.create_table()?;
    lib.set(
        "tobit",
        lua.create_function(|_, v: Value| Ok(val(arg(&v)?)))?,
    )?;
    lib.set(
        "bnot",
        lua.create_function(|_, v: Value| Ok(val(!arg(&v)?)))?,
    )?;
    lib.set(
        "band",
        lua.create_function(|_, args: Variadic<Value>| {
            let mut r: i32 = -1;
            for a in args {
                r &= arg(&a)?;
            }
            Ok(val(r))
        })?,
    )?;
    lib.set(
        "bor",
        lua.create_function(|_, args: Variadic<Value>| {
            let mut r: i32 = 0;
            for a in args {
                r |= arg(&a)?;
            }
            Ok(val(r))
        })?,
    )?;
    lib.set(
        "bxor",
        lua.create_function(|_, args: Variadic<Value>| {
            let mut r: i32 = 0;
            for a in args {
                r ^= arg(&a)?;
            }
            Ok(val(r))
        })?,
    )?;
    lib.set(
        "lshift",
        lua.create_function(|_, (x, n): (Value, Value)| {
            let x = arg(&x)?;
            let n = (arg(&n)? as u32) & 31;
            Ok(val(((x as u32) << n) as i32))
        })?,
    )?;
    lib.set(
        "rshift",
        lua.create_function(|_, (x, n): (Value, Value)| {
            let x = arg(&x)?;
            let n = (arg(&n)? as u32) & 31;
            Ok(val(((x as u32) >> n) as i32))
        })?,
    )?;
    lib.set(
        "arshift",
        lua.create_function(|_, (x, n): (Value, Value)| {
            let x = arg(&x)?;
            let n = (arg(&n)? as u32) & 31;
            Ok(val(x >> n))
        })?,
    )?;
    lib.set(
        "rol",
        lua.create_function(|_, (x, n): (Value, Value)| {
            let x = arg(&x)? as u32;
            let n = (arg(&n)? as u32) & 31;
            Ok(val(x.rotate_left(n) as i32))
        })?,
    )?;
    lib.set(
        "ror",
        lua.create_function(|_, (x, n): (Value, Value)| {
            let x = arg(&x)? as u32;
            let n = (arg(&n)? as u32) & 31;
            Ok(val(x.rotate_right(n) as i32))
        })?,
    )?;
    lib.set(
        "bswap",
        lua.create_function(|_, v: Value| Ok(val(arg(&v)?.swap_bytes())))?,
    )?;
    lib.set(
        "tohex",
        lua.create_function(|l, (v, n): (Value, Option<Value>)| {
            let x = arg(&v)? as u32;
            let mut digits = match n {
                Some(Value::Integer(i)) => i,
                Some(Value::Number(n)) => n as i64,
                Some(Value::Nil) | None => 8,
                _ => return Err(Error::runtime("bad argument to tohex")),
            };
            let upper = digits < 0;
            digits = digits.unsigned_abs().min(8) as i64;
            if !(1..=8).contains(&digits) {
                return Err(Error::runtime("bad argument to tohex"));
            }
            let s = if digits == 8 {
                format!("{x:08x}")
            } else {
                format!("{x:x}")
            };
            let s = if s.len() > digits as usize {
                s[s.len() - digits as usize..].to_string()
            } else {
                format!("{}{}", "0".repeat(digits as usize - s.len()), s)
            };
            l.create_string(if upper { s.to_uppercase() } else { s })
        })?,
    )?;
    env.set("bit", lib)
}
