//! Sentinel ODOWN transitions and failover state machine.
use super::*;

impl Sentinel {
    pub(super) fn check_odown(&self, name: &str, now: u64) {
        type Od = (String, u16);
        #[allow(clippy::type_complexity)]
        let outcome: Option<(Option<Od>, Option<(u64, String, u16)>)> = {
            let mut st = self.state.lock().unwrap();
            let current_epoch = st.current_epoch;
            let my_id = st.my_id.clone();
            let Some(m) = st.masters.get_mut(name) else {
                return;
            };
            if !m.sdown {
                return;
            }
            let votes = 1 + m
                .sentinels
                .values()
                .filter(|p| !p.down && p.master_down)
                .count();
            if votes < m.quorum {
                return;
            }
            let became = if !m.odown {
                m.odown = true;
                m.odown_since = Some(now);
                Some((m.ip.clone(), m.port))
            } else {
                None
            };
            let started = if m.failover.is_some() {
                None
            } else {
                let odown_since = m.odown_since.unwrap_or(now);
                let lower_alive = m.sentinels.values().any(|p| {
                    !p.down
                        && p.id.as_str() < my_id.as_str()
                        && now.saturating_sub(p.last_hello) < m.down_after_ms.max(2000)
                });
                if lower_alive && now.saturating_sub(odown_since) < 2500 {
                    None
                } else {
                    let epoch = current_epoch + 1;
                    let (ip, port) = {
                        let m = st.masters.get_mut(name).unwrap();
                        m.leader_epoch = epoch;
                        m.leader = Some(my_id);
                        let old = (m.ip.clone(), m.port);
                        m.failover = Some(Failover {
                            epoch,
                            phase: FailoverPhase::WaitLeader,
                            changed: now,
                            promoted: None,
                            old_ip: old.0.clone(),
                            old_port: old.1,
                            forced: false,
                            reconf_done: HashSet::new(),
                        });
                        old
                    };
                    st.current_epoch = epoch;
                    Some((epoch, ip, port))
                }
            };
            if became.is_some() || started.is_some() {
                Some((became, started))
            } else {
                None
            }
        };
        let Some((became, started)) = outcome else {
            return;
        };
        if let Some((ip, port)) = became {
            self.event(
                "warning",
                "+odown",
                Some(("master", name, port)),
                &format!("master {name} {ip} {port} #quorum"),
            );
        }
        if let Some((epoch, ip, port)) = started {
            self.event(
                "warning",
                "+new-epoch",
                Some(("master", name, port)),
                &format!("{epoch}"),
            );
            self.event(
                "warning",
                "+try-failover",
                Some(("master", name, port)),
                &format!("master {name} {ip} {port}"),
            );
            let _ = self.rewrite_config();
        }
    }

