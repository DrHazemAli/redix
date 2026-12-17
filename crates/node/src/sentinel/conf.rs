//! Sentinel configuration parsing and canonical atomic rewrite.
use super::*;
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

pub struct Parsed {
    pub my_id: Option<String>,
    pub current_epoch: u64,
    pub masters: BTreeMap<String, Master>,
    pub config: BTreeMap<String, String>,
    pub announce_ip: Option<String>,
    pub announce_port: Option<u16>,
    pub resolve_hostnames: bool,
    pub announce_hostnames: bool,
    pub sentinel_user: Option<String>,
    pub sentinel_pass: Option<String>,
    pub deny_scripts_reconfig: bool,
}

pub fn split(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut escape = false;
    let mut started = false;
    for ch in line.chars() {
        if escape {
            cur.push(ch);
            escape = false;
            started = true;
            continue;
        }
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else if ch == '\\' {
                escape = true;
            } else {
                cur.push(ch);
            }
            continue;
        }
        if ch == '#' {
            break;
        }
        if ch == '"' || ch == '\'' {
            quote = Some(ch);
            started = true;
        } else if ch.is_whitespace() {
            if started {
                out.push(std::mem::take(&mut cur));
                started = false;
            }
        } else {
            cur.push(ch);
            started = true;
        }
    }
    if started {
        out.push(cur);
    }
    out
}

pub fn parse(path: &Path) -> io::Result<Parsed> {
    let text = fs::read_to_string(path).map_err(|e| {
        io::Error::new(
            e.kind(),
            format!(
                "Can't open or read sentinel config '{}': {e}",
                path.display()
            ),
        )
    })?;
    let now = now_ms();
    let mut p = Parsed {
        my_id: None,
        current_epoch: 0,
        masters: BTreeMap::new(),
        config: BTreeMap::new(),
        announce_ip: None,
        announce_port: None,
        resolve_hostnames: false,
        announce_hostnames: false,
        sentinel_user: None,
        sentinel_pass: None,
        deny_scripts_reconfig: false,
    };
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let toks = split(line);
        if toks.is_empty() {
            continue;
        }
        if !toks[0].eq_ignore_ascii_case("sentinel") {
            let key = toks[0].to_ascii_lowercase();
            let val = toks[1..].join(" ");
            p.config.insert(key, val);
            continue;
        }
        if toks.len() < 2 {
            continue;
        }
        let sub = toks[1].to_ascii_lowercase();
        match sub.as_str() {
            "monitor" if toks.len() >= 6 => {
                let name = toks[2].clone();
                let ip = toks[3].clone();
                let port: u16 = toks[4]
                    .parse()
                    .map_err(|_| io::Error::other("invalid sentinel monitor port"))?;
                let quorum: usize = toks[5]
                    .parse()
                    .map_err(|_| io::Error::other("invalid sentinel quorum"))?;
                p.masters
                    .insert(name.clone(), Master::new(&name, &ip, port, quorum, now));
            }
            "down-after-milliseconds" if toks.len() >= 4 => {
                if let Some(m) = p.masters.get_mut(&toks[2])
                    && let Ok(v) = toks[3].parse::<u64>()
                    && v > 0
                {
                    m.down_after_ms = v;
                }
            }
            "failover-timeout" if toks.len() >= 4 => {
                if let Some(m) = p.masters.get_mut(&toks[2])
                    && let Ok(v) = toks[3].parse::<u64>()
                    && v > 0
                {
                    m.failover_timeout = v;
                }
            }
            "parallel-syncs" if toks.len() >= 4 => {
                if let Some(m) = p.masters.get_mut(&toks[2])
                    && let Ok(v) = toks[3].parse::<usize>()
                    && v > 0
                {
                    m.parallel_syncs = v;
                }
            }
            "auth-pass" if toks.len() >= 4 => {
                if let Some(m) = p.masters.get_mut(&toks[2]) {
                    m.auth_pass = Some(toks[3].clone());
                }
            }
            "auth-user" if toks.len() >= 4 => {
                if let Some(m) = p.masters.get_mut(&toks[2]) {
                    m.auth_user = Some(toks[3].clone());
                }
            }
            "notification-script" if toks.len() >= 4 => {
                if let Some(m) = p.masters.get_mut(&toks[2]) {
                    m.notification_script = Some(toks[3..].join(" "));
                }
            }
            "client-reconfig-script" if toks.len() >= 4 => {
                if let Some(m) = p.masters.get_mut(&toks[2]) {
                    m.client_reconfig_script = Some(toks[3..].join(" "));
                }
            }
            "config-epoch" if toks.len() >= 4 => {
                if let Some(m) = p.masters.get_mut(&toks[2])
                    && let Ok(v) = toks[3].parse::<u64>()
                {
                    m.config_epoch = v;
                }
            }
            "leader-epoch" if toks.len() >= 4 => {
                if let Some(m) = p.masters.get_mut(&toks[2])
                    && let Ok(v) = toks[3].parse::<u64>()
                {
                    m.leader_epoch = v;
                }
            }
            "known-replica" | "known-slave" if toks.len() >= 5 => {
                let ip = toks[3].clone();
                let port: u16 = toks[4].parse().unwrap_or(0);
                if let Some(m) = p.masters.get_mut(&toks[2])
                    && port != 0
                {
                    m.replicas.insert(
                        Master::addr_key(&ip, port),
                        Replica {
                            ip,
                            port,
                            role_reported: "slave".into(),
                            master_link_status: "down".into(),
                            last_ok: now,
                            ..Replica::default()
                        },
                    );
                }
            }
            "known-sentinel" if toks.len() >= 5 => {
                let ip = toks[3].clone();
                let port: u16 = toks[4].parse().unwrap_or(0);
                let id = toks.get(5).cloned().unwrap_or_default();
                if let Some(m) = p.masters.get_mut(&toks[2])
                    && port != 0
                    && !id.is_empty()
                {
                    m.sentinels.insert(
                        id.clone(),
                        Peer {
                            id,
                            ip,
                            port,
                            last_hello: now,
                            last_ok: now,
                            last_ping_sent: 0,
                            last_ping_reply: 0,
                            down: false,
                            master_down: false,
                            leader: None,
                            leader_epoch: 0,
                            last_master_down_reply: 0,
                        },
                    );
                }
            }
            "current-epoch" if toks.len() >= 3 => {
                p.current_epoch = toks[2].parse().unwrap_or(0);
            }
            "myid" if toks.len() >= 3 => p.my_id = Some(toks[2].clone()),
            "announce-ip" if toks.len() >= 3 => {
                p.announce_ip = Some(toks[2].clone());
            }
            "announce-port" if toks.len() >= 3 => {
                p.announce_port = toks[2].parse().ok();
            }
            "resolve-hostnames" if toks.len() >= 3 => {
                p.resolve_hostnames = matches!(toks[2].as_str(), "yes" | "1" | "true");
            }
            "announce-hostnames" if toks.len() >= 3 => {
                p.announce_hostnames = matches!(toks[2].as_str(), "yes" | "1" | "true");
            }
            "sentinel-user" if toks.len() >= 3 => p.sentinel_user = Some(toks[2].clone()),
            "sentinel-pass" if toks.len() >= 3 => p.sentinel_pass = Some(toks[2].clone()),
            "deny-scripts-reconfig" if toks.len() >= 3 => {
                p.deny_scripts_reconfig = matches!(toks[2].as_str(), "yes" | "1" | "true");
            }
            _ => {}
        }
    }
    Ok(p)
}

