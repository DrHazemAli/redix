mod clock;

use rr_commands::Op;
use rr_engine::Engine;
use rr_kernel::{Args, OK, Reply, integer};
use std::collections::{BTreeMap, HashMap};
use std::net::{Shutdown, TcpStream};
use std::sync::Mutex;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicI64, Ordering},
    },
    thread,
};
fn seconds() -> i64 {
    (rr_kernel::monotonic_unix_ms() / 1000) as i64
}
pub struct Admin {
    pub engine: Arc<Engine>,
    pub replica: std::sync::Arc<AtomicBool>,
    pub port: std::sync::atomic::AtomicU16,
    file: Option<PathBuf>,
    saving: AtomicBool,
    last: AtomicI64,
    config: Mutex<BTreeMap<String, Vec<u8>>>,
    replicas: Mutex<HashMap<u64, TcpStream>>,
    replica_ports: Mutex<HashMap<u64, u16>>,
    pub(crate) master: std::sync::Arc<Mutex<Option<(String, u16)>>>,
}
impl Admin {
    pub fn register_replica(&self, id: u64, stream: TcpStream, port: u16) {
        self.replicas.lock().unwrap().insert(id, stream);
        if port != 0 {
            self.replica_ports.lock().unwrap().insert(id, port);
        }
    }
    pub fn unregister_client(&self, id: u64) {
        self.replicas.lock().unwrap().remove(&id);
        self.replica_ports.lock().unwrap().remove(&id);
    }
    pub fn set_port(&self, port: u16) {
        self.port.store(port, Ordering::Release);
    }
    pub fn with_shared(
        engine: Arc<Engine>,
        replica: Arc<AtomicBool>,
        master: std::sync::Arc<Mutex<Option<(String, u16)>>>,
        file: Option<PathBuf>,
        extra: BTreeMap<String, Vec<u8>>,
    ) -> Arc<Self> {
        let mut config = BTreeMap::new();
        for (k, v) in [
            ("databases", "16"),
            ("maxclients", "256"),
            ("timeout", "0"),
            ("appendonly", "no"),
            ("save", ""),
            ("requirepass", ""),
            ("maxmemory", "0"),
            ("maxmemory-policy", "noeviction"),
            ("tcp-keepalive", "300"),
            ("dir", "."),
            ("dbfilename", "dump.rdb"),
            ("appendfilename", "appendonly.aof"),
            ("appenddirname", "appendonlydir"),
            ("appendfsync", "everysec"),
            ("aof-use-rdb-preamble", "yes"),
            ("replica-read-only", "yes"),
            ("aclfile", ""),
            ("cluster-enabled", "no"),
            ("cluster-config-file", "nodes.conf"),
            ("cluster-node-timeout", "15000"),
            ("cluster-port", "0"),
            ("cluster-announce-ip", ""),
            ("cluster-announce-port", "0"),
            ("cluster-announce-bus-port", "0"),
            ("cluster-require-full-coverage", "yes"),
            ("cluster-allow-reads-when-down", "no"),
            ("redix-clock-mode", "legacy"),
            ("redix-clock-source", "manual"),
            ("redix-clock-trusted-states", "synchronized,free_running"),
            ("redix-clock-max-sync-age-ms", "30000"),
            ("redix-clock-drift-ppm", "15"),
            ("redix-clock-base-error-us", "500"),
            ("redix-clock-max-clock-error-us", "1000"),
            ("redix-clock-interval-width-us", "2000"),
            ("redix-clock-leap-handling", "slew"),
            ("redix-commit-wait", "no"),
            ("redix-commit-wait-timestamp", "latest"),
            ("redix-commit-wait-max-ms", "4"),
            ("redix-clock-trace-file", ""),
        ] {
            config.insert(k.to_string(), v.as_bytes().to_vec());
        }
        config.extend(extra);
        Arc::new(Self {
            engine,
            replica,
            port: std::sync::atomic::AtomicU16::new(0),
            file,
            saving: AtomicBool::new(false),
            last: AtomicI64::new(seconds()),
            config: Mutex::new(config),
            replicas: Mutex::new(HashMap::new()),
            replica_ports: Mutex::new(HashMap::new()),
            master,
        })
    }
    pub fn request(self: &Arc<Self>, user: &str, a: &Args) -> Option<Reply> {
        let first = a.first()?.to_ascii_uppercase();
        if first.as_slice() == b"AUTH" {
            return None;
        }
        if first.as_slice() == b"ACL" {
            return Some(self.acl(user, a));
        }
        if first.as_slice() == b"CONFIG" {
            return Some(self.config(a));
        }
        if first.as_slice() == b"INFO" {
            return Some(self.info(a));
        }
        if first.as_slice() == b"COMMAND" {
            return Some(self.command(a));
        }
        if first.as_slice() == b"SCRIPT" {
            return Some(self.script(a));
        }
        if first.as_slice() == b"CLUSTER" {
            return Some(Reply::err("ERR This instance has cluster support disabled"));
        }
        if first.as_slice() == b"MODULE" {
            return Some(module_command(a));
        }
        if first.as_slice() == b"FUNCTION" {
            return Some(self.function(a));
        }
        if matches!(
            first.as_slice(),
            b"REDIX.CLOCK" | b"REDIX.LOCK" | b"TRUETIME"
        ) {
            return Some(clock::command(self, a));
        }
        if first.as_slice() == b"WAIT" && a.len() == 3 {
            let num = integer(&a[1]).unwrap_or(-1);
            let timeout = integer(&a[2]).unwrap_or(-1);
            if num < 0 || timeout < 0 {
                return Some(Reply::err("ERR timeout is negative"));
            }
            let n = self.engine.wait(num as usize, timeout as u64);
            return Some(Reply::Int(n as i64));
        }
        if first.as_slice() == b"WAITAOF" && a.len() == 4 {
            let local = integer(&a[1]).unwrap_or(0);
            let replicas = integer(&a[2]).unwrap_or(0);
            let timeout = integer(&a[3]).unwrap_or(0);
            if local < 0 || replicas < 0 || timeout < 0 {
                return Some(Reply::err("ERR timeout is negative"));
            }
            return Some(Reply::Array(vec![
                Reply::Int(if local > 0 { 1 } else { 0 }),
                Reply::Int(if replicas > 0 {
                    self.engine.wait(replicas as usize, timeout as u64) as i64
                } else {
                    0
                }),
            ]));
        }
        if first.as_slice() == b"CLIENT" && a.len() >= 2 {
            let sub = a[1].to_ascii_uppercase();
            if sub == b"KILL" {
                let mut by_type = None;
                let mut by_id = None;
                let mut i = 2;
                while i < a.len() {
                    let opt = a[i].to_ascii_uppercase();
                    if (opt == b"TYPE" || opt == b"SKIPME") && i + 1 < a.len() {
                        if opt == b"TYPE" {
                            by_type = Some(a[i + 1].to_ascii_lowercase());
                        }
                        i += 2;
                    } else if opt == b"ID" && i + 1 < a.len() {
                        by_id = integer(&a[i + 1]);
                        i += 2;
                    } else {
                        break;
                    }
                }
                let mut killed = 0i64;
                if by_id.is_none()
                    && by_type
                        .as_deref()
                        .is_none_or(|t| t == b"replica" || t == b"slave")
                {
                    let mut reps = self.replicas.lock().unwrap();
                    for (_, sock) in reps.drain() {
                        let _ = sock.shutdown(Shutdown::Both);
                        killed += 1;
                    }
                }
                return Some(Reply::Int(killed));
            }
            if sub == b"LIST" {
                let reps = self.replicas.lock().unwrap();
                let mut out = String::new();
                for id in reps.keys() {
                    out.push_str(&format!("id={id} flags=S db=0 cmd=psync\n"));
                }
                return Some(Reply::Bulk(out.into_bytes()));
            }
        }
        if first.as_slice() == b"ROLE" && a.len() == 1 {
            return Some(if self.replica.load(Ordering::Acquire) {
                Reply::Array(vec![
                    Reply::bulk("slave"),
                    Reply::bulk("127.0.0.1"),
                    Reply::Int(0),
                    Reply::bulk("connected"),
                    Reply::Int(0),
                ])
            } else {
                Reply::Array(vec![
                    Reply::bulk("master"),
                    Reply::Int(0),
                    Reply::Array(vec![]),
                ])
            });
        }
        let cmd = &a[0];
        if cmd.eq_ignore_ascii_case(b"REPLCONF")
            && a.len() >= 3
            && a.len() % 2 == 1
            && !self.replica.load(Ordering::Acquire)
        {
            return Some(OK);
        }
        if (cmd.eq_ignore_ascii_case(b"REPLICAOF") || cmd.eq_ignore_ascii_case(b"SLAVEOF"))
            && a.len() == 3
        {
            if a[1].eq_ignore_ascii_case(b"NO") && a[2].eq_ignore_ascii_case(b"ONE") {
                self.engine.stop_replication();
                self.replica.store(false, Ordering::Release);
                *self.master.lock().unwrap() = None;
                return Some(OK);
            }
            let host = String::from_utf8_lossy(&a[1]).to_string();
            let Ok(port) = String::from_utf8_lossy(&a[2]).parse::<u16>() else {
                return Some(Reply::err("ERR Invalid master port"));
            };
            let my_port = self.port.load(Ordering::Acquire);
            if port == my_port && (host == "127.0.0.1" || host == "localhost") {
                return Some(Reply::err("ERR Can't replicate myself"));
            }
            self.replica.store(true, Ordering::Release);
            *self.master.lock().unwrap() = Some((host.clone(), port));
            let engine = self.engine.clone();
            let my_port = self.port.load(Ordering::Acquire);
            let _ = thread::Builder::new()
                .name("replicaof".into())
                .spawn(move || {
                    if let Err(e) = engine.follow_addr_with_port(&host, port, my_port) {
                        eprintln!("replicaof failed: {e}");
                    }
                });
            return Some(OK);
        }
        if cmd.eq_ignore_ascii_case(b"LASTSAVE") && a.len() == 1 {
            return Some(Reply::Int(self.last.load(Ordering::Acquire)));
        }
        let bg = cmd.eq_ignore_ascii_case(b"BGSAVE");
        if a.len() != 1 || (!bg && !cmd.eq_ignore_ascii_case(b"SAVE")) {
            return None;
        }
        let Some(path) = self.file.clone() else {
            return Some(Reply::err("ERR no RDB path configured"));
        };
        if self.saving.swap(true, Ordering::AcqRel) {
            return Some(Reply::err("ERR Background save already in progress"));
        }
        let state = self.clone();
        let save = move || {
            let result = state.engine.save(&path);
            if result.is_ok() {
                state.last.store(seconds(), Ordering::Release)
            }
            state.saving.store(false, Ordering::Release);
            result
        };
        Some(if bg {
            match thread::Builder::new().name("rdb".into()).spawn(move || {
                if let Err(e) = save() {
                    eprintln!("background save failed: {e}")
                }
            }) {
                Ok(_) => Reply::Status("Background saving started"),
                Err(_) => {
                    self.saving.store(false, Ordering::Release);
                    Reply::err("ERR cannot start background save")
                }
            }
        } else if save().is_ok() {
            OK
        } else {
            Reply::err("ERR saving failed")
        })
    }

