//! Sentinel reply shaping and master configuration commands.
use super::*;

impl Sentinel {
    pub(super) fn master_reply(&self, _st: &SentinelState, m: &Master) -> Reply {
        let mut flags = vec![];
        if m.sdown {
            flags.push("s_down");
        }
        if m.odown {
            flags.push("o_down");
        }
        if m.failover.is_some() {
            flags.push("failover_in_progress");
        }
        if m.link_up {
            flags.push("master");
        } else {
            flags.push("disconnected");
        }
        Reply::Map(vec![
            Reply::bulk("name"),
            Reply::bulk(m.name.as_str()),
            Reply::bulk("ip"),
            Reply::bulk(m.ip.as_str()),
            Reply::bulk("port"),
            Reply::Bulk(m.port.to_string().into_bytes()),
            Reply::bulk("runid"),
            Reply::bulk(m.runid.as_str()),
            Reply::bulk("flags"),
            Reply::bulk(flags.join(",")),
            Reply::bulk("link-pending-commands"),
            Reply::Int(0),
            Reply::bulk("link-refcount"),
            Reply::Int(1),
            Reply::bulk("last-ping-sent"),
            Reply::Int(m.last_ping_sent as i64),
            Reply::bulk("last-ok-ping-reply"),
            Reply::Int(m.last_ok as i64),
            Reply::bulk("last-ping-reply"),
            Reply::Int(m.last_ping_reply as i64),
            Reply::bulk("down-after-milliseconds"),
            Reply::Int(m.down_after_ms as i64),
            Reply::bulk("info-refresh"),
            Reply::Int(m.info_refresh as i64),
            Reply::bulk("role-reported"),
            Reply::bulk(m.role_reported.as_str()),
            Reply::bulk("role-reported-time"),
            Reply::Int(m.info_refresh as i64),
            Reply::bulk("config-epoch"),
            Reply::Int(m.config_epoch as i64),
            Reply::bulk("num-slaves"),
            Reply::Int(m.replicas.len() as i64),
            Reply::bulk("num-other-sentinels"),
            Reply::Int(m.sentinels.len() as i64),
            Reply::bulk("quorum"),
            Reply::Int(m.quorum as i64),
            Reply::bulk("failover-timeout"),
            Reply::Int(m.failover_timeout as i64),
            Reply::bulk("parallel-syncs"),
            Reply::Int(m.parallel_syncs as i64),
        ])
    }

    pub(super) fn replica_reply(&self, _st: &SentinelState, _m: &Master, r: &Replica) -> Reply {
        let mut flags = vec![];
        if r.sdown {
            flags.push("s_down");
        }
        if r.master_link_status != "up" {
            flags.push("disconnected");
        }
        if r.role_reported == "master" {
            flags.push("master");
        } else {
            flags.push("slave");
        }
        Reply::Map(vec![
            Reply::bulk("name"),
            Reply::Bulk(format!("{}:{}", r.ip, r.port).into_bytes()),
            Reply::bulk("ip"),
            Reply::bulk(r.ip.as_str()),
            Reply::bulk("port"),
            Reply::Bulk(r.port.to_string().into_bytes()),
            Reply::bulk("runid"),
            Reply::bulk(r.runid.as_str()),
            Reply::bulk("flags"),
            Reply::bulk(flags.join(",")),
            Reply::bulk("link-pending-commands"),
            Reply::Int(0),
            Reply::bulk("link-refcount"),
            Reply::Int(1),
            Reply::bulk("last-ping-sent"),
            Reply::Int(r.last_ping_sent as i64),
            Reply::bulk("last-ok-ping-reply"),
            Reply::Int(r.last_ok as i64),
            Reply::bulk("last-ping-reply"),
            Reply::Int(r.last_ping_reply as i64),
            Reply::bulk("down-after-milliseconds"),
            Reply::Int(_m.down_after_ms as i64),
            Reply::bulk("info-refresh"),
            Reply::Int(r.info_refresh as i64),
            Reply::bulk("role-reported"),
            Reply::bulk(r.role_reported.as_str()),
            Reply::bulk("role-reported-time"),
            Reply::Int(r.info_refresh as i64),
            Reply::bulk("master-link-down-time"),
            Reply::Int(r.master_link_down_since as i64),
            Reply::bulk("master-link-status"),
            Reply::bulk(r.master_link_status.as_str()),
            Reply::bulk("master-host"),
            Reply::bulk(r.master_host.as_str()),
            Reply::bulk("master-port"),
            Reply::Bulk(r.master_port.to_string().into_bytes()),
            Reply::bulk("slave-priority"),
            Reply::Int(r.priority),
            Reply::bulk("slave-repl-offset"),
            Reply::Int(r.repl_offset),
            Reply::bulk("replica-announced"),
            Reply::Int(if r.announced { 1 } else { 0 }),
        ])
    }