    pub(super) fn advance_failover(&self, name: &str, now: u64) {
        enum Action {
            None,
            SelectSlave,
            SendPromote(String, String, u16, u64),
            Reconf {
                new_ip: String,
                new_port: u16,
                old_ip: String,
                old_port: u16,
                promoted: String,
            },
            Abort(&'static str),
        }
        let action = {
            let mut st = self.state.lock().unwrap();
            let Some(m) = st.masters.get(name).cloned() else {
                return;
            };
            let Some(f) = m.failover.clone() else {
                return;
            };
            if now.saturating_sub(f.changed) > m.failover_timeout.max(5000) {
                Action::Abort("-failover-abort-timeout")
            } else {
                match f.phase {
                    FailoverPhase::WaitLeader => {
                        let voters = m.sentinels.len() + 1;
                        let my_id = st.my_id.clone();
                        let mut votes = 1usize; // our own vote
                        for p in m.sentinels.values() {
                            if p.leader.as_deref() == Some(my_id.as_str())
                                && p.leader_epoch == st.current_epoch
                            {
                                votes += 1;
                            }
                        }
                        let winner = votes > voters / 2 && votes >= m.quorum;
                        if winner || f.forced {
                            Action::SelectSlave
                        } else {
                            Action::None
                        }
                    }
                    FailoverPhase::SelectSlave => {
                        let mut best: Option<(i64, i64, String)> = None;
                        for (key, r) in &m.replicas {
                            if r.sdown || r.priority == 0 {
                                continue;
                            }
                            if r.role_reported == "master" {
                                continue;
                            }
                            let cand = (-r.priority, -r.repl_offset, r.runid.clone());
                            if best.as_ref().is_none_or(|b| cand < *b) {
                                best = Some(cand);
                                let _ = key;
                            }
                        }
                        if best.is_none() {
                            Action::Abort("-failover-abort-no-good-slave")
                        } else {
                            let chosen = m
                                .replicas
                                .iter()
                                .min_by(|(_, a), (_, b)| {
                                    (-a.priority, -a.repl_offset, a.runid.clone()).cmp(&(
                                        -b.priority,
                                        -b.repl_offset,
                                        b.runid.clone(),
                                    ))
                                })
                                .map(|(k, r)| (k.clone(), r.ip.clone(), r.port, r.runid.clone()));
                            if let Some((key, ip, port, _)) = chosen {
                                let m = st.masters.get_mut(name).unwrap();
                                let f = m.failover.as_mut().unwrap();
                                f.phase = FailoverPhase::SendSlaveOf;
                                f.changed = now;
                                f.promoted = Some(key);
                                let _ = f;
                                Action::SendPromote(name.to_string(), ip, port, f.epoch)
                            } else {
                                Action::Abort("-failover-abort-no-good-slave")
                            }
                        }
                    }
                    FailoverPhase::SendSlaveOf => {
                        let Some(pkey) = &f.promoted else {
                            return;
                        };
                        let Some(r) = m.replicas.get(pkey) else {
                            return;
                        };
                        Action::SendPromote(name.to_string(), r.ip.clone(), r.port, f.epoch)
                    }
                    FailoverPhase::WaitPromotion => {
                        let promoted_ready = f
                            .promoted
                            .as_ref()
                            .and_then(|k| m.replicas.get(k))
                            .is_some_and(|r| r.role_reported == "master");
                        if promoted_ready {
                            let Some(pkey) = f.promoted.clone() else {
                                return;
                            };
                            let Some(r) = m.replicas.get(&pkey) else {
                                return;
                            };
                            let m = st.masters.get_mut(name).unwrap();
                            let f = m.failover.as_mut().unwrap();
                            f.phase = FailoverPhase::ReconfSlaves;
                            f.changed = now;
                            Action::Reconf {
                                new_ip: r.ip.clone(),
                                new_port: r.port,
                                old_ip: f.old_ip.clone(),
                                old_port: f.old_port,
                                promoted: pkey,
                            }
                        } else {
                            Action::None
                        }
                    }
                    FailoverPhase::ReconfSlaves => {
                        if now.saturating_sub(f.changed) > 250 || f.reconf_done.is_empty() {
                            let Some(pkey) = f.promoted.clone() else {
                                return;
                            };
                            let Some(r) = m.replicas.get(&pkey) else {
                                return;
                            };
                            Action::Reconf {
                                new_ip: r.ip.clone(),
                                new_port: r.port,
                                old_ip: f.old_ip.clone(),
                                old_port: f.old_port,
                                promoted: pkey,
                            }
                        } else {
                            Action::None
                        }
                    }
                }
            }
        };
        match action {
            Action::None => {}
            Action::Abort(reason) => {
                let mut st = self.state.lock().unwrap();
                if let Some(m) = st.masters.get_mut(name) {
                    m.failover = None;
                }
                drop(st);
                self.event(
                    "warning",
                    reason,
                    Some(("master", name, 0)),
                    &format!("master {name}"),
                );
            }
            Action::SelectSlave => {
                let mut st = self.state.lock().unwrap();
                if let Some(m) = st.masters.get_mut(name) {
                    m.failover.as_mut().unwrap().phase = FailoverPhase::SelectSlave;
                    m.failover.as_mut().unwrap().changed = now;
                }
                drop(st);
                self.event(
                    "warning",
                    "+elected-leader",
                    Some(("master", name, 0)),
                    &format!("master {name}"),
                );
                self.event(
                    "warning",
                    "+failover-state-select-slave",
                    Some(("master", name, 0)),
                    &format!("master {name}"),
                );
            }
            Action::SendPromote(mname, ip, port, _epoch) => {
                let (user, pass) = {
                    let st = self.state.lock().unwrap();
                    st.masters
                        .get(&mname)
                        .map(|m| (m.auth_user.clone(), m.auth_pass.clone()))
                        .unwrap_or((None, None))
                };
                let mut ok = false;
                if let Ok(mut conn) = RespConn::connect(&ip, port, 500)
                    && auth(&mut conn, &user, &pass)
                {
                    ok = conn.command(&[b"REPLICAOF", b"NO", b"ONE"]).is_ok();
                }
                if !ok {
                    // Retry next tick.
                    return;
                }
                {
                    let mut st = self.state.lock().unwrap();
                    if let Some(m) = st.masters.get_mut(&mname) {
                        let f = m.failover.as_mut().unwrap();
                        if f.phase == FailoverPhase::SendSlaveOf {
                            f.phase = FailoverPhase::WaitPromotion;
                            f.changed = now;
                        }
                    }
                }
                let promoted_name = {
                    let st = self.state.lock().unwrap();
                    st.masters
                        .get(&mname)
                        .and_then(|m| m.failover.as_ref())
                        .and_then(|f| f.promoted.clone())
                };
                let pname = promoted_name.unwrap_or_else(|| format!("{ip}:{port}"));
                self.event(
                    "warning",
                    "+promoted-slave",
                    Some(("slave", &pname, port)),
                    &format!("slave {pname} {ip} {port} @ {mname}"),
                );
                self.event(
                    "notice",
                    "+failover-state-wait-promotion",
                    Some(("slave", &pname, port)),
                    &format!("slave {pname} {ip} {port} @ {mname}"),
                );
            }
            Action::Reconf {
                new_ip,
                new_port,
                old_ip,
                old_port,
                promoted,
            } => {
                let st = self.state.lock().unwrap();
                let Some(m) = st.masters.get(name) else {
                    return;
                };
                let user = m.auth_user.clone();
                let pass = m.auth_pass.clone();
                let script = m.client_reconfig_script.clone();
                let other_replicas: Vec<(String, u16)> = m
                    .replicas
                    .iter()
                    .filter(|(k, _)| **k != promoted)
                    .map(|(_, r)| (r.ip.clone(), r.port))
                    .collect();
                drop(st);
                // Reconfigure other replicas first.
                for (rip, rport) in &other_replicas {
                    self.send_replicaof(rip, *rport, &new_ip, new_port, &user, &pass);
                    if let Some(sc) = &script {
                        run_script(
                            sc,
                            &[
                                name,
                                "observer",
                                "start",
                                &old_ip,
                                &old_port.to_string(),
                                &new_ip,
                                &new_port.to_string(),
                            ],
                            Some(1000),
                        );
                    }
                }
                // Demote the old master if reachable.
                let demoted =
                    self.send_replicaof_check(&old_ip, old_port, &new_ip, new_port, &user, &pass);
                if let Some(sc) = &script {
                    run_script(
                        sc,
                        &[
                            name,
                            "leader",
                            "start",
                            &old_ip,
                            &old_port.to_string(),
                            &new_ip,
                            &new_port.to_string(),
                        ],
                        Some(1000),
                    );
                }
                let promoted_runid = {
                    let mut st = self.state.lock().unwrap();
                    let Some(m) = st.masters.get_mut(name) else {
                        return;
                    };
                    let prunid = m
                        .replicas
                        .get(&promoted)
                        .map(|r| r.runid.clone())
                        .unwrap_or_default();
                    let epoch = m.failover.as_ref().map_or(0, |f| f.epoch);
                    m.replicas.remove(&promoted);
                    m.ip = new_ip.clone();
                    m.port = new_port;
                    m.config_epoch = epoch;
                    m.leader_epoch = epoch;
                    m.runid = prunid.clone();
                    m.role_reported = "master".into();
                    m.sdown = false;
                    m.sdown_since = None;
                    m.odown = false;
                    m.odown_since = None;
                    m.last_ok = now;
                    m.link_up = true;
                    m.failover = None;
                    if demoted {
                        let key = Master::addr_key(&old_ip, old_port);
                        m.replicas.entry(key).or_insert_with(|| Replica {
                            ip: old_ip.clone(),
                            port: old_port,
                            role_reported: "slave".into(),
                            master_link_status: "down".into(),
                            last_ok: now,
                            ..Replica::default()
                        });
                    }
                    prunid
                };
                let _ = promoted_runid;
                let msg = format!("{} {} {} {} {}", name, old_ip, old_port, new_ip, new_port);
                self.event(
                    "warning",
                    "+switch-master",
                    Some(("master", name, new_port)),
                    &msg,
                );
                if demoted {
                    self.event(
                        "notice",
                        "+convert-to-slave",
                        Some(("slave", &format!("{old_ip}:{old_port}"), old_port)),
                        &format!("slave {old_ip}:{old_port} {old_ip} {old_port} @ {name}"),
                    );
                }
                self.event(
                    "warning",
                    "+failover-end",
                    Some(("master", name, new_port)),
                    &format!("switch-master {name} {old_ip} {old_port} {new_ip} {new_port}"),
                );
                let _ = self.rewrite_config();
            }
        }
    }

    fn send_replicaof(
        &self,
        ip: &str,
        port: u16,
        new_ip: &str,
        new_port: u16,
        user: &Option<String>,
        pass: &Option<String>,
    ) {
        let _ = self.send_replicaof_check(ip, port, new_ip, new_port, user, pass);
    }
    fn send_replicaof_check(
        &self,
        ip: &str,
        port: u16,
        new_ip: &str,
        new_port: u16,
        user: &Option<String>,
        pass: &Option<String>,
    ) -> bool {
        let Ok(mut conn) = RespConn::connect(ip, port, 500) else {
            return false;
        };
        if !auth(&mut conn, user, pass) {
            return false;
        }
        let port_s = new_port.to_string();
        let ok = conn
            .command(&[b"REPLICAOF", new_ip.as_bytes(), port_s.as_bytes()])
            .is_ok();
        let _ = conn.command(&[b"CONFIG", b"REWRITE"]);
        ok
    }
}
