//! Exact Lua <-> RESP2/RESP3 value conversion.
use mlua::{Error, Lua, Result, Table, Value};
use rr_kernel::Reply as R;

pub fn to_lua(l: &Lua, r: R, resp: u8) -> Result<Value> {
    Ok(match r {
        R::Bulk(b) => Value::String(l.create_string(b)?),
        R::Null | R::Abort => {
            if resp >= 3 {
                Value::Nil
            } else {
                Value::Boolean(false)
            }
        }
        R::Int(x) => Value::Integer(x as _),
        R::Bool(b) => {
            if resp >= 3 {
                Value::Boolean(b)
            } else {
                Value::Integer(if b { 1 } else { 0 })
            }
        }
        R::Double(x) => {
            if resp >= 3 {
                let t = l.create_table()?;
                t.set("double", x)?;
                Value::Table(t)
            } else {
                Value::String(l.create_string(format_float(x))?)
            }
        }
        R::BigNumber(s) => {
            if resp >= 3 {
                let t = l.create_table()?;
                t.set("big_number", s)?;
                Value::Table(t)
            } else {
                Value::String(l.create_string(s)?)
            }
        }
        R::Verbatim(fmt, data) => {
            if resp >= 3 {
                let t = l.create_table()?;
                let inner = l.create_table()?;
                inner.set("format", l.create_string(fmt)?)?;
                inner.set("string", l.create_string(data)?)?;
                t.set("verbatim_string", inner)?;
                Value::Table(t)
            } else {
                Value::String(l.create_string(data)?)
            }
        }
        R::Error(e) => return Err(Error::runtime(e)),
        R::Simple(s) => {
            let table = l.create_table()?;
            table.set("ok", s)?;
            Value::Table(table)
        }
        R::Status(s) => {
            let table = l.create_table()?;
            table.set("ok", s)?;
            Value::Table(table)
        }
        R::Map(items) => {
            let t = l.create_table()?;
            let map = l.create_table()?;
            let mut it = items.into_iter();
            while let (Some(k), Some(v)) = (it.next(), it.next()) {
                let kv = to_lua(l, k, resp)?;
                let vv = to_lua(l, v, resp)?;
                map.set(kv, vv)?;
            }
            t.set("map", map)?;
            Value::Table(t)
        }
        R::Set(items) => {
            let t = l.create_table()?;
            let set = l.create_table()?;
            for (i, x) in items.into_iter().enumerate() {
                set.raw_set(i + 1, to_lua(l, x, resp)?)?;
            }
            t.set("set", set)?;
            Value::Table(t)
        }
        R::Scored(items)
        | R::Pairs(items)
        | R::Push(items)
        | R::Array(items)
        | R::Multi(items)
        | R::Attribute(items) => {
            let table = l.create_table()?;
            for (i, x) in items.into_iter().enumerate() {
                table.raw_set(i + 1, to_lua(l, x, resp)?)?;
            }
            Value::Table(table)
        }
    })
}

pub fn format_float(x: f64) -> String {
    if x == 0.0 { "0".into() } else { x.to_string() }
}

pub fn convert(lua: &Lua, v: Value, depth: u8, budget: &mut usize) -> Result<R> {
    if depth > 64 || *budget == 0 {
        return Err(Error::runtime("reply too large"));
    }
    *budget -= 1;
    Ok(match v {
        Value::Nil => R::Null,
        Value::Integer(n) => R::Int(n as _),
        Value::Number(n) => R::Int(n as i64),
        Value::Boolean(true) => R::Int(1),
        Value::Boolean(false) => R::Null,
        Value::LightUserData(_) => R::Null,
        Value::String(s) => {
            *budget = budget
                .checked_sub(s.as_bytes().len())
                .ok_or_else(|| Error::runtime("reply too large"))?;
            R::Bulk(s.as_bytes().to_vec())
        }
        Value::Table(t) => convert_table(lua, &t, depth, budget)?,
        _ => R::Null,
    })
}

fn get_string(t: &Table, key: &str) -> Result<Option<String>> {
    let v: Value = t.raw_get(key)?;
    Ok(match v {
        Value::String(s) => Some(s.to_string_lossy()),
        _ => None,
    })
}

fn convert_table(lua: &Lua, t: &Table, depth: u8, budget: &mut usize) -> Result<R> {
    if let Some(e) = get_string(t, "err")? {
        return Ok(R::Error(e));
    }
    if let Some(s) = get_string(t, "ok")? {
        return Ok(R::Simple(s));
    }
    let map_v: Value = t.raw_get("map")?;
    if let Value::Table(m) = map_v {
        let mut items = vec![];
        for pair in m.pairs::<Value, Value>() {
            let (k, v) = pair?;
            items.push(convert(lua, k, depth + 1, budget)?);
            items.push(convert(lua, v, depth + 1, budget)?);
        }
        return Ok(R::Map(items));
    }
    let set_v: Value = t.raw_get("set")?;
    if let Value::Table(s) = set_v {
        let mut items = vec![];
        for pair in s.sequence_values::<Value>() {
            items.push(convert(lua, pair?, depth + 1, budget)?);
        }
        return Ok(R::Set(items));
    }
    let double_v: Value = t.raw_get("double")?;
    match double_v {
        Value::Number(n) => return Ok(R::Double(n)),
        Value::Integer(i) => return Ok(R::Double(i as f64)),
        Value::String(s) => {
            if let Ok(n) = s.to_string_lossy().trim().parse::<f64>() {
                return Ok(R::Double(n));
            }
        }
        _ => {}
    }
    let big_v: Value = t.raw_get("big_number")?;
    if let Value::String(s) = big_v {
        return Ok(R::BigNumber(s.to_string_lossy()));
    }
    let verb_v: Value = t.raw_get("verbatim_string")?;
    if let Value::Table(vt) = verb_v {
        let fmt = get_string(&vt, "format")?.unwrap_or_default();
        let data = get_string(&vt, "string")?.unwrap_or_default();
        return Ok(R::Verbatim(fmt.into_bytes(), data.into_bytes()));
    }
    let mut items = vec![];
    for i in 1.. {
        let x: Value = t.raw_get(i)?;
        if x == Value::Nil {
            break;
        }
        items.push(convert(lua, x, depth + 1, budget)?);
        if items.len() > 1_000_000 {
            return Err(Error::runtime("reply too large"));
        }
    }
    Ok(R::Array(items))
}
