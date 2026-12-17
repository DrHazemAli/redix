//! Sandboxed Lua execution shared by EVAL, SCRIPT and FUNCTION.
use super::stdlib;
use mlua::{ChunkMode, Error, Function, HookTriggers, Lua, Result, Value, Variadic, VmState};
use rr_kernel::{Args, Reply as R, integer};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Debug, Clone)]
pub struct FunctionMeta {
    pub name: String,
    pub flags: Vec<String>,
    pub description: Option<String>,
}
#[derive(Debug, Clone)]
pub struct LibraryMeta {
    pub name: String,
    pub engine: String,
    pub functions: Vec<FunctionMeta>,
}

fn format_number(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

fn lua_arg_bytes(l: &Lua, v: Value) -> Result<Vec<u8>> {
    match v {
        Value::String(s) => Ok(s.as_bytes().to_vec()),
        Value::Integer(i) => Ok(i.to_string().into_bytes()),
        Value::Number(n) => Ok(format_number(n).into_bytes()),
        Value::Boolean(b) => Ok(if b {
            b"true".to_vec()
        } else {
            b"false".to_vec()
        }),
        other => match l.coerce_string(other)? {
            Some(s) => Ok(s.as_bytes().to_vec()),
            None => Err(Error::runtime(
                "Lua redis lib command arguments must be strings or integers",
            )),
        },
    }
}

pub(super) fn parse_metadata(
    code: &[u8],
) -> std::result::Result<(String, String, Vec<u8>), String> {
    if !code.starts_with(b"#!") {
        return Err("Missing library metadata".into());
    }
    let Some(nl) = code.iter().position(|b| *b == b'\n') else {
        return Err("Invalid library metadata".into());
    };
    let line = std::str::from_utf8(&code[..nl]).map_err(|_| "Invalid library metadata")?;
    let mut tokens = line.strip_prefix("#!").unwrap_or("").split_whitespace();
    let engine_tok = tokens.next().unwrap_or("");
    if engine_tok.is_empty() || engine_tok.contains('\r') {
        return Err("Invalid library metadata".into());
    }
    let mut name = None;
    for tok in tokens {
        if tok.contains(['\r', '\n']) {
            return Err("Invalid symbols in library metadata".into());
        }
        if let Some(v) = tok.strip_prefix("name=") {
            if name.is_some() {
                return Err(
                    "Invalid metadata value, name argument was given multiple times".into(),
                );
            }
            name = Some(v.to_string());
        } else if !tok.is_empty() {
            return Err(format!("Invalid metadata value given: {tok}"));
        }
    }
    let Some(name) = name else {
        return Err("Library name was not given".into());
    };
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err("Library names can only contain letters, numbers, or underscores(_) and must be at least one character long".into());
    }
    if !engine_tok.eq_ignore_ascii_case("lua") {
        return Err(format!("Engine '{engine_tok}' not found"));
    }
    Ok((name, "LUA".into(), code[nl..].to_vec()))
}

fn normalize_flags(raw: Vec<String>) -> std::result::Result<Vec<String>, String> {
    let mut out = Vec::new();
    for f in raw {
        let f = f.trim_start_matches('+').to_ascii_lowercase();
        if !matches!(
            f.as_str(),
            "no-writes" | "allow-oom" | "allow-stale" | "no-cluster" | "allow-cross-slot-keys"
        ) {
            return Err(format!("Unknown flag given: {f}"));
        }
        let norm = format!("+{f}");
        if !out.contains(&norm) {
            out.push(norm);
        }
    }
    Ok(out)
}

