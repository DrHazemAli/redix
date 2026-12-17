//! Sentinel background monitoring, hello discovery, elections and failover.
use super::*;
use std::collections::BTreeMap;
mod failover;

#[derive(Clone)]
pub(super) struct MasterSnap {
    name: String,
    ip: String,
    port: u16,
    auth_user: Option<String>,
    auth_pass: Option<String>,
    down_after: u64,
    replicas: Vec<(String, String, u16)>,
    sdown: bool,
    failover: Option<Failover>,
    peers: Vec<(String, String, u16)>,
}

fn parse_info(reply: &Reply) -> Option<BTreeMap<String, String>> {
    let Reply::Bulk(data) = reply else {
        return None;
    };
    let text = String::from_utf8_lossy(data);
    let mut map = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            map.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    Some(map)
}

fn auth(conn: &mut RespConn, user: &Option<String>, pass: &Option<String>) -> bool {
    if let Some(p) = pass {
        if let Some(u) = user {
            conn.command(&[b"AUTH", u.as_bytes(), p.as_bytes()]).is_ok()
        } else {
            conn.command(&[b"AUTH", p.as_bytes()]).is_ok()
        }
    } else {
        true
    }
}

fn probe(
    ip: &str,
    port: u16,
    user: &Option<String>,
    pass: &Option<String>,
) -> Option<BTreeMap<String, String>> {
    let mut conn = RespConn::connect(ip, port, 300).ok()?;
    if !auth(&mut conn, user, pass) {
        return None;
    }
    let reply = conn.command(&[b"INFO"]).ok()?;
    parse_info(&reply)
}

fn parse_slave_line(v: &str) -> Option<(String, u16, String, i64)> {
    let mut ip = None;
    let mut port = None;
    let mut state = String::new();
    let mut offset = 0i64;
    for part in v.split(',') {
        if let Some((k, val)) = part.split_once('=') {
            match k {
                "ip" => ip = Some(val.to_string()),
                "port" => port = val.parse::<u16>().ok(),
                "state" => state = val.to_string(),
                "offset" => offset = val.parse().unwrap_or(0),
                _ => {}
            }
        }
    }
    Some((ip?, port?, state, offset))
}

impl Sentinel {
    pub(super) fn master_snapshot(&self) -> Vec<MasterSnap> {
        let st = self.state.lock().unwrap();
        st.masters
            .values()
            .map(|m| MasterSnap {
                name: m.name.clone(),
                ip: m.ip.clone(),
                port: m.port,
                auth_user: m.auth_user.clone(),
                auth_pass: m.auth_pass.clone(),
                down_after: m.down_after_ms,
                replicas: m
                    .replicas
                    .values()
                    .map(|r| (Master::addr_key(&r.ip, r.port), r.ip.clone(), r.port))
                    .collect(),
                sdown: m.sdown,
                failover: m.failover.clone(),
                peers: m
                    .sentinels
                    .values()
                    .filter(|p| !p.down && !p.ip.is_empty() && p.port != 0)
                    .map(|p| (p.id.clone(), p.ip.clone(), p.port))
                    .collect(),
            })
            .collect()
    }

    pub(super) fn monitor_loop(self: Arc<Self>) {
        let mut last_hello = 0u64;
        while !self.stop.load(Ordering::Acquire) {
            let snaps = self.master_snapshot();
            let now = now_ms();
            for snap in &snaps {
                self.ensure_hello_listener(&snap.ip, snap.port, &snap.auth_user, &snap.auth_pass);
                for (_, rip, rport) in &snap.replicas {
                    self.ensure_hello_listener(rip, *rport, &snap.auth_user, &snap.auth_pass);
                }
                let info = probe(&snap.ip, snap.port, &snap.auth_user, &snap.auth_pass);
                if let Some(info) = info {
                    self.apply_master_info(snap, &info, now);
                } else {
                    self.mark_master_unreachable(snap, now);
                }
                // Probe replicas.
                let replicas: Vec<(String, String, u16)> = {
                    let st = self.state.lock().unwrap();
                    st.masters
                        .get(&snap.name)
                        .map(|m| {
                            m.replicas
                                .values()
                                .map(|r| (Master::addr_key(&r.ip, r.port), r.ip.clone(), r.port))
                                .collect()
                        })
                        .unwrap_or_default()
                };
                for (key, rip, rport) in replicas {
                    if let Some(info) = probe(&rip, rport, &snap.auth_user, &snap.auth_pass) {
                        self.apply_replica_info(&snap.name, &key, &info, now, snap.down_after);
                    } else {
                        self.mark_replica_unreachable(&snap.name, &key, now, snap.down_after);
                    }
                }
                self.query_peers(snap, now);
                self.advance_failover(&snap.name, now);
                self.check_odown(&snap.name, now);
            }
            if now.saturating_sub(last_hello) >= 500 {
                last_hello = now;
                for snap in &snaps {
                    self.publish_hello(&snap.name, &snap.ip, snap.port);
                    for (_, rip, rport) in &snap.replicas {
                        self.publish_hello(&snap.name, rip, *rport);
                    }
                }
            }
            thread::sleep(Duration::from_millis(150));
        }
    }