    fn acl(&self, user: &str, a: &Args) -> Reply {
        let acl = self.engine.acl();
        let sub = a.get(1).map(|x| x.to_ascii_uppercase()).unwrap_or_default();
        let bad = || Reply::err("ERR wrong number of arguments");
        match sub.as_slice() {
            b"WHOAMI" if a.len() == 2 => Reply::Bulk(user.as_bytes().to_vec()),
            b"USERS" if a.len() == 2 => Reply::Array(
                acl.users()
                    .into_iter()
                    .map(|u| Reply::Bulk(u.into_bytes()))
                    .collect(),
            ),
            b"LIST" if a.len() == 2 => Reply::Array(
                acl.list()
                    .into_iter()
                    .map(|u| Reply::Bulk(u.into_bytes()))
                    .collect(),
            ),
            b"SETUSER" if a.len() >= 3 => {
                let name = String::from_utf8_lossy(&a[2]).to_string();
                match acl.set_user(&name, &a[3..]) {
                    Ok(()) => OK,
                    Err(e) => e,
                }
            }
            b"DELUSER" if a.len() >= 3 => {
                let names: Vec<String> = a[2..]
                    .iter()
                    .map(|x| String::from_utf8_lossy(x).to_string())
                    .collect();
                match acl.del_user(&names) {
                    Ok(n) => Reply::Int(n),
                    Err(e) => e,
                }
            }
            b"GETUSER" if a.len() == 3 => {
                let name = String::from_utf8_lossy(&a[2]).to_string();
                acl.get_user(&name).unwrap_or(Reply::Null)
            }
            b"CAT" => {
                if a.len() == 2 {
                    Reply::Array(
                        rr_engine::Acl::categories()
                            .iter()
                            .map(|c| Reply::bulk(*c))
                            .collect(),
                    )
                } else if a.len() == 3 {
                    let cat = String::from_utf8_lossy(&a[2]).to_string();
                    match acl.cat(&cat) {
                        Some(cmds) => Reply::Array(cmds.into_iter().map(Reply::bulk).collect()),
                        None => Reply::Error(format!("ERR Unknown category '{cat}'")),
                    }
                } else {
                    bad()
                }
            }
            b"GENPASS" => {
                if a.len() > 3 {
                    return bad();
                }
                let bits = if a.len() == 3 {
                    match integer(&a[2]).filter(|x| *x > 0 && *x <= 4096) {
                        Some(x) => x as usize,
                        None => {
                            return Reply::err(
                                "ERR ACL GENPASS argument must be the number of bits for the output password, a positive number up to 4096",
                            );
                        }
                    }
                } else {
                    256
                };
                Reply::Bulk(acl.genpass(bits).into_bytes())
            }
            b"LOG" if a.len() == 2 || a.len() == 3 => {
                if a.len() == 3 {
                    if a[2].eq_ignore_ascii_case(b"RESET") {
                        acl.log_reset();
                        OK
                    } else {
                        match integer(&a[2]).filter(|n| *n > 0) {
                            Some(n) => acl.log_reply(Some(n as usize)),
                            None => bad(),
                        }
                    }
                } else {
                    acl.log_reply(None)
                }
            }
            b"DRYRUN" if a.len() >= 4 => {
                let name = String::from_utf8_lossy(&a[2]).to_string();
                let op = Op {
                    name: String::from_utf8_lossy(&a[3]).to_ascii_uppercase(),
                    args: a[4..].to_vec(),
                };
                acl.dryrun(&name, &op)
            }
            b"LOAD" | b"SAVE" if a.len() == 2 => {
                let Some(path) = acl.file() else {
                    return Reply::err(
                        "ERR This Redis instance is not configured to use an ACL file. You may want to specify users via the ACL SETUSER command and then issue a CONFIG REWRITE (assuming you have a Redis configuration file set) in order to store users in the Redis configuration.",
                    );
                };
                let result = if sub == b"LOAD" {
                    acl.load_file(&path)
                } else {
                    acl.save_file(&path)
                };
                match result {
                    Ok(()) => OK,
                    Err(e) => e,
                }
            }
            b"HELP" => Reply::Array(vec![Reply::bulk("ACL WHOAMI"), Reply::bulk("ACL LIST")]),
            _ => bad(),
        }
    }
    fn config(&self, a: &Args) -> Reply {
        let sub = a.get(1).map(|x| x.to_ascii_uppercase()).unwrap_or_default();
        match sub.as_slice() {
            b"GET" if a.len() >= 3 => {
                let cfg = self.config.lock().unwrap();
                let mut out = vec![];
                for pat in &a[2..] {
                    let p = pat.to_ascii_lowercase();
                    for (k, v) in cfg.iter() {
                        if glob(&p, k.as_bytes()) {
                            out.push(Reply::bulk(k.as_str()));
                            out.push(Reply::Bulk(v.clone()));
                        }
                    }
                }
                Reply::Array(out)
            }
            b"SET" if a.len() >= 4 && (a.len() - 2).is_multiple_of(2) => {
                let mut cfg = self.config.lock().unwrap();
                for pair in a[2..].chunks_exact(2) {
                    let key = String::from_utf8_lossy(&pair[0]).to_ascii_lowercase();
                    if key.starts_with("redix-clock-") || key.starts_with("redix-commit-wait") {
                        return Reply::err("ERR clock configuration is immutable at runtime");
                    }
                    if key == "requirepass" {
                        let pw = if pair[1].is_empty() {
                            None
                        } else {
                            Some(pair[1].as_slice())
                        };
                        self.engine.acl().set_default_password(pw);
                    }
                    if key == "aclfile" {
                        let p = String::from_utf8_lossy(&pair[1]).to_string();
                        if p.is_empty() {
                            self.engine.acl().set_file(None);
                        } else {
                            self.engine
                                .acl()
                                .set_file(Some(std::path::PathBuf::from(p)));
                        }
                    }
                    cfg.insert(key, pair[1].clone());
                }
                OK
            }
            b"GETSET" | b"RESETSTAT" | b"REWRITE" => OK,
            _ => Reply::err(
                "ERR unknown subcommand or wrong number of arguments for 'config' command",
            ),
        }
    }
    fn info(&self, a: &Args) -> Reply {
        let _ = a;
        let role = if self.replica.load(Ordering::Acquire) {
            "slave"
        } else {
            "master"
        };
        let last = self.last.load(Ordering::Acquire);
        let cluster = self
            .config
            .lock()
            .unwrap()
            .get("cluster-enabled")
            .is_some_and(|v| v == b"yes");
        let mode = if cluster { "cluster" } else { "standalone" };
        let runid = self.engine.replication_replid();
        let offset = self.engine.replication_offset();
        let mut repl = format!(
            "# Replication\r\nrole:{role}\r\nconnected_slaves:",
            role = role
        );
        let ports: Vec<u16> = self
            .replica_ports
            .lock()
            .unwrap()
            .values()
            .copied()
            .collect();
        repl.push_str(&ports.len().to_string());
        repl.push_str("\r\n");
        for (i, port) in ports.iter().enumerate() {
            repl.push_str(&format!(
                "slave{i}:ip=127.0.0.1,port={port},state=online,offset={offset},lag=0\r\n"
            ));
        }
        if role == "slave" {
            let (host, port) = self
                .master
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| ("127.0.0.1".into(), 0));
            repl.push_str(&format!(
                "master_host:{host}\r\nmaster_port:{port}\r\nmaster_link_status:up\r\nmaster_last_io_seconds_ago:0\r\nslave_read_repl_offset:{offset}\r\nslave_repl_offset:{offset}\r\nslave_priority:100\r\nmaster_replid:{runid}\r\nmaster_repl_offset:{offset}\r\n"
            ));
        } else {
            repl.push_str(&format!(
                "master_replid:{runid}\r\nmaster_repl_offset:{offset}\r\n"
            ));
        }
        let cs = self.engine.clock().sample();
        let cc = self.engine.clock().config();
        let usable = !cc.enabled || cs.trusted();
        let cinfo = format!(
            "# Clock\r\nclock_mode:{}\r\nclock_state:{}\r\nclock_usable:{}\r\nclock_earliest_ns:{}\r\nclock_latest_ns:{}\r\nclock_sync_age_ms:{}\r\nclock_epoch:{}\r\n\r\n",
            if cc.enabled { "bounded" } else { "legacy" },
            cs.state.as_str(),
            if usable { 1 } else { 0 },
            cs.earliest_ns,
            cs.latest_ns,
            cs.sync_age_ms,
            cs.epoch
        );
        let text = format!(
            "# Server\r\nredis_version:7.4.7\r\nredis_mode:{mode}\r\nrun_id:{runid}\r\nprocess_id:{}\r\n\r\n# Clients\r\nconnected_clients:1\r\nmaxclients:256\r\n\r\n# Memory\r\nused_memory:0\r\nmaxmemory:0\r\nmaxmemory_policy:noeviction\r\n\r\n# Persistence\r\nloading:0\r\nrdb_bgsave_in_progress:0\r\nrdb_last_save_time:{last}\r\naof_enabled:{}\r\n\r\n{repl}\r\n{cinfo}# Stats\r\ntotal_connections_received:1\r\ntotal_commands_processed:0\r\nkeyspace_hits:0\r\nkeyspace_misses:0\r\n\r\n# Keyspace\r\n",
            std::process::id(),
            if self
                .config
                .lock()
                .unwrap()
                .get("appendonly")
                .is_some_and(|v| v == b"yes")
            {
                1
            } else {
                0
            },
        );
        Reply::Bulk(text.into_bytes())
    }
    fn command(&self, a: &Args) -> Reply {
        let sub = a.get(1).map(|x| x.to_ascii_uppercase()).unwrap_or_default();
        match sub.as_slice() {
            b"COUNT" => Reply::Int(250),
            b"INFO" => Reply::Array(
                a[2..]
                    .iter()
                    .map(|name| {
                        Reply::Array(vec![
                            Reply::Bulk(name.to_ascii_lowercase()),
                            Reply::Int(-1),
                            Reply::Array(vec![]),
                            Reply::Int(0),
                            Reply::Int(0),
                            Reply::Int(0),
                        ])
                    })
                    .collect(),
            ),
            b"DOCS" => Reply::Array(vec![]),
            _ => Reply::Array(vec![]),
        }
    }

    fn function(&self, a: &Args) -> Reply {
        let hub = self.engine.scripts();
        let sub = a.get(1).map(|x| x.to_ascii_uppercase()).unwrap_or_default();
        match sub.as_slice() {
            b"LOAD" if a.len() >= 3 => {
                let mut replace = false;
                let mut code_idx = 2;
                while code_idx < a.len() - 1 {
                    if a[code_idx].eq_ignore_ascii_case(b"REPLACE") {
                        replace = true;
                        code_idx += 1;
                    } else {
                        return Reply::Error(format!(
                            "ERR Unknown option given: {}",
                            String::from_utf8_lossy(&a[code_idx])
                        ));
                    }
                }
                if code_idx >= a.len() {
                    return Reply::err("ERR Function code is missing");
                }
                match hub.load_library(&a[code_idx], replace) {
                    Ok(name) => Reply::Bulk(name.into_bytes()),
                    Err(e) => e,
                }
            }
            b"DELETE" if a.len() == 3 => {
                let name = String::from_utf8_lossy(&a[2]).to_string();
                match hub.delete_library(&name) {
                    Ok(()) => OK,
                    Err(e) => e,
                }
            }
            b"FLUSH" if a.len() <= 3 => {
                if a.len() == 3
                    && !a[2].eq_ignore_ascii_case(b"SYNC")
                    && !a[2].eq_ignore_ascii_case(b"ASYNC")
                {
                    return Reply::err("ERR FUNCTION FLUSH only supports SYNC|ASYNC option");
                }
                hub.flush_libraries();
                OK
            }
            b"LIST" => {
                let mut pattern: Option<Vec<u8>> = None;
                let mut withcode = false;
                let mut i = 2;
                while i < a.len() {
                    if a[i].eq_ignore_ascii_case(b"LIBRARYNAME") && i + 1 < a.len() {
                        pattern = Some(a[i + 1].clone());
                        i += 2;
                    } else if a[i].eq_ignore_ascii_case(b"WITHCODE") {
                        withcode = true;
                        i += 1;
                    } else {
                        return Reply::err("ERR syntax error");
                    }
                }
                hub.function_list(pattern.as_deref(), withcode)
            }
            b"STATS" if a.len() == 2 => hub.function_stats(),
            b"DUMP" if a.len() == 2 => Reply::Bulk(hub.function_dump()),
            b"RESTORE" if a.len() == 3 || a.len() == 4 => {
                let policy = if a.len() == 4 {
                    String::from_utf8_lossy(&a[3]).to_ascii_lowercase()
                } else {
                    "append".into()
                };
                match hub.function_restore(&a[2], &policy) {
                    Ok(()) => OK,
                    Err(e) => e,
                }
            }
            b"HELP" if a.len() == 2 => Reply::Array(vec![
                Reply::bulk("LOAD [REPLACE] <FUNCTION CODE>"),
                Reply::bulk("DELETE <LIBRARY NAME>"),
                Reply::bulk("LIST [LIBRARYNAME PATTERN] [WITHCODE]"),
                Reply::bulk("STATS"),
                Reply::bulk("DUMP"),
                Reply::bulk("RESTORE <PAYLOAD> [FLUSH|APPEND|REPLACE]"),
                Reply::bulk("FLUSH [SYNC|ASYNC]"),
            ]),
            _ => Reply::err(
                "ERR unknown subcommand or wrong number of arguments for 'function' command",
            ),
        }
    }

    fn script(&self, a: &Args) -> Reply {
        let sub = a.get(1).map(|x| x.to_ascii_uppercase()).unwrap_or_default();
        let hub = self.engine.scripts();
        match sub.as_slice() {
            b"LOAD" if a.len() == 3 => Reply::Bulk(hub.load(&a[2]).into_bytes()),
            b"EXISTS" => Reply::Array(
                hub.exists(&a[2..])
                    .into_iter()
                    .map(|x| Reply::Int(x as i64))
                    .collect(),
            ),
            b"FLUSH" if a.len() <= 3 => {
                if a.len() == 3
                    && !a[2].eq_ignore_ascii_case(b"ASYNC")
                    && !a[2].eq_ignore_ascii_case(b"SYNC")
                {
                    return Reply::err("ERR SCRIPT FLUSH only support SYNC|ASYNC option");
                }
                hub.flush();
                OK
            }
            b"KILL" if a.len() == 2 => hub.kill(),
            b"DEBUG" => OK,
            b"HELP" => Reply::Array(vec![Reply::bulk("SCRIPT LOAD <script>")]),
            _ => Reply::err(
                "ERR unknown subcommand or wrong number of arguments for 'script' command",
            ),
        }
    }
}
fn glob(pattern: &[u8], text: &[u8]) -> bool {
    fn go(p: &[u8], t: &[u8], pi: usize, ti: usize, depth: usize) -> bool {
        if depth > 128 {
            return false;
        }
        if pi == p.len() {
            return ti == t.len();
        }
        match p[pi] {
            b'*' => {
                let next = pi + 1;
                if next == p.len() {
                    return true;
                }
                for n in ti..=t.len() {
                    if go(p, t, next, n, depth + 1) {
                        return true;
                    }
                }
                false
            }
            b'?' => ti < t.len() && go(p, t, pi + 1, ti + 1, depth + 1),
            c => ti < t.len() && c == t[ti] && go(p, t, pi + 1, ti + 1, depth + 1),
        }
    }
    go(pattern, text, 0, 0, 0)
}