pub fn render(sentinel: &Sentinel, st: &SentinelState) -> String {
    let mut out = String::new();
    out.push_str("# Generated by Redix Sentinel\n");
    out.push_str(&format!("port {}\n", sentinel.port));
    if !sentinel.bind.is_empty() {
        out.push_str(&format!("bind {}\n", sentinel.bind));
    }
    out.push_str(&format!("dir {}\n", sentinel.dir.display()));
    out.push_str(&format!("sentinel myid {}\n", st.my_id));
    out.push_str(&format!("sentinel current-epoch {}\n", st.current_epoch));
    if let Some(ip) = &st.announce_ip {
        out.push_str(&format!("sentinel announce-ip {ip}\n"));
    }
    if let Some(port) = st.announce_port {
        out.push_str(&format!("sentinel announce-port {port}\n"));
    }
    if st.resolve_hostnames {
        out.push_str("sentinel resolve-hostnames yes\n");
    }
    if st.announce_hostnames {
        out.push_str("sentinel announce-hostnames yes\n");
    }
    if st.deny_scripts_reconfig {
        out.push_str("sentinel deny-scripts-reconfig yes\n");
    }
    if let Some(u) = &st.sentinel_user {
        out.push_str(&format!("sentinel sentinel-user {u}\n"));
    }
    if let Some(p) = &st.sentinel_pass {
        out.push_str(&format!("sentinel sentinel-pass {p}\n"));
    }
    for (name, m) in &st.masters {
        out.push_str(&format!(
            "sentinel monitor {name} {} {} {}\n",
            m.ip, m.port, m.quorum
        ));
        if let Some(p) = &m.auth_pass {
            out.push_str(&format!("sentinel auth-pass {name} {p}\n"));
        }
        if let Some(u) = &m.auth_user {
            out.push_str(&format!("sentinel auth-user {name} {u}\n"));
        }
        out.push_str(&format!(
            "sentinel down-after-milliseconds {name} {}\n",
            m.down_after_ms
        ));
        out.push_str(&format!(
            "sentinel failover-timeout {name} {}\n",
            m.failover_timeout
        ));
        out.push_str(&format!(
            "sentinel parallel-syncs {name} {}\n",
            m.parallel_syncs
        ));
        if let Some(s) = &m.notification_script {
            out.push_str(&format!("sentinel notification-script {name} {s}\n"));
        }
        if let Some(s) = &m.client_reconfig_script {
            out.push_str(&format!("sentinel client-reconfig-script {name} {s}\n"));
        }
        out.push_str(&format!(
            "sentinel config-epoch {name} {}\n",
            m.config_epoch
        ));
        out.push_str(&format!(
            "sentinel leader-epoch {name} {}\n",
            m.leader_epoch
        ));
        for r in m.replicas.values() {
            out.push_str(&format!(
                "sentinel known-replica {name} {} {}\n",
                r.ip, r.port
            ));
        }
        for p in m.sentinels.values() {
            out.push_str(&format!(
                "sentinel known-sentinel {name} {} {} {}\n",
                p.ip, p.port, p.id
            ));
        }
    }
    out
}

pub fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .map(|x| x.to_string_lossy().to_string())
        .unwrap_or_else(|| "sentinel.conf".into());
    let tmp = parent.join(format!(".{name}.{}.tmp", std::process::id()));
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