fn create_lua(kill: Option<Arc<AtomicBool>>) -> Result<Lua> {
    let lua = Lua::new();
    lua.set_memory_limit(32 << 20)?;
    let start = Instant::now();
    lua.set_hook(
        HookTriggers::new().every_nth_instruction(10000),
        move |_, _| {
            if kill.as_ref().is_some_and(|k| k.load(Ordering::Relaxed)) {
                Err(Error::runtime("__SCRIPTKILL__"))
            } else if start.elapsed() > Duration::from_millis(500) {
                Err(Error::runtime("__SCRIPTTIMEOUT__"))
            } else {
                Ok(VmState::Continue)
            }
        },
    )?;
    Ok(lua)
}

fn register_function_from_values(
    args: Variadic<Value>,
    metas: &RefCell<Vec<FunctionMeta>>,
    callbacks: &RefCell<HashMap<String, Function>>,
) -> Result<Value> {
    let vals: Vec<Value> = args.into_iter().collect();
    let (name, callback, flags, description) = if vals.first().is_some_and(|v| v.is_string()) {
        if vals.len() < 2 {
            return Err(Error::runtime(
                "wrong number of arguments to redis.register_function",
            ));
        }
        let name = match &vals[0] {
            Value::String(s) => s.to_string_lossy(),
            _ => unreachable!(),
        };
        let cb = match &vals[1] {
            Value::Function(f) => f.clone(),
            _ => {
                return Err(Error::runtime(
                    "second argument to redis.register_function must be a function",
                ));
            }
        };
        (name, cb, Vec::new(), None)
    } else if let Some(Value::Table(t)) = vals.first() {
        let name_v: Value = t.raw_get("function_name")?;
        let name = match name_v {
            Value::String(s) => s.to_string_lossy(),
            _ => return Err(Error::runtime("function_name must be a string")),
        };
        let cb_v: Value = t.raw_get("callback")?;
        let cb = match cb_v {
            Value::Function(f) => f,
            _ => return Err(Error::runtime("callback must be a function")),
        };
        let mut flags = vec![];
        let fv: Value = t.raw_get("flags")?;
        if let Value::Table(ft) = fv {
            for pair in ft.sequence_values::<Value>() {
                if let Value::String(s) = pair? {
                    flags.push(s.to_string_lossy());
                } else {
                    return Err(Error::runtime("flags must be strings"));
                }
            }
        }
        let dv: Value = t.raw_get("description")?;
        let desc = match dv {
            Value::String(s) => Some(s.to_string_lossy()),
            Value::Nil => None,
            _ => return Err(Error::runtime("description must be a string")),
        };
        (name, cb, flags, desc)
    } else {
        return Err(Error::runtime(
            "redis.register_function expects a name and a callback or a table",
        ));
    };
    if name.is_empty() {
        return Err(Error::runtime(
            "Function names can only contain letters, numbers, or underscores(_) and must be at least one character long",
        ));
    }
    let flags = normalize_flags(flags).map_err(Error::runtime)?;
    if metas.borrow().iter().any(|m| m.name == name) {
        return Err(Error::runtime(format!("Function {name} already exists")));
    }
    metas.borrow_mut().push(FunctionMeta {
        name: name.clone(),
        flags,
        description,
    });
    callbacks.borrow_mut().insert(name, callback);
    Ok(Value::Nil)
}