fn module_command(a: &Args) -> Reply {
    let sub = a.get(1).map(|x| x.to_ascii_uppercase()).unwrap_or_default();
    match sub.as_slice() {
        b"LOAD" | b"LOADEX" => {
            if a.len() < 3 {
                return Reply::err("ERR wrong number of arguments for 'module|load' command");
            }
            let path = String::from_utf8_lossy(&a[2]).to_string();
            let mut configs = Vec::new();
            let mut args = Vec::new();
            if sub == b"LOADEX" {
                let mut i = 3;
                let mut in_args = false;
                while i < a.len() {
                    if !in_args && a[i].eq_ignore_ascii_case(b"CONFIG") && i + 2 < a.len() {
                        configs.push((
                            String::from_utf8_lossy(&a[i + 1]).to_string(),
                            String::from_utf8_lossy(&a[i + 2]).to_string(),
                        ));
                        i += 3;
                    } else if !in_args && a[i].eq_ignore_ascii_case(b"ARGS") {
                        in_args = true;
                        i += 1;
                    } else if in_args {
                        args.push(a[i].clone());
                        i += 1;
                    } else {
                        return Reply::err("ERR syntax error in MODULE LOADEX");
                    }
                }
            } else {
                args.extend_from_slice(&a[3..]);
            }
            match rr_modules::load_module(&path, args, configs) {
                Ok(_) => OK,
                Err(e) => {
                    eprintln!("module load failed: {e}");
                    Reply::err("ERR Error loading the extension. Please check the server logs.")
                }
            }
        }
        b"UNLOAD" => {
            if a.len() != 3 {
                return Reply::err("ERR wrong number of arguments for 'module|unload' command");
            }
            let name = String::from_utf8_lossy(&a[2]).to_string();
            match rr_modules::unload_module(&name) {
                Ok(()) => OK,
                Err(e) => Reply::Error(format!("ERR Error unloading module: {e}")),
            }
        }
        b"LIST" if a.len() == 2 => rr_modules::module_list(),
        b"HELP" => Reply::Array(vec![
            Reply::bulk("LOAD <path> [args...]"),
            Reply::bulk("LOADEX <path> [CONFIG <name> <value> ...] [ARGS <args...>]"),
            Reply::bulk("UNLOAD <name>"),
            Reply::bulk("LIST"),
            Reply::bulk("HELP"),
        ]),
        _ => Reply::err("ERR unknown subcommand or wrong number of arguments for 'module' command"),
    }
}
