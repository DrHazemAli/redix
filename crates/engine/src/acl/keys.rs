//! Key access requirements derived from command semantics.
use rr_commands::Op;

/// Key requirements with read/write attributes for ACL selectors.
pub(crate) fn key_requirements(op: &Op) -> Vec<(Vec<u8>, bool, bool)> {
    let name = op.name.as_str();
    let a = &op.args;
    let rw = |k: &[u8]| (k.to_vec(), true, true);
    let r = |k: &[u8]| (k.to_vec(), true, false);
    let w = |k: &[u8]| (k.to_vec(), false, true);
    let mut out: Vec<(Vec<u8>, bool, bool)> = vec![];
    match name {
        "WATCH" => return a.iter().map(|k| r(k)).collect(),
        "BITOP" if a.len() >= 3 => {
            out.push(w(&a[1]));
            for k in &a[2..] {
                out.push(r(k));
            }
            return out;
        }
        "COPY" | "RENAME" | "RENAMENX" if a.len() >= 2 => {
            out.push(rw(&a[0]));
            out.push(w(&a[1]));
            return out;
        }
        "SMOVE" if a.len() >= 3 => {
            out.push(rw(&a[0]));
            out.push(rw(&a[1]));
            return out;
        }
        "SORT" | "SORT_RO" if !a.is_empty() => {
            out.push(r(&a[0]));
            let mut i = 1;
            while i < a.len() {
                if a[i].eq_ignore_ascii_case(b"STORE") && i + 1 < a.len() {
                    if name == "SORT" {
                        out.push(w(&a[i + 1]));
                    }
                    i += 2;
                } else if (a[i].eq_ignore_ascii_case(b"BY") || a[i].eq_ignore_ascii_case(b"GET"))
                    && i + 1 < a.len()
                {
                    let pat = &a[i + 1];
                    if !pat.eq_ignore_ascii_case(b"nosort")
                        && let Some(star) = pat.iter().position(|c| *c == b'*')
                    {
                        let end = pat[..star].iter().rposition(|c| *c == b'>');
                        let _ = end;
                    }
                    i += 2;
                } else {
                    i += 1;
                }
            }
            return out;
        }
        "GEORADIUS"
        | "GEORADIUS_RO"
        | "GEORADIUSBYMEMBER"
        | "GEORADIUSBYMEMBER_RO"
        | "GEOSEARCH"
            if !a.is_empty() =>
        {
            out.push(r(&a[0]));
            let mut i = 1;
            while i < a.len() {
                if (a[i].eq_ignore_ascii_case(b"STORE") || a[i].eq_ignore_ascii_case(b"STOREDIST"))
                    && i + 1 < a.len()
                {
                    out.push(w(&a[i + 1]));
                    i += 2;
                } else {
                    i += 1;
                }
            }
            return out;
        }
        "MOVE" if !a.is_empty() => return vec![rw(&a[0])],
        "PFMERGE" if a.len() >= 2 => {
            out.push(rw(&a[0]));
            for k in &a[1..] {
                out.push(r(k));
            }
            return out;
        }
        "PFCOUNT" => return a.iter().map(|k| r(k)).collect(),
        "PFADD" => return a.iter().map(|k| w(k)).collect(),
        "RESTORE" if !a.is_empty() => return vec![w(&a[0])],
        "DUMP" if !a.is_empty() => return vec![r(&a[0])],
        "OBJECT" | "MEMORY" if a.len() >= 2 => {
            if name == "MEMORY" && !a[0].eq_ignore_ascii_case(b"USAGE") {
                return vec![];
            }
            if a.len() > 1 {
                return vec![r(&a[1])];
            }
            return vec![];
        }
        "XGROUP" if a.len() >= 2 => {
            if a[0].eq_ignore_ascii_case(b"HELP") {
                return vec![];
            }
            return vec![w(&a[1])];
        }
        "XINFO" if a.len() >= 2 => {
            if a[0].eq_ignore_ascii_case(b"HELP") {
                return vec![];
            }
            return vec![r(&a[1])];
        }
        "XREAD" | "XREADGROUP" => {
            if let Some(pos) = a.iter().position(|x| x.eq_ignore_ascii_case(b"STREAMS")) {
                let rest = &a[pos + 1..];
                let half = rest.len() / 2;
                let rwmode = name == "XREADGROUP";
                for k in rest.iter().take(half) {
                    out.push(if rwmode { rw(k) } else { r(k) });
                }
            }
            return out;
        }
        "EVAL" | "EVALSHA" => {
            if let Some(n) = a.get(1).and_then(|x| rr_kernel::integer(x))
                && n > 0
            {
                for k in a.iter().skip(2).take(n as usize) {
                    out.push(rw(k));
                }
            }
            return out;
        }
        "FCALL" | "FCALL_RO" => {
            if let Some(n) = a.get(1).and_then(|x| rr_kernel::integer(x))
                && n > 0
            {
                for k in a.iter().skip(2).take(n as usize) {
                    out.push(if name == "FCALL_RO" { r(k) } else { rw(k) });
                }
            }
            return out;
        }
        "ZUNIONSTORE" | "ZINTERSTORE" | "ZDIFFSTORE" if a.len() >= 2 => {
            out.push(w(&a[0]));
            if let Some(n) = rr_kernel::integer(&a[1])
                && n > 0
            {
                for k in a.iter().skip(2).take(n as usize) {
                    out.push(r(k));
                }
            }
            return out;
        }
        _ => {}
    }
    let Some(keys) = op.keys() else {
        return out;
    };
    if keys.is_empty() {
        return out;
    }
    if matches!(
        name,
        "SDIFFSTORE" | "SINTERSTORE" | "SUNIONSTORE" | "ZRANGESTORE"
    ) && !keys.is_empty()
    {
        if name == "ZRANGESTORE" {
            if !keys.is_empty() {
                out.push(w(keys[0]));
            }
            if keys.len() >= 2 {
                out.push(r(keys[1]));
            }
        } else {
            out.push(w(keys[0]));
            for k in &keys[1..] {
                out.push(r(k));
            }
        }
        return out;
    }
    if op.read_only() {
        return keys.into_iter().map(r).collect();
    }
    if name == "SET" && a.iter().skip(1).any(|x| x.eq_ignore_ascii_case(b"GET")) {
        return keys.into_iter().map(rw).collect();
    }
    let both = matches!(
        name,
        "INCR"
            | "DECR"
            | "INCRBY"
            | "DECRBY"
            | "INCRBYFLOAT"
            | "APPEND"
            | "SETRANGE"
            | "SETBIT"
            | "BITFIELD"
            | "GETSET"
            | "GETDEL"
            | "GETEX"
            | "LPOP"
            | "RPOP"
            | "LSET"
            | "LTRIM"
            | "LREM"
            | "LINSERT"
            | "LMOVE"
            | "RPOPLPUSH"
            | "LMPOP"
            | "BLPOP"
            | "BRPOP"
            | "BLMOVE"
            | "BRPOPLPUSH"
            | "BLMPOP"
            | "SPOP"
            | "SMOVE"
            | "ZPOPMIN"
            | "ZPOPMAX"
            | "ZMPOP"
            | "BZPOPMIN"
            | "BZPOPMAX"
            | "BZMPOP"
            | "ZINCRBY"
            | "HINCRBY"
            | "HINCRBYFLOAT"
            | "XCLAIM"
            | "XAUTOCLAIM"
            | "XREADGROUP"
    );
    if both {
        return keys.into_iter().map(rw).collect();
    }
    keys.into_iter().map(w).collect()
}