#[allow(clippy::too_many_arguments)]
fn run_sandbox(
    body: &[u8],
    keys: &[Vec<u8>],
    argv: &[Vec<u8>],
    is_library: bool,
    library_call: Option<&str>,
    invoke: &mut dyn FnMut(Args) -> R,
    kill: Option<Arc<AtomicBool>>,
    sha: &str,
) -> Result<(R, Vec<FunctionMeta>)> {
    let lua = create_lua(kill)?;
    let host = RefCell::new(invoke);
    let resp = std::rc::Rc::new(Cell::new(2u8));
    let metas = std::rc::Rc::new(RefCell::new(Vec::<FunctionMeta>::new()));
    let callbacks = std::rc::Rc::new(RefCell::new(HashMap::<String, Function>::new()));
    let mut out_reply = R::Null;
    let scope_result: Result<()> = lua.scope(|scope| {
        let env = stdlib::base_env(&lua)?;
        for (name, slice) in [("KEYS", keys), ("ARGV", argv)] {
            let t = lua.create_table()?;
            for (i, b) in slice.iter().enumerate() {
                t.raw_set(i + 1, lua.create_string(b)?)?;
            }
            env.set(name, t)?;
        }
        let redis = lua.create_table()?;
        for (name, val) in [
            ("LOG_DEBUG", 0),
            ("LOG_VERBOSE", 1),
            ("LOG_NOTICE", 2),
            ("LOG_WARNING", 3),
            ("REPL_NONE", 0),
            ("REPL_AOF", 1),
            ("REPL_SLAVE", 2),
            ("REPL_REPLICA", 2),
            ("REPL_ALL", 3),
        ] {
            redis.set(name, val)?;
        }
        redis.set("REDIS_VERSION", "7.4.7")?;
        redis.set("REDIS_VERSION_NUM", 0x0007_0407)?;
        for (name, catch) in [("call", false), ("pcall", true)] {
            let host = &host;
            let resp = resp.clone();
            let f = scope.create_function(move |l, args: Variadic<Value>| {
                let mut cmd = vec![];
                for x in args {
                    cmd.push(lua_arg_bytes(l, x)?);
                }
                if cmd.is_empty() {
                    return Err(Error::runtime(
                        "Please specify at least one argument for redis.call()",
                    ));
                }
                let r = (host.borrow_mut())(cmd);
                match r {
                    R::Error(mut e) => {
                        if e.starts_with("ERR unknown command") {
                            e = "ERR Unknown Redis command called from script".into();
                        } else if e.starts_with("ERR wrong number of arguments") {
                            e = "ERR Wrong number of args calling Redis command from script".into();
                        }
                        if catch {
                            let t = l.create_table()?;
                            t.set("err", e)?;
                            Ok(Value::Table(t))
                        } else {
                            Err(Error::runtime(format!("__REDISCMD__{e}")))
                        }
                    }
                    other => convert_reply_to_lua(l, other, resp.get()),
                }
            })?;
            redis.set(name, f)?;
        }
        redis.set(
            "sha1hex",
            lua.create_function(|l, v: Value| {
                let bytes = match v {
                    Value::String(s) => s.as_bytes().to_vec(),
                    other => l
                        .coerce_string(other)?
                        .map(|s| s.as_bytes().to_vec())
                        .unwrap_or_default(),
                };
                l.create_string(crate::sha1_hex(&bytes))
            })?,
        )?;
        redis.set(
            "error_reply",
            lua.create_function(|l, v: Value| {
                let msg = match v {
                    Value::String(s) => s.to_string_lossy(),
                    other => l
                        .coerce_string(other)?
                        .map(|s| s.to_string_lossy())
                        .unwrap_or_default(),
                };
                let t = l.create_table()?;
                t.set("err", msg)?;
                Ok(Value::Table(t))
            })?,
        )?;
        redis.set(
            "status_reply",
            lua.create_function(|l, v: Value| {
                let msg = match v {
                    Value::String(s) => s.to_string_lossy(),
                    other => l
                        .coerce_string(other)?
                        .map(|s| s.to_string_lossy())
                        .unwrap_or_default(),
                };
                let t = l.create_table()?;
                t.set("ok", msg)?;
                Ok(Value::Table(t))
            })?,
        )?;
        redis.set(
            "log",
            lua.create_function(|l, args: Variadic<Value>| {
                let mut parts = vec![];
                for a in args {
                    match a {
                        Value::String(s) => parts.push(s.to_string_lossy()),
                        other => parts.push(
                            l.coerce_string(other)?
                                .map(|s| s.to_string_lossy())
                                .unwrap_or_default(),
                        ),
                    }
                }
                eprintln!("[lua] {}", parts.join(" "));
                Ok(Value::Nil)
            })?,
        )?;
        let resp_set = resp.clone();
        redis.set(
            "setresp",
            lua.create_function(move |_, v: Value| {
                let n = match v {
                    Value::Integer(i) => i,
                    Value::Number(n) => n as i64,
                    _ => return Err(Error::runtime("RESP version must be 2 or 3")),
                };
                if !matches!(n, 2 | 3) {
                    return Err(Error::runtime("RESP version must be 2 or 3"));
                }
                resp_set.set(n as u8);
                Ok(Value::Nil)
            })?,
        )?;
        redis.set(
            "replicate_commands",
            lua.create_function(|_, ()| Ok(Value::Boolean(true)))?,
        )?;
        redis.set(
            "set_repl",
            lua.create_function(|_, _: Value| Ok(Value::Nil))?,
        )?;
        redis.set(
            "breakpoint",
            lua.create_function(|_, ()| Ok(Value::Boolean(false)))?,
        )?;
        redis.set(
            "debug",
            lua.create_function(|_, _: Variadic<Value>| Ok(Value::Nil))?,
        )?;
        redis.set(
            "acl_check_cmd",
            lua.create_function(|_, _: Variadic<Value>| Ok(Value::Boolean(true)))?,
        )?;
        if is_library {
            let metas2 = metas.clone();
            let callbacks2 = callbacks.clone();
            let f = scope.create_function(move |_, args: Variadic<Value>| {
                register_function_from_values(args, &metas2, &callbacks2)
            })?;
            redis.set("register_function", f)?;
        }
        env.set("redis", redis)?;
        let result = lua
            .load(body)
            .set_mode(ChunkMode::Text)
            .set_environment(env)
            .call::<Value>(());
        let val = result?;
        if let Some(fname) = library_call {
            let cb = callbacks
                .borrow()
                .get(fname)
                .cloned()
                .ok_or_else(|| Error::runtime("Function not found"))?;
            let keys_t = lua.create_table()?;
            for (i, k) in keys.iter().enumerate() {
                keys_t.raw_set(i + 1, lua.create_string(k)?)?;
            }
            let args_t = lua.create_table()?;
            for (i, a) in argv.iter().enumerate() {
                args_t.raw_set(i + 1, lua.create_string(a)?)?;
            }
            let r: Value = cb.call((keys_t, args_t))?;
            let mut budget = 16 << 20;
            out_reply = convert_lua_to_reply(&lua, r, 0, &mut budget)?;
        } else if !is_library {
            let mut budget = 16 << 20;
            out_reply = convert_lua_to_reply(&lua, val, 0, &mut budget)?;
        }
        Ok(())
    });
    if let Err(e) = scope_result {
        return Ok((format_error(&e, sha), Vec::new()));
    }
    let out_meta = metas.borrow().clone();
    Ok((out_reply, out_meta))
}