    fn apply_master_info(&self, snap: &MasterSnap, info: &BTreeMap<String, String>, now: u64) {
        let role = info.get("role").cloned().unwrap_or_else(|| "master".into());
        let runid = info.get("run_id").cloned().unwrap_or_default();
        let mut slave_rows = Vec::new();
        for (k, v) in info {
            if k.starts_with("slave")
                && k[5..].chars().all(|c| c.is_ascii_digit())
                && let Some(parsed) = parse_slave_line(v)
            {
                slave_rows.push(parsed);
            }
        }
        let mut revived = false;
        {
            let mut st = self.state.lock().unwrap();
            let Some(m) = st.masters.get_mut(&snap.name) else {
                return;
            };
            if !runid.is_empty() {
                m.runid = runid;
            }
            m.role_reported = role;
            m.last_ok = now;
            m.last_ping_reply = now;
            m.last_ping_sent = now;
            m.info_refresh = now;
            m.link_up = true;
            if m.sdown {
                m.sdown = false;
                m.sdown_since = None;
                revived = true;
                if m.odown {
                    m.odown = false;
                    m.odown_since = None;
                }
            }
            for (ip, port, state, offset) in slave_rows {
                let key = Master::addr_key(&ip, port);
                let r = m.replicas.entry(key).or_insert_with(|| Replica {
                    ip: ip.clone(),
                    port,
                    role_reported: "slave".into(),
                    last_ok: now,
                    ..Replica::default()
                });
                r.ip = ip;
                r.port = port;
                r.role_reported = "slave".into();
                r.last_ok = now;
                r.last_ping_reply = now;
                r.info_refresh = now;
                r.repl_offset = offset;
                r.master_link_status = if state == "online" {
                    "up".into()
                } else {
                    state
                };
                r.sdown = false;
                r.sdown_since = None;
                r.master_host = snap.ip.clone();
                r.master_port = snap.port;
            }
        }
        if revived {
            self.event(
                "warning",
                "-sdown",
                Some(("master", &snap.name, snap.port)),
                &format!("master {} {} {} {}", snap.name, snap.ip, snap.port, ""),
            );
        }
    }

    fn mark_master_unreachable(&self, snap: &MasterSnap, now: u64) {
        let mut fire = false;
        {
            let mut st = self.state.lock().unwrap();
            let Some(m) = st.masters.get_mut(&snap.name) else {
                return;
            };
            if m.link_up {
                m.link_up = false;
            }
            if !m.sdown && now.saturating_sub(m.last_ok) >= snap.down_after {
                m.sdown = true;
                m.sdown_since = Some(now);
                fire = true;
            }
        }
        if fire {
            self.event(
                "warning",
                "+sdown",
                Some(("master", &snap.name, snap.port)),
                &format!("master {} {} {}", snap.name, snap.ip, snap.port),
            );
        }
    }

    fn apply_replica_info(
        &self,
        master: &str,
        key: &str,
        info: &BTreeMap<String, String>,
        now: u64,
        _down_after: u64,
    ) {
        let mut revived = false;
        {
            let mut st = self.state.lock().unwrap();
            let Some(m) = st.masters.get_mut(master) else {
                return;
            };
            let Some(r) = m.replicas.get_mut(key) else {
                return;
            };
            r.runid = info.get("run_id").cloned().unwrap_or_default();
            r.role_reported = info.get("role").cloned().unwrap_or_else(|| "slave".into());
            r.master_link_status = info
                .get("master_link_status")
                .cloned()
                .unwrap_or_else(|| "down".into());
            if let Some(p) = info.get("slave_priority").and_then(|v| v.parse().ok()) {
                r.priority = p;
            }
            if let Some(o) = info.get("slave_repl_offset").and_then(|v| v.parse().ok()) {
                r.repl_offset = o;
            }
            r.master_host = info
                .get("master_host")
                .cloned()
                .unwrap_or_else(|| m.ip.clone());
            r.master_port = info
                .get("master_port")
                .and_then(|v| v.parse().ok())
                .unwrap_or(m.port);
            r.last_ok = now;
            r.last_ping_reply = now;
            r.last_ping_sent = now;
            r.info_refresh = now;
            if r.master_link_status != "up" {
                if r.master_link_down_since == 0 {
                    r.master_link_down_since = now;
                }
            } else {
                r.master_link_down_since = 0;
            }
            if r.sdown {
                r.sdown = false;
                r.sdown_since = None;
                revived = true;
            }
        }
        let _ = revived;
    }