    pub(super) fn peer_reply(&self, _st: &SentinelState, m: &Master, p: &Peer) -> Reply {
        let mut flags = vec!["sentinel"];
        if p.down {
            flags.push("s_down");
        }
        if p.master_down {
            flags.push("master_down");
        }
        Reply::Map(vec![
            Reply::bulk("name"),
            Reply::Bulk(format!("{}:{}", p.ip, p.port).into_bytes()),
            Reply::bulk("ip"),
            Reply::bulk(p.ip.as_str()),
            Reply::bulk("port"),
            Reply::Bulk(p.port.to_string().into_bytes()),
            Reply::bulk("runid"),
            Reply::bulk(p.id.as_str()),
            Reply::bulk("flags"),
            Reply::bulk(flags.join(",")),
            Reply::bulk("link-pending-commands"),
            Reply::Int(0),
            Reply::bulk("link-refcount"),
            Reply::Int(1),
            Reply::bulk("last-ping-sent"),
            Reply::Int(p.last_ping_sent as i64),
            Reply::bulk("last-ok-ping-reply"),
            Reply::Int(p.last_ok as i64),
            Reply::bulk("last-ping-reply"),
            Reply::Int(p.last_ping_reply as i64),
            Reply::bulk("down-after-milliseconds"),
            Reply::Int(m.down_after_ms as i64),
            Reply::bulk("info-refresh"),
            Reply::Int(0),
            Reply::bulk("role-reported"),
            Reply::bulk("sentinel"),
            Reply::bulk("role-reported-time"),
            Reply::Int(0),
            Reply::bulk("master-link-down-time"),
            Reply::Int(0),
            Reply::bulk("master-link-status"),
            Reply::bulk("ok"),
            Reply::bulk("master-host"),
            Reply::bulk(m.ip.as_str()),
            Reply::bulk("master-port"),
            Reply::Bulk(m.port.to_string().into_bytes()),
            Reply::bulk("slave-priority"),
            Reply::Int(0),
            Reply::bulk("slave-repl-offset"),
            Reply::Int(0),
            Reply::bulk("replica-announced"),
            Reply::Int(0),
            Reply::bulk("last-hello-message"),
            Reply::Int(p.last_hello as i64),
            Reply::bulk("voted-leader"),
            Reply::Bulk(p.leader.clone().unwrap_or_else(|| "*".into()).into_bytes()),
            Reply::bulk("voted-leader-epoch"),
            Reply::Int(p.leader_epoch as i64),
        ])
    }

    pub(super) fn set_master(&self, name: &str, args: &[Vec<u8>]) -> Reply {
        let mut st = self.state.lock().unwrap();
        let Some(m) = st.masters.get_mut(name) else {
            return Reply::err("ERR No such master with that name");
        };
        let mut i = 0;
        while i + 1 < args.len() {
            let opt = String::from_utf8_lossy(&args[i]).to_ascii_lowercase();
            let val = String::from_utf8_lossy(&args[i + 1]).to_string();
            match opt.as_str() {
                "down-after-milliseconds" => match val.parse::<u64>() {
                    Ok(v) if v > 0 => m.down_after_ms = v,
                    _ => return Reply::err("ERR Invalid down-after-milliseconds"),
                },
                "failover-timeout" => match val.parse::<u64>() {
                    Ok(v) if v > 0 => m.failover_timeout = v,
                    _ => return Reply::err("ERR Invalid failover-timeout"),
                },
                "parallel-syncs" => match val.parse::<usize>() {
                    Ok(v) if v > 0 => m.parallel_syncs = v,
                    _ => return Reply::err("ERR Invalid parallel-syncs"),
                },
                "quorum" => match val.parse::<usize>() {
                    Ok(v) if v > 0 => m.quorum = v,
                    _ => return Reply::err("ERR Invalid quorum"),
                },
                "auth-pass" => m.auth_pass = Some(val),
                "auth-user" => m.auth_user = Some(val),
                "notification-script" => {
                    m.notification_script = if val.is_empty() { None } else { Some(val) }
                }
                "client-reconfig-script" => {
                    m.client_reconfig_script = if val.is_empty() { None } else { Some(val) }
                }
                _ => return Reply::err("ERR Invalid argument"),
            }
            i += 2;
        }
        drop(st);
        let _ = self.rewrite_config();
        Reply::Status("OK")
    }