fn convert_reply_to_lua(l: &Lua, r: R, resp: u8) -> Result<Value> {
    super::convert::to_lua(l, r, resp)
}
fn convert_lua_to_reply(l: &Lua, v: Value, depth: u8, budget: &mut usize) -> Result<R> {
    super::convert::convert(l, v, depth, budget)
}

fn format_error(e: &Error, sha: &str) -> R {
    let raw = e.to_string();
    if raw.contains("__SCRIPTKILL__") {
        return R::err("ERR Script killed by user with SCRIPT KILL...");
    }
    if raw.contains("__SCRIPTTIMEOUT__") {
        return R::err("ERR Script exceeded time limit");
    }
    let marker = "__REDISCMD__";
    if let Some(pos) = raw.find(marker) {
        let mut msg = raw[pos + marker.len()..].to_string();
        if let Some(end) = msg.find(" stack traceback:") {
            msg.truncate(end);
        }
        if let Some(end) = msg.find("\n\t") {
            msg.truncate(end);
        }
        return R::Error(format!("{msg} script: {sha}, on @user_script:1."));
    }
    let mut msg = raw
        .trim_start_matches("runtime error: ")
        .trim_start_matches("syntax error: ")
        .to_string();
    if let Some(end) = msg.find(" stack traceback:") {
        msg.truncate(end);
    }
    if let Some(end) = msg.find("\n\t") {
        msg.truncate(end);
    }
    if let Some(pos) = msg.find(".rs:") {
        let rest = &msg[pos + 3..];
        if let Some(end) = rest.find(": ") {
            msg = rest[end + 2..].to_string();
        }
    }
    if msg.starts_with("ERR ") {
        R::Error(format!("{msg} script: {sha}, on @user_script:1."))
    } else {
        R::Error(format!(
            "ERR user_script:1: {msg} script: {sha}, on @user_script:1."
        ))
    }
}

