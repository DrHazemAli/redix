//! CLUSTER INFO/SLOTS/SHARDS/NODES presentation helpers.
use super::*;

impl Cluster {
    pub(super) fn info_reply(&self) -> Reply {
        let st = self.state.lock().unwrap();
        let assigned = st.slots.iter().filter(|s| s.is_some()).count();
        let mut ok = 0usize;
        let mut pfail = 0usize;
        let mut fail = 0usize;
        for slot in st.slots.iter().flatten() {
            match st.nodes.get(slot) {
                Some(n) if n.flags & NODE_FAIL != 0 => fail += 1,
                Some(n) if n.flags & NODE_PFAIL != 0 => pfail += 1,
                Some(_) => ok += 1,
                None => {}
            }
        }
        let size = st
            .nodes
            .values()
            .filter(|n| n.is_master() && !st.slots_for(&n.id).is_empty())
            .count();
        let state = if st.cluster_ok(self.require_full_coverage) {
            "ok"
        } else {
            "fail"
        };
        let mine = st.nodes.get(&self.my_id).map_or(0, |n| n.config_epoch);
        let stats = self.stats.lock().unwrap();
        let text = format!(
            "cluster_state:{state}\r\ncluster_slots_assigned:{assigned}\r\ncluster_slots_ok:{ok}\r\ncluster_slots_pfail:{pfail}\r\ncluster_slots_fail:{fail}\r\ncluster_known_nodes:{}\r\ncluster_size:{size}\r\ncluster_current_epoch:{}\r\ncluster_my_epoch:{mine}\r\ncluster_stats_messages_sent:{}\r\ncluster_stats_messages_received:{}\r\ntotal_cluster_links_buffer_limit_exceeded:0\r\n",
            st.nodes.len(),
            st.current_epoch,
            stats.sent,
            stats.received
        );
        Reply::Bulk(text.into_bytes())
    }

    pub(super) fn node_inner(&self, id: &str) -> Reply {
        let st = self.state.lock().unwrap();
        let n = st.nodes.get(id);
        let (ip, port) = n
            .map(|n| {
                (
                    if n.ip.is_empty() {
                        String::new()
                    } else {
                        n.ip.clone()
                    },
                    n.port,
                )
            })
            .unwrap_or_default();
        Reply::Array(vec![
            Reply::Bulk(ip.into_bytes()),
            Reply::Int(port as i64),
            Reply::Bulk(id.as_bytes().to_vec()),
            Reply::Array(vec![]),
        ])
    }

    pub(super) fn slots_reply(&self) -> Reply {
        let st = self.state.lock().unwrap();
        let mut ranges: Vec<(u16, u16, String)> = vec![];
        let mut slot = 0usize;
        while slot < SLOTS {
            let Some(owner) = st.slots[slot].clone() else {
                slot += 1;
                continue;
            };
            let start = slot;
            while slot + 1 < SLOTS && st.slots[slot + 1].as_deref() == Some(owner.as_str()) {
                slot += 1;
            }
            let end = slot;
            slot += 1;
            if let Some(prev) = ranges.last_mut()
                && prev.2 == owner
                && prev.1 + 1 == start as u16
            {
                prev.1 = end as u16;
                continue;
            }
            ranges.push((start as u16, end as u16, owner));
        }
        drop(st);
        Reply::Array(
            ranges
                .into_iter()
                .map(|(s, e, owner)| {
                    let mut parts = vec![
                        Reply::Int(s as i64),
                        Reply::Int(e as i64),
                        self.node_inner(&owner),
                    ];
                    let replicas: Vec<String> = {
                        let st = self.state.lock().unwrap();
                        st.nodes
                            .values()
                            .filter(|n| n.master_id.as_deref() == Some(owner.as_str()))
                            .map(|n| n.id.clone())
                            .collect()
                    };
                    for r in replicas {
                        parts.push(self.node_inner(&r));
                    }
                    Reply::Array(parts)
                })
                .collect(),
        )
    }