    fn mark_replica_unreachable(&self, master: &str, key: &str, now: u64, down_after: u64) {
        let mut fire = false;
        let mut port = 0u16;
        {
            let mut st = self.state.lock().unwrap();
            let Some(m) = st.masters.get_mut(master) else {
                return;
            };
            if let Some(r) = m.replicas.get_mut(key) {
                port = r.port;
                if !r.sdown && now.saturating_sub(r.last_ok) >= down_after {
                    r.sdown = true;
                    r.sdown_since = Some(now);
                    fire = true;
                }
            }
        }
        if fire {
            self.event(
                "warning",
                "+sdown",
                Some(("slave", key, port)),
                &format!("slave {key} 0 @ {master}"),
            );
        }
    }

    fn query_peers(&self, snap: &MasterSnap, now: u64) {
        if !snap.sdown && snap.failover.is_none() {
            return;
        }
        let (cur_epoch, runid, seeking) = {
            let st = self.state.lock().unwrap();
            (st.current_epoch, st.my_id.clone(), snap.failover.is_some())
        };
        let _ = now;
        for (id, ip, port) in &snap.peers {
            let Ok(mut conn) = RespConn::connect(ip, *port, 250) else {
                continue;
            };
            let epoch_s = cur_epoch.to_string();
            let run = if seeking { runid.as_str() } else { "*" };
            let Ok(reply) = conn.command(&[
                b"SENTINEL",
                b"IS-MASTER-DOWN-BY-ADDR",
                snap.ip.as_bytes(),
                snap.port.to_string().as_bytes(),
                epoch_s.as_bytes(),
                run.as_bytes(),
            ]) else {
                continue;
            };
            if let Reply::Array(items) = reply
                && items.len() >= 3
            {
                let down = matches!(items[0], Reply::Int(1));
                let leader = match &items[1] {
                    Reply::Bulk(b) => String::from_utf8_lossy(b).to_string(),
                    _ => "*".into(),
                };
                let lepoch = match &items[2] {
                    Reply::Int(n) => *n as u64,
                    _ => 0,
                };
                let mut st = self.state.lock().unwrap();
                if let Some(m) = st.masters.get_mut(&snap.name)
                    && let Some(p) = m.sentinels.get_mut(id)
                {
                    p.last_master_down_reply = now_ms();
                    p.last_ok = now_ms();
                    p.last_ping_reply = now_ms();
                    p.down = false;
                    p.master_down = down;
                    if leader != "*" {
                        p.leader = Some(leader);
                        p.leader_epoch = lepoch;
                    }
                }
            }
        }
    }

    pub fn ensure_hello_listener(
        self: &Arc<Self>,
        ip: &str,
        port: u16,
        user: &Option<String>,
        pass: &Option<String>,
    ) {
        if ip.is_empty() || port == 0 {
            return;
        }
        let key = format!("{ip}:{port}");
        {
            let mut ls = self.listeners.lock().unwrap();
            if !ls.insert(key.clone()) {
                return;
            }
        }
        let sentinel = self.clone();
        let ip = ip.to_string();
        let user = user.clone();
        let pass = pass.clone();
        let _ = thread::Builder::new()
            .name("sentinel-hello".into())
            .spawn(move || {
                while !sentinel.stop.load(Ordering::Acquire) {
                    let Ok(mut conn) = RespConn::connect(&ip, port, 500) else {
                        thread::sleep(Duration::from_millis(250));
                        continue;
                    };
                    if !auth(&mut conn, &user, &pass) {
                        thread::sleep(Duration::from_millis(250));
                        continue;
                    }
                    if conn.subscribe(b"__sentinel__:hello").is_err() {
                        thread::sleep(Duration::from_millis(250));
                        continue;
                    }
                    loop {
                        if sentinel.stop.load(Ordering::Acquire) {
                            return;
                        }
                        match conn.read_one() {
                            Ok(Reply::Array(items)) | Ok(Reply::Push(items))
                                if items.len() >= 3 =>
                            {
                                let msg = match &items[2] {
                                    Reply::Bulk(b) => String::from_utf8_lossy(b).to_string(),
                                    _ => continue,
                                };
                                sentinel.on_hello(&msg);
                            }
                            Ok(_) => {}
                            Err(_) => {
                                thread::sleep(Duration::from_millis(200));
                                break;
                            }
                        }
                    }
                }
            });
    }