fn r_error_text(r: &R) -> String {
    match r {
        R::Error(m) => {
            let suffix = " script: , on @user_script:1.";
            m.strip_suffix(suffix).unwrap_or(m).to_string()
        }
        _ => "library load failed".into(),
    }
}

pub fn eval(args: &Args, invoke: impl FnMut(Args) -> R) -> R {
    eval_guarded(args, invoke, None, None)
}
pub fn eval_script(
    script: &[u8],
    args_after_name: &[Vec<u8>],
    invoke: impl FnMut(Args) -> R,
    kill: Option<Arc<AtomicBool>>,
    wrote: Option<Arc<AtomicBool>>,
) -> R {
    let mut args = vec![script.to_vec()];
    args.extend_from_slice(args_after_name);
    eval_guarded(&args, invoke, kill, wrote)
}
pub fn eval_guarded(
    args: &Args,
    mut invoke: impl FnMut(Args) -> R,
    kill: Option<Arc<AtomicBool>>,
    wrote: Option<Arc<AtomicBool>>,
) -> R {
    let _ = wrote;
    let Some(n) = integer(&args[1])
        .and_then(|i| usize::try_from(i).ok())
        .filter(|i| *i <= args.len() - 2)
    else {
        return R::err("ERR Number of keys can't be greater than number of args");
    };
    let keys = args[2..2 + n].to_vec();
    let argv = args[2 + n..].to_vec();
    let sha = crate::sha1_hex(&args[0]);
    match run_sandbox(&args[0], &keys, &argv, false, None, &mut invoke, kill, &sha) {
        Ok((r, _)) => r,
        Err(e) => format_error(&e, &sha),
    }
}

pub fn validate_library(code: &[u8]) -> std::result::Result<LibraryMeta, String> {
    let (name, engine, body) = parse_metadata(code)?;
    let sha = crate::sha1_hex(code);
    let mut invoke =
        |_a: Args| -> R { R::err("ERR redis.call is not allowed during library load") };
    let (reply, metas) = run_sandbox(&body, &[], &[], true, None, &mut invoke, None, &sha)
        .map_err(|e| r_error_text(&format_error(&e, &sha)))?;
    if let R::Error(m) = &reply {
        return Err(m.clone());
    }
    if metas.is_empty() {
        return Err("No functions registered".into());
    }
    Ok(LibraryMeta {
        name,
        engine,
        functions: metas,
    })
}

pub fn call_function(
    code: &[u8],
    function: &str,
    keys: &[Vec<u8>],
    args: &[Vec<u8>],
    mut invoke: impl FnMut(Args) -> R,
    kill: Option<Arc<AtomicBool>>,
    wrote: Option<Arc<AtomicBool>>,
) -> R {
    let _ = wrote;
    let Ok((_name, _engine, body)) = parse_metadata(code) else {
        return R::err("ERR Invalid library code");
    };
    let sha = crate::sha1_hex(code);
    match run_sandbox(
        &body,
        keys,
        args,
        true,
        Some(function),
        &mut invoke,
        kill,
        &sha,
    ) {
        Ok((r, _)) => r,
        Err(e) => format_error(&e, &sha),
    }
}