    pub(super) fn config_command(&self, args: &[Vec<u8>]) -> Reply {
        let sub = args
            .first()
            .map(|x| x.to_ascii_uppercase())
            .unwrap_or_default();
        match sub.as_slice() {
            b"GET" if args.len() == 2 => {
                let pattern = String::from_utf8_lossy(&args[1]).to_lowercase();
                let st = self.state.lock().unwrap();
                let mut pairs = vec![];
                let mut vals: BTreeMap<String, String> = st.config.clone();
                vals.insert(
                    "announce-ip".into(),
                    st.announce_ip.clone().unwrap_or_default(),
                );
                vals.insert(
                    "announce-port".into(),
                    st.announce_port.map(|p| p.to_string()).unwrap_or_default(),
                );
                vals.insert(
                    "resolve-hostnames".into(),
                    if st.resolve_hostnames { "yes" } else { "no" }.into(),
                );
                vals.insert(
                    "announce-hostnames".into(),
                    if st.announce_hostnames { "yes" } else { "no" }.into(),
                );
                vals.insert(
                    "deny-scripts-reconfig".into(),
                    if st.deny_scripts_reconfig {
                        "yes"
                    } else {
                        "no"
                    }
                    .into(),
                );
                vals.insert(
                    "sentinel-user".into(),
                    st.sentinel_user.clone().unwrap_or_default(),
                );
                vals.insert(
                    "sentinel-pass".into(),
                    st.sentinel_pass.clone().unwrap_or_default(),
                );
                vals.insert("current-epoch".into(), st.current_epoch.to_string());
                for (k, v) in vals {
                    if glob(&pattern, &k) {
                        pairs.push(Reply::bulk(k));
                        pairs.push(Reply::bulk(v));
                    }
                }
                Reply::Map(pairs)
            }
            b"SET" if args.len() == 3 => {
                let k = String::from_utf8_lossy(&args[1]).to_ascii_lowercase();
                let v = String::from_utf8_lossy(&args[2]).to_string();
                let mut st = self.state.lock().unwrap();
                match k.as_str() {
                    "announce-ip" => st.announce_ip = (!v.is_empty()).then_some(v),
                    "announce-port" => {
                        st.announce_port = if v.is_empty() {
                            None
                        } else {
                            match v.parse::<u16>() {
                                Ok(p) => Some(p),
                                Err(_) => return Reply::err("ERR Invalid argument"),
                            }
                        }
                    }
                    "resolve-hostnames" => {
                        st.resolve_hostnames = matches!(v.as_str(), "yes" | "1" | "true")
                    }
                    "announce-hostnames" => {
                        st.announce_hostnames = matches!(v.as_str(), "yes" | "1" | "true")
                    }
                    "deny-scripts-reconfig" => {
                        if st.deny_scripts_reconfig && matches!(v.as_str(), "no" | "0") {
                            return Reply::err(
                                "ERR Sentinel is configured with deny-scripts-reconfig yes",
                            );
                        }
                        st.deny_scripts_reconfig = matches!(v.as_str(), "yes" | "1" | "true")
                    }
                    "sentinel-user" => st.sentinel_user = (!v.is_empty()).then_some(v),
                    "sentinel-pass" => st.sentinel_pass = (!v.is_empty()).then_some(v),
                    _ => {
                        st.config.insert(k, v);
                    }
                }
                drop(st);
                let _ = self.rewrite_config();
                Reply::Status("OK")
            }
            _ => Reply::err("ERR wrong number of arguments for 'sentinel|config' command"),
        }
    }
}
