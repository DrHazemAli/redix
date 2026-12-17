//! nodes.conf parsing and atomic persistence compatible with Redis format.
use super::*;
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

fn parse_flags(token: &str) -> u16 {
    let mut f = 0u16;
    for part in token.split(',') {
        match part.to_ascii_lowercase().as_str() {
            "myself" => f |= NODE_MYSELF,
            "master" => f |= NODE_MASTER,
            "slave" => f |= NODE_SLAVE,
            "fail" => f |= NODE_FAIL,
            "pfail" | "fail?" => f |= NODE_PFAIL,
            "handshake" => f |= NODE_HANDSHAKE,
            "noaddr" => f |= NODE_NOADDR,
            "nofailover" => f |= NODE_NOFAILOVER,
            "migrate_to" => {}
            _ => {}
        }
    }
    f
}

fn flags_string(n: &Node) -> String {
    let mut parts = vec![];
    if n.flags & NODE_MYSELF != 0 {
        parts.push("myself");
    }
    if n.is_master() {
        parts.push("master");
    } else {
        parts.push("slave");
    }
    if n.flags & NODE_FAIL != 0 {
        parts.push("fail");
    }
    if n.flags & NODE_PFAIL != 0 {
        parts.push("fail?");
    }
    if n.flags & NODE_HANDSHAKE != 0 {
        parts.push("handshake");
    }
    if n.flags & NODE_NOADDR != 0 {
        parts.push("noaddr");
    }
    if n.flags & NODE_NOFAILOVER != 0 {
        parts.push("nofailover");
    }
    parts.join(",")
}

pub(crate) fn load_or_init(path: &Path) -> io::Result<State> {
    let mut state = State {
        nodes: HashMap::new(),
        slots: vec![None; SLOTS],
        migrating: HashMap::new(),
        importing: HashMap::new(),
        current_epoch: 0,
        last_vote_epoch: 0,
        failover: None,
    };
    if !path.exists() {
        return Ok(state);
    }
    let text = fs::read_to_string(path)?;
    let bad = || io::Error::new(io::ErrorKind::InvalidData, "invalid cluster config file");
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with("vars ") {
            let toks: Vec<&str> = line.split_whitespace().collect();
            let mut i = 1;
            while i + 1 < toks.len() {
                match toks[i] {
                    "currentEpoch" => {
                        state.current_epoch = toks[i + 1].parse().map_err(|_| bad())?
                    }
                    "lastVoteEpoch" => {
                        state.last_vote_epoch = toks[i + 1].parse().map_err(|_| bad())?
                    }
                    _ => {}
                }
                i += 2;
            }
            continue;
        }
        let toks: Vec<&str> = line.split_whitespace().collect();
        if toks.len() < 8 {
            return Err(bad());
        }
        let id = toks[0].to_string();
        if !valid_node_id(&id) {
            return Err(bad());
        }
        let addr_part = toks[1];
        let (addr, hostname) = match addr_part.split_once(',') {
            Some((a, rest)) => {
                let h = rest.strip_prefix("hostname=").unwrap_or(rest);
                (a, (!h.is_empty()).then(|| h.to_string()))
            }
            None => (addr_part, None),
        };
        let (hostport, cport_s) = addr.split_once('@').unwrap_or((addr, "0"));
        let (ip, port_s) = hostport.rsplit_once(':').ok_or_else(bad)?;
        let port: u16 = port_s.parse().map_err(|_| bad())?;
        let cport: u16 = cport_s
            .split(',')
            .next()
            .unwrap_or("0")
            .parse()
            .map_err(|_| bad())?;
        let flags = parse_flags(toks[2]);
        let master_id = if toks[3] == "-" {
            None
        } else {
            Some(toks[3].to_string())
        };
        let ping_sent: u64 = toks[4].parse().unwrap_or(0);
        let pong_received: u64 = toks[5].parse().unwrap_or(0);
        let config_epoch: u64 = toks[6].parse().map_err(|_| bad())?;
        let link_state = toks[7].to_string();
        let mut node = Node {
            id: id.clone(),
            ip: ip.to_string(),
            port,
            cport,
            flags,
            master_id,
            ping_sent,
            pong_received,
            last_ping_sent: 0,
            config_epoch,
            link_state,
            last_seen: now_ms(),
            fail_time: 0,
            hostname,
        };
        if node.flags & NODE_MASTER == 0 && node.flags & NODE_SLAVE == 0 {
            if node.master_id.is_some() {
                node.flags |= NODE_SLAVE;
            } else {
                node.flags |= NODE_MASTER;
            }
        }
        if node.master_id.is_some() {
            node.flags &= !NODE_MASTER;
            node.flags |= NODE_SLAVE;
        } else {
            node.flags &= !NODE_SLAVE;
            node.flags |= NODE_MASTER;
        }
        for tok in &toks[8..] {
            if let Some(inner) = tok.strip_prefix('[').and_then(|x| x.strip_suffix(']')) {
                if let Some((slot_s, target)) = inner.split_once("->-") {
                    let slot: u16 = slot_s.parse().map_err(|_| bad())?;
                    if slot as usize >= SLOTS {
                        return Err(bad());
                    }
                    state.migrating.insert(slot, target.to_string());
                } else if let Some((slot_s, source)) = inner.split_once("-<-") {
                    let slot: u16 = slot_s.parse().map_err(|_| bad())?;
                    if slot as usize >= SLOTS {
                        return Err(bad());
                    }
                    state.importing.insert(slot, source.to_string());
                }
                continue;
            }
            if let Some((a, b)) = tok.split_once('-') {
                let start: u16 = a.parse().map_err(|_| bad())?;
                let end: u16 = b.parse().map_err(|_| bad())?;
                if start > end || end as usize >= SLOTS {
                    return Err(bad());
                }
                for slot in start..=end {
                    state.slots[slot as usize] = Some(id.clone());
                }
            } else {
                let slot: u16 = tok.parse().map_err(|_| bad())?;
                if slot as usize >= SLOTS {
                    return Err(bad());
                }
                state.slots[slot as usize] = Some(id.clone());
            }
        }
        state.nodes.insert(id, node);
    }
    Ok(state)
}