    pub(super) fn shards_reply(&self) -> Reply {
        let st = self.state.lock().unwrap();
        let mut masters: Vec<String> = st
            .nodes
            .values()
            .filter(|n| n.is_master() && !st.slots_for(&n.id).is_empty())
            .map(|n| n.id.clone())
            .collect();
        if masters.is_empty() {
            masters.push(self.my_id.clone());
        }
        drop(st);
        Reply::Array(
            masters
                .into_iter()
                .map(|mid| {
                    let st = self.state.lock().unwrap();
                    let slots = st.slots_for(&mid);
                    let mut ranges = vec![];
                    let mut i = 0;
                    while i < slots.len() {
                        let start = slots[i];
                        let mut end = start;
                        while i + 1 < slots.len() && slots[i + 1] == end + 1 {
                            i += 1;
                            end = slots[i];
                        }
                        ranges.push(Reply::Int(start as i64));
                        ranges.push(Reply::Int(end as i64));
                        i += 1;
                    }
                    let mut ids: Vec<String> = st
                        .nodes
                        .values()
                        .filter(|n| n.master_id.as_deref() == Some(mid.as_str()))
                        .map(|n| n.id.clone())
                        .collect();
                    ids.push(mid.clone());
                    drop(st);
                    let nodes = ids
                        .into_iter()
                        .map(|id| {
                            let st = self.state.lock().unwrap();
                            let n = st.nodes.get(&id).cloned();
                            let (ip, port, role, health) = n
                                .map(|n| {
                                    (
                                        n.ip.clone(),
                                        n.port,
                                        if n.is_master() { "master" } else { "replica" },
                                        if n.flags & (NODE_FAIL | NODE_PFAIL) != 0 {
                                            "fail"
                                        } else {
                                            "online"
                                        },
                                    )
                                })
                                .unwrap_or_default();
                            Reply::Map(vec![
                                Reply::bulk("id"),
                                Reply::Bulk(id.into_bytes()),
                                Reply::bulk("port"),
                                Reply::Int(port as i64),
                                Reply::bulk("ip"),
                                Reply::Bulk(ip.as_bytes().to_vec()),
                                Reply::bulk("endpoint"),
                                Reply::Bulk(ip.into_bytes()),
                                Reply::bulk("role"),
                                Reply::bulk(role),
                                Reply::bulk("replication-offset"),
                                Reply::Int(0),
                                Reply::bulk("health"),
                                Reply::bulk(health),
                            ])
                        })
                        .collect();
                    Reply::Map(vec![
                        Reply::bulk("slots"),
                        Reply::Array(ranges),
                        Reply::bulk("nodes"),
                        Reply::Array(nodes),
                    ])
                })
                .collect(),
        )
    }

    pub(super) fn render_node_line(&self, st: &State, n: &Node) -> String {
        let mut parts = vec![
            n.id.clone(),
            format!("{}:{}@{}", n.ip, n.port, n.cport),
            super::commands::flags_string(st, n),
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
        let slots = st.slots_for(&n.id);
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
            if st.slots.get(*slot as usize).and_then(|x| x.as_ref()) == Some(&n.id) {
                parts.push(format!("[{slot}->-{target}]"));
            }
        }
        for (slot, src) in &st.importing {
            if st.slots.get(*slot as usize).and_then(|x| x.as_ref()) == Some(&n.id) {
                parts.push(format!("[{slot}-<-{src}]"));
            }
        }
        parts.join(" ")
    }

    pub(super) fn nodes_reply(&self) -> String {
        let st = self.state.lock().unwrap();
        let mut ids: Vec<&String> = st.nodes.keys().collect();
        ids.sort();
        let mut out = String::new();
        for id in ids {
            let n = &st.nodes[id];
            out.push_str(&self.render_node_line(&st, n));
            out.push('\n');
        }
        out.push_str(&format!(
            "vars currentEpoch {} lastVoteEpoch {}\n",
            st.current_epoch, st.last_vote_epoch
        ));
        out
    }
}
