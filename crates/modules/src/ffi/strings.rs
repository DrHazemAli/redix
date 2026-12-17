//! RedisModuleString creation and conversion APIs.
use super::*;

pub(crate) extern "C" fn rm_create_string(
    _ctx: *mut CtxRepr,
    ptr: *const c_char,
    len: usize,
) -> *mut c_void {
    redix_module_create_string_buf(std::ptr::null_mut(), ptr, len)
}
pub(crate) extern "C" fn rm_create_string_from_longlong(
    _ctx: *mut CtxRepr,
    v: c_longlong,
) -> *mut c_void {
    rstring(v.to_string().into_bytes()) as *mut c_void
}
pub(crate) extern "C" fn rm_create_string_from_ulonglong(
    _ctx: *mut CtxRepr,
    v: c_ulonglong,
) -> *mut c_void {
    rstring(v.to_string().into_bytes()) as *mut c_void
}
pub(crate) extern "C" fn rm_create_string_from_double(
    _ctx: *mut CtxRepr,
    v: c_double,
) -> *mut c_void {
    let s = if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    };
    rstring(s.into_bytes()) as *mut c_void
}
pub(crate) extern "C" fn rm_create_string_from_longdouble(
    _ctx: *mut CtxRepr,
    _v: c_double,
    _human: c_int,
) -> *mut c_void {
    rstring(b"0".to_vec()) as *mut c_void
}
pub(crate) extern "C" fn rm_create_string_from_string(
    _ctx: *mut CtxRepr,
    s: *const c_void,
) -> *mut c_void {
    let data = with_string(s).map(|x| x.data.clone()).unwrap_or_default();
    rstring(data) as *mut c_void
}
pub(crate) extern "C" fn rm_create_string_from_streamid(
    _ctx: *mut CtxRepr,
    id: *const c_ulonglong,
) -> *mut c_void {
    let (ms, seq) = if id.is_null() {
        (0u64, 0u64)
    } else {
        unsafe { (*id, *id.add(1)) }
    };
    rstring(format!("{ms}-{seq}").into_bytes()) as *mut c_void
}
pub(crate) extern "C" fn rm_create_string_from_callreply(reply: *mut c_void) -> *mut c_void {
    let Some(v) = callval(reply) else {
        return std::ptr::null_mut();
    };
    let data = match v {
        CallValue::Bulk(b) => b.clone(),
        CallValue::Status(s) | CallValue::Error(s) | CallValue::BigNumber(s) => {
            s.as_bytes().to_vec()
        }
        CallValue::Int(i) => i.to_string().into_bytes(),
        CallValue::Double(d) => d.to_string().into_bytes(),
        CallValue::Bool(b) => {
            if *b {
                b"1".to_vec()
            } else {
                b"0".to_vec()
            }
        }
        CallValue::Verbatim(_, d) => d.clone(),
        _ => return std::ptr::null_mut(),
    };
    rstring(data) as *mut c_void
}
pub(crate) extern "C" fn rm_free_string(_ctx: *mut CtxRepr, s: *mut c_void) {
    if !s.is_null() {
        unsafe {
            drop(Box::from_raw(s as *mut RString));
        }
    }
}
pub(crate) extern "C" fn rm_retain_string(_ctx: *mut CtxRepr, _s: *mut c_void) {}
pub(crate) extern "C" fn rm_hold_string(_ctx: *mut CtxRepr, s: *mut c_void) -> *mut c_void {
    s
}
pub(crate) extern "C" fn rm_string_ptr_len(s: *const c_void, len: *mut usize) -> *const c_char {
    let Some(s) = with_string(s) else {
        return std::ptr::null();
    };
    if !len.is_null() {
        unsafe { *len = s.data.len() };
    }
    s.data.as_ptr() as *const c_char
}
pub(crate) extern "C" fn rm_string_to_longlong(s: *const c_void, out: *mut c_longlong) -> c_int {
    let Some(s) = with_string(s) else {
        return 1;
    };
    let Ok(txt) = std::str::from_utf8(&s.data) else {
        return 1;
    };
    match txt.parse::<i64>() {
        Ok(v) if v.to_string().as_bytes() == s.data.as_slice() => {
            if !out.is_null() {
                unsafe { *out = v as c_longlong };
            }
            0
        }
        _ => 1,
    }
}
pub(crate) extern "C" fn rm_string_to_ulonglong(s: *const c_void, out: *mut c_ulonglong) -> c_int {
    let Some(s) = with_string(s) else {
        return 1;
    };
    let Ok(txt) = std::str::from_utf8(&s.data) else {
        return 1;
    };
    match txt.parse::<u64>() {
        Ok(v) if v.to_string().as_bytes() == s.data.as_slice() => {
            if !out.is_null() {
                unsafe { *out = v as c_ulonglong };
            }
            0
        }
        _ => 1,
    }
}
pub(crate) extern "C" fn rm_string_to_double(s: *const c_void, out: *mut c_double) -> c_int {
    let Some(s) = with_string(s) else {
        return 1;
    };
    let Ok(txt) = std::str::from_utf8(&s.data) else {
        return 1;
    };
    match txt.trim().parse::<f64>() {
        Ok(v) => {
            if !out.is_null() {
                unsafe { *out = v };
            }
            0
        }
        Err(_) => 1,
    }
}
pub(crate) extern "C" fn rm_string_to_longdouble(s: *const c_void, out: *mut c_double) -> c_int {
    rm_string_to_double(s, out)
}
pub(crate) extern "C" fn rm_string_to_streamid(s: *const c_void, out: *mut c_ulonglong) -> c_int {
    let Some(s) = with_string(s) else {
        return 1;
    };
    let Ok(txt) = std::str::from_utf8(&s.data) else {
        return 1;
    };
    let Some((a, b)) = txt.split_once('-') else {
        return 1;
    };
    let (Ok(ms), Ok(seq)) = (a.parse::<u64>(), b.parse::<u64>()) else {
        return 1;
    };
    if !out.is_null() {
        unsafe {
            *out = ms;
            *out.add(1) = seq;
        }
    }
    0
}
pub(crate) extern "C" fn rm_string_append_buffer(
    _ctx: *mut CtxRepr,
    s: *mut c_void,
    buf: *const c_char,
    len: usize,
) -> c_int {
    let Some(s) = with_string_mut(s) else {
        return 1;
    };
    if !buf.is_null() && len > 0 {
        s.data
            .extend_from_slice(unsafe { std::slice::from_raw_parts(buf as *const u8, len) });
    }
    0
}