pub(crate) fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .map(|x| x.to_string_lossy().to_string())
        .unwrap_or_else(|| "nodes.conf".into());
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = parent.join(format!(".{name}.{}.{}.tmp", std::process::id(), seq));
    let result = (|| -> io::Result<()> {
        let mut f = fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)?;
        fs::File::open(parent)?.sync_all()
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

impl Cluster {
    pub(crate) fn render_nodes_file(&self, st: &State) -> String {
        let mut ids: Vec<&String> = st.nodes.keys().collect();
        ids.sort();
        let mut out = String::new();
        for id in ids {
            let n = &st.nodes[id];
            let mut parts = vec![
                id.clone(),
                format!("{}:{}@{}", n.ip, n.port, n.cport),
                flags_string(n),
                n.master_id.clone().unwrap_or_else(|| "-".into()),
                n.ping_sent.to_string(),
                n.pong_received.to_string(),
                n.config_epoch.to_string(),
                if n.link_state.is_empty() {
                    "connected".into()
                } else {
                    n.link_state.clone()
                },
            ];
            let slots = st.slots_for(id);
            let mut i = 0;
            while i < slots.len() {
                let start = slots[i];
                let mut end = start;
                while i + 1 < slots.len() && slots[i + 1] == end + 1 {
                    i += 1;
                    end = slots[i];
                }
                if start == end {
                    parts.push(format!("{start}"));
                } else {
                    parts.push(format!("{start}-{end}"));
                }
                i += 1;
            }
            for (slot, target) in &st.migrating {
                if st.slots.get(*slot as usize).and_then(|x| x.as_ref()) == Some(id) {
                    parts.push(format!("[{slot}->-{target}]"));
                }
            }
            for (slot, source) in &st.importing {
                if st.slots.get(*slot as usize).and_then(|x| x.as_ref()) == Some(id) {
                    parts.push(format!("[{slot}-<-{source}]"));
                }
            }
            out.push_str(&parts.join(" "));
            out.push('\n');
        }
        out.push_str(&format!(
            "vars currentEpoch {} lastVoteEpoch {}\n",
            st.current_epoch, st.last_vote_epoch
        ));
        out
    }
}