    fn on_hello(&self, msg: &str) {
        let parts: Vec<&str> = msg.split(',').collect();
        if parts.len() < 8 {
            return;
        }
        let sip = parts[0].to_string();
        let sport: u16 = parts[1].parse().unwrap_or(0);
        let sid = parts[2].to_string();
        let sepoch: u64 = parts[3].parse().unwrap_or(0);
        let mname = parts[4].to_string();
        let mip = parts[5].to_string();
        let mport: u16 = parts[6].parse().unwrap_or(0);
        let mcfg: u64 = parts[7].parse().unwrap_or(0);
        let my_id = self.state.lock().unwrap().my_id.clone();
        if sid == my_id || sport == 0 {
            return;
        }
        let now = now_ms();
        let mut switched: Option<(String, u16, u16, u64)> = None;
        let changed = {
            let mut st = self.state.lock().unwrap();
            if sepoch > st.current_epoch {
                st.current_epoch = sepoch;
            }
            let Some(m) = st.masters.get_mut(&mname) else {
                return;
            };
            let p = m.sentinels.entry(sid.clone()).or_insert_with(|| Peer {
                id: sid.clone(),
                ip: sip.clone(),
                port: sport,
                last_hello: now,
                last_ok: now,
                last_ping_sent: 0,
                last_ping_reply: 0,
                down: false,
                master_down: false,
                leader: None,
                leader_epoch: 0,
                last_master_down_reply: 0,
            });
            p.ip = sip;
            p.port = sport;
            p.last_hello = now;
            p.last_ok = now;
            p.down = false;
            p.last_ping_reply = now;
            let mut changed = true;
            if mport != 0 && (mip != m.ip || mport != m.port) && mcfg > m.config_epoch {
                let old_ip = m.ip.clone();
                let old_port = m.port;
                m.ip = mip.clone();
                m.port = mport;
                m.config_epoch = mcfg;
                m.sdown = false;
                m.sdown_since = None;
                m.odown = false;
                m.odown_since = None;
                m.failover = None;
                switched = Some((mname.clone(), old_port, mport, old_ip.len() as u64));
                let _ = old_ip;
                changed = true;
            }
            changed
        };
        if let Some((mname, old_port, new_port, _)) = switched {
            let (old_ip, old_port_val) = {
                let st = self.state.lock().unwrap();
                let m = st.masters.get(&mname);
                (m.map(|m| m.ip.clone()).unwrap_or_default(), old_port)
            };
            let _ = (old_ip, old_port_val);
            let payload = format!("{mname} {old_port} {new_port}");
            let _ = payload;
        }
        if changed {
            let _ = self.rewrite_config();
        }
    }

    pub(super) fn manual_failover(self: &Arc<Self>, name: &str) -> Reply {
        let now = now_ms();
        let mut st = self.state.lock().unwrap();
        let Some(m) = st.masters.get_mut(name) else {
            return Reply::err("ERR No such master with that name");
        };
        if m.failover.is_some() {
            return Reply::err("INPROG Failover already in progress");
        }
        let has_good = m.replicas.values().any(|r| !r.sdown && r.priority != 0);
        if !has_good {
            return Reply::err("NOGOODSLAVE No suitable replica to promote");
        }
        let epoch = st.current_epoch + 1;
        st.current_epoch = epoch;
        let my_id = st.my_id.clone();
        let Some(m) = st.masters.get_mut(name) else {
            return Reply::err("ERR No such master with that name");
        };
        let old_ip = m.ip.clone();
        let old_port = m.port;
        m.leader_epoch = epoch;
        m.leader = Some(my_id);
        m.failover = Some(Failover {
            epoch,
            phase: FailoverPhase::WaitLeader,
            changed: now,
            promoted: None,
            old_ip: old_ip.clone(),
            old_port,
            forced: true,
            reconf_done: HashSet::new(),
        });
        drop(st);
        self.event(
            "warning",
            "+new-epoch",
            Some(("master", name, old_port)),
            &format!("{epoch}"),
        );
        self.event(
            "warning",
            "+try-failover",
            Some(("master", name, old_port)),
            &format!("master {name} {old_ip} {old_port}"),
        );
        let _ = self.rewrite_config();
        Reply::Status("OK")
    }
}
