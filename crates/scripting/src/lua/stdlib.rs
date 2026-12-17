//! Sandbox environment and pure Lua standard libraries.
use super::{bit, json, msgpack, structlib};
use mlua::{Lua, Result, Table, Value};
use std::time::Instant;

pub const GLOBAL_NAMES: &[&str] = &[
    "_G",
    "_VERSION",
    "assert",
    "collectgarbage",
    "coroutine",
    "error",
    "gcinfo",
    "getmetatable",
    "ipairs",
    "load",
    "loadstring",
    "math",
    "next",
    "pairs",
    "pcall",
    "rawequal",
    "rawget",
    "rawset",
    "select",
    "setmetatable",
    "string",
    "table",
    "tonumber",
    "tostring",
    "type",
    "unpack",
    "xpcall",
];

pub fn base_env(lua: &Lua) -> Result<Table> {
    let env = lua.create_table()?;
    let globals = lua.globals();
    for name in GLOBAL_NAMES {
        let v: Value = globals.get(*name)?;
        env.set(*name, v)?;
    }
    env.set("_G", env.clone())?;
    let os = lua.create_table()?;
    let start = Instant::now();
    // Redis restricts the os table to clock(), returning process CPU seconds.
    os.set(
        "clock",
        lua.create_function(move |_, ()| Ok(start.elapsed().as_secs_f64()))?,
    )?;
    env.set("os", os)?;
    json::install(lua, &env)?;
    msgpack::install(lua, &env)?;
    bit::install(lua, &env)?;
    structlib::install(lua, &env)?;
    let handler = lua.create_function(|_, msg: Value| {
        Ok(match msg {
            Value::String(s) => s.to_string_lossy(),
            other => format!("{other:?}"),
        })
    })?;
    env.set("__redis__err__handler", handler)?;
    Ok(env)
}
