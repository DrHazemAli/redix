//! Orders owner reservations and publishes one set of effects per request.
mod acl;
mod clock;
mod locks;
mod overlay;
mod pubsub;
mod recovery;
mod script;
pub use acl::Acl;
use overlay::{Base, Changes, Overlay};
pub use pubsub::{PubSub, PushSink};
use rr_commands::{Op, WRONGTYPE};
use rr_kernel::{Owner, Reply, TrueTime, TxId};
use rr_keyspace::{Entry, Id, Store, Watch};
use rr_persistence::FileJournal;
use rr_transactions::{Installation as Production, Installation};
pub use script::ScriptHub;
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::Path,
    sync::{Arc, RwLock, RwLockWriteGuard},
};
fn owner_parts(db: u8, key: &[u8], n: usize) -> usize {
    rr_kernel::key_hash(db, key) as usize % n
}
fn owner(id: &Id, n: usize) -> usize {
    owner_parts(id.0, &id.1, n)
}
pub struct Engine {
    shards: Vec<Arc<RwLock<Store>>>,
    journal: Option<FileJournal>,
    aof: bool,
    feed: rr_replication::Feed,
    pubsub: Arc<PubSub>,
    acl: Arc<Acl>,
    scripts: Arc<ScriptHub>,
    extras: std::sync::Mutex<Vec<Vec<u8>>>,
    upstream_stop: std::sync::Mutex<Option<Arc<std::sync::atomic::AtomicBool>>>,
    notify: Arc<(std::sync::Mutex<u64>, std::sync::Condvar)>,
    blockers: std::sync::atomic::AtomicUsize,
    pub(crate) clock: Arc<TrueTime>,
    pub(crate) locks: std::sync::Mutex<locks::LockTable>,
    pub(crate) loading: std::sync::atomic::AtomicBool,
}
pub struct Connection {
    engine: Arc<Engine>,
    watched: BTreeMap<Id, Watch>,
    client: u64,
    serial: u64,
}
impl Engine {
    pub fn open(n: usize, path: Option<&Path>) -> io::Result<Arc<Self>> {
        Self::open_with_clock(n, path, TrueTime::disabled())
    }
    pub fn open_with_clock(
        n: usize,
        path: Option<&Path>,
        clock: Arc<TrueTime>,
    ) -> io::Result<Arc<Self>> {
        assert!((1..=64).contains(&n));
        let shards: Vec<_> = (0..n)
            .map(|_| Arc::new(RwLock::new(Store::default())))
            .collect();
        let journal = path
            .map(|p| {
                FileJournal::open(p, |batch: Changes| {
                    for (k, v) in batch {
                        shards[owner(&k, n)].write().unwrap().replace(k, v);
                    }
                })
            })
            .transpose()?;
        Ok(Arc::new(Self {
            shards,
            journal,
            aof: false,
            feed: recovery::feed()?,
            pubsub: Arc::new(PubSub::default()),
            acl: Arc::new(Acl::default()),
            scripts: Arc::new(ScriptHub::default()),
            extras: std::sync::Mutex::new(Vec::new()),
            upstream_stop: std::sync::Mutex::new(None),
            notify: Arc::new((std::sync::Mutex::new(0), std::sync::Condvar::new())),
            blockers: std::sync::atomic::AtomicUsize::new(0),
            clock,
            locks: std::sync::Mutex::new(locks::LockTable::default()),
            loading: std::sync::atomic::AtomicBool::new(false),
        }))
    }
    pub fn connect(self: &Arc<Self>, client: u64) -> Connection {
        Connection {
            engine: self.clone(),
            watched: BTreeMap::new(),
            client,
            serial: 0,
        }
    }
    pub fn pubsub(&self) -> &Arc<PubSub> {
        &self.pubsub
    }
    pub fn acl(&self) -> &Arc<Acl> {
        &self.acl
    }
    pub fn scripts(&self) -> &Arc<ScriptHub> {
        &self.scripts
    }
    pub fn all_keys(&self) -> Vec<(u8, Vec<u8>)> {
        let view = self.clock_view();
        let t = view.now();
        let raw = view.bounded && !view.trusted;
        let guards: Vec<_> = self.shards.iter().map(|s| s.read().unwrap()).collect();
        let mut out = Vec::new();
        for guard in guards {
            out.extend(if raw {
                guard.raw_keys(None)
            } else {
                guard.keys(None, t)
            });
        }
        out
    }
    pub fn get_entry(&self, db: u8, key: &[u8]) -> Option<Entry> {
        let id = (db, key.to_vec());
        let n = self.shards.len();
        let view = self.clock_view();
        let t = view.now();
        let raw = view.bounded && !view.trusted;
        let guard = self.shards[owner(&id, n)].read().unwrap();
        if raw {
            guard.raw_get(&id).cloned()
        } else {
            guard.get(&id, t).cloned()
        }
    }
    pub fn key_exists(&self, db: u8, key: &[u8]) -> bool {
        let id = (db, key.to_vec());
        let n = self.shards.len();
        let view = self.clock_view();
        let t = view.now();
        let raw = view.bounded && !view.trusted;
        let guard = self.shards[owner(&id, n)].read().unwrap();
        if raw {
            guard.raw_get(&id).is_some()
        } else {
            guard.get(&id, t).is_some()
        }
    }
    pub fn replication_offset(&self) -> u64 {
        self.feed.offset()
    }
    pub fn run_with(
        &self,
        user: &str,
        db: u8,
        f: impl FnOnce(&mut dyn rr_commands::Dataset, i64) -> Reply,
    ) -> Reply {
        let n = self.shards.len();
        let clock_view = self.clock_view();
        if clock_view.bounded && !clock_view.trusted && !clock_view.loading {
            return Reply::Error(rr_kernel::ClockError::Untrusted(clock_view.state).to_string());
        }
        let mut guards: BTreeMap<usize, RwLockWriteGuard<'_, Store>> = BTreeMap::new();
        for (i, shard) in self.shards.iter().enumerate() {
            guards.insert(i, shard.write().unwrap());
        }
        let t = clock_view.now();
        if clock_view.trusted {
            for guard in guards.values_mut() {
                guard.sweep(t);
            }
        }
        let (reply, changes) = {
            let mut view = Overlay {
                db,
                now: t,
                now_latest: clock_view.latest(),
                bounded: clock_view.bounded,
                clock_trusted: clock_view.trusted,
                clock_state: clock_view.state,
                loading: clock_view.loading,
                base: Base::Reserved(&guards, n),
                changes: Changes::new(),
                writes: 0,
                pubsub: &self.pubsub,
                acl: &self.acl,
                scripts: &self.scripts,
                user: user.to_string(),
                acl_prechecked: false,
            };
            let reply = f(&mut view, t);
            (reply, view.changes)
        };
        if changes.is_empty() {
            return reply;
        }
        if let Err(e) = self.commit_gate() {
            return e;
        }
        let ack = if let Some(j) = &self.journal {
            let submission = if self.aof {
                j.submit_raw(rr_persistence::aof::encode(&changes))
            } else {
                j.submit(&changes)
            };
            match submission {
                Ok(a) => Some(a),
                Err(_) => return Reply::err("MISCONF journal admission failed"),
            }
        } else {
            None
        };
        if self.feed.active() {
            self.feed.publish(rr_persistence::aof::encode(&changes));
        }
        let mut groups = BTreeMap::<usize, Changes>::new();
        for (k, v) in changes {
            groups.entry(owner(&k, n)).or_default().insert(k, v);
        }
        let id = TxId {
            epoch: 0,
            serial: 1,
            home: Owner(0),
        };
        let participants: Vec<Owner> = (0..n).map(|i| Owner(i as u16)).collect();
        let mut install = Production::new(id, &participants).unwrap();
        for (&i, batch) in &mut groups {
            if let Some(guard) = guards.get_mut(&i) {
                if clock_view.trusted {
                    guard.sweep(t);
                }
                for (k, v) in batch.drain() {
                    guard.replace(k, v);
                }
            }
            install.installed(id, Owner(i as u16)).unwrap();
        }
        for i in 0..n {
            if !groups.contains_key(&i) {
                install.installed(id, Owner(i as u16)).unwrap();
            }
        }
        let permit = install.finish().unwrap();
        assert_eq!(permit.transaction(), id);
        drop(guards);
        if let Some(a) = ack
            && a.recv().is_err()
        {
            std::process::abort()
        }
        self.notify_change();
        reply
    }
    pub fn publish_local(&self, channel: &[u8], message: &[u8]) -> i64 {
        self.pubsub.publish(channel, message)
    }
    fn notify_change(&self) {
        if self.blockers.load(std::sync::atomic::Ordering::Acquire) == 0 {
            return;
        }
        let (lock, cv) = &*self.notify;
        if let Ok(mut g) = lock.lock() {
            *g += 1;
            cv.notify_all();
        }
    }
    fn notify_generation(&self) -> u64 {
        let (lock, _) = &*self.notify;
        *lock.lock().unwrap()
    }
    fn wait_change(&self, generation: u64, timeout: Option<std::time::Duration>) {
        let (lock, cv) = &*self.notify;
        let g = lock.lock().unwrap();
        if *g != generation {
            return;
        }
        match timeout {
            Some(d) => {
                drop(cv.wait_timeout_while(g, d, |x| *x == generation));
            }
            None => {
                drop(cv.wait_while(g, |x| *x == generation));
            }
        }
    }
}
impl Drop for Connection {
    fn drop(&mut self) {
        self.clear()
    }
}
struct BlockingGuard {
    engine: Arc<Engine>,
}
impl Drop for BlockingGuard {
    fn drop(&mut self) {
        self.engine
            .blockers
            .fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}
impl Connection {
    pub fn clear(&mut self) {
        for (k, watch) in std::mem::take(&mut self.watched) {
            drop(watch);
            let n = self.engine.shards.len();
            self.engine.shards[owner(&k, n)].write().unwrap().prune(&k);
        }
    }
    pub fn watch(&mut self, db: u8, keys: &[Vec<u8>]) {
        let n = self.engine.shards.len();
        let t = self.engine.clock_view().now();
        for key in keys {
            let id = (db, key.clone());
            let watch = self.engine.shards[owner(&id, n)]
                .write()
                .unwrap()
                .watch(id.clone(), t);
            self.watched.entry(id).or_insert(watch);
        }
    }
    pub fn blocking_as(&mut self, user: &str, db: u8, op: &Op) -> Reply {
        let timeout_arg: &[u8] = match op.name.as_str() {
            "BLPOP" | "BRPOP" | "BZPOPMIN" | "BZPOPMAX" => {
                op.args.last().map(Vec::as_slice).unwrap_or(b"")
            }
            "BLMOVE" => op.args.get(4).map(Vec::as_slice).unwrap_or(b""),
            "BRPOPLPUSH" => op.args.get(2).map(Vec::as_slice).unwrap_or(b""),
            "BLMPOP" | "BZMPOP" => op.args.first().map(Vec::as_slice).unwrap_or(b""),
            _ => return Reply::err("ERR syntax error"),
        };
        let seconds = match std::str::from_utf8(timeout_arg)
            .ok()
            .and_then(|s| s.parse::<f64>().ok())
        {
            Some(x) if x.is_finite() && x >= 0.0 => x,
            _ => return Reply::err("ERR timeout is not a float or out of range"),
        };
        let deadline = if seconds == 0.0 {
            None
        } else {
            match std::time::Duration::try_from_secs_f64(seconds) {
                Ok(d) => Some(std::time::Instant::now() + d),
                Err(_) => return Reply::err("ERR timeout is not a float or out of range"),
            }
        };
        self.engine
            .blockers
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        let _blocking_guard = BlockingGuard {
            engine: self.engine.clone(),
        };
        loop {
            let generation = self.engine.notify_generation();
            let next = Op {
                name: op.name.clone(),
                args: op.args.clone(),
            };
            let reply = self.execute_as(user, db, vec![next], false);
            if !matches!(reply, Reply::Abort) {
                return reply;
            }
            let remaining = match deadline {
                None => None,
                Some(d) => {
                    let now = std::time::Instant::now();
                    if now >= d {
                        return Reply::Abort;
                    }
                    Some(d - now)
                }
            };
            self.engine.wait_change(generation, remaining);
        }
    }
    pub fn execute(&mut self, db: u8, ops: Vec<Op>, exec: bool) -> Reply {
        self.execute_as("default", db, ops, exec)
    }
    pub fn execute_as(&mut self, user: &str, db: u8, ops: Vec<Op>, exec: bool) -> Reply {
        let r = self.batch_as(user, db, ops, exec, false);
        if exec {
            self.clear()
        }
        r
    }
    pub fn execute_prechecked(&mut self, user: &str, db: u8, ops: Vec<Op>, exec: bool) -> Reply {
        let r = self.batch_as(user, db, ops, exec, true);
        if exec {
            self.clear()
        }
        r
    }
    fn single_view(
        &self,
        store: &Store,
        db: u8,
        user: &str,
        op: &Op,
        acl_prechecked: bool,
        clock_view: clock::ClockView,
    ) -> (Reply, Changes) {
        let t = clock_view.now();
        let mut view = Overlay {
            db,
            now: t,
            now_latest: clock_view.latest(),
            bounded: clock_view.bounded,
            clock_trusted: clock_view.trusted,
            clock_state: clock_view.state,
            loading: clock_view.loading,
            base: Base::Local(store),
            changes: Changes::new(),
            writes: 0,
            pubsub: &self.engine.pubsub,
            acl: &self.engine.acl,
            scripts: &self.engine.scripts,
            user: if acl_prechecked {
                String::new()
            } else {
                user.to_string()
            },
            acl_prechecked,
        };
        let reply = view.apply(op);
        (reply, view.changes)
    }
    fn execute_single(
        &self,
        db: u8,
        user: &str,
        mut op: Op,
        idx: usize,
        acl_prechecked: bool,
        clock_view: clock::ClockView,
    ) -> Reply {
        if op.read_only() {
            let guard = self.engine.shards[idx].read().unwrap();
            if acl_prechecked && !clock_view.bounded && op.name == "GET" && op.args.len() == 1 {
                let key = op.args.pop().unwrap();
                return match guard.get(&(db, key), clock_view.now()) {
                    None => Reply::Null,
                    Some(Entry {
                        data: rr_keyspace::Data::String(value),
                        ..
                    }) => Reply::Bulk(value.clone()),
                    Some(_) => Reply::err(WRONGTYPE),
                };
            }
            let (reply, changes) =
                self.single_view(&guard, db, user, &op, acl_prechecked, clock_view);
            debug_assert!(changes.is_empty());
            return reply;
        }
        let mut guard = self.engine.shards[idx].write().unwrap();
        let s = &mut *guard;
        if clock_view.trusted {
            s.sweep(clock_view.now());
        }
        // Consume both buffers only for unconditional, pre-authorized SET.
        // Journaled writes, replication and bounded clocks retain the full effect path.
        if acl_prechecked
            && !clock_view.bounded
            && op.name == "SET"
            && op.args.len() == 2
            && !self.engine.feed.active()
        {
            let value = op.args.pop().unwrap();
            let key = op.args.pop().unwrap();
            s.replace(
                (db, key),
                Some(Entry::new(rr_keyspace::Data::String(value))),
            );
            self.engine.notify_change();
            return rr_kernel::OK;
        }
        let (reply, changes) = self.single_view(&*s, db, user, &op, acl_prechecked, clock_view);
        if !changes.is_empty() && self.engine.feed.active() {
            self.engine
                .feed
                .publish(rr_persistence::aof::encode(&changes));
        }
        let changed = !changes.is_empty();
        for (k, v) in changes {
            s.replace(k, v);
        }
        if changed {
            self.engine.notify_change();
        }
        reply
    }
    fn batch_as(
        &mut self,
        user: &str,
        db: u8,
        ops: Vec<Op>,
        exec: bool,
        acl_prechecked: bool,
    ) -> Reply {
        if !exec
            && ops.len() == 1
            && let Some(key) = ops[0].single_key()
            && self.engine.journal.is_none()
        {
            let clock_view = self.engine.clock_view();
            if !(self.engine.clock.commit_wait_enabled() && !clock_view.loading) {
                let idx = owner_parts(db, key, self.engine.shards.len());
                return self.execute_single(
                    db,
                    user,
                    ops.into_iter().next().unwrap(),
                    idx,
                    acl_prechecked,
                    clock_view,
                );
            }
        }
        let engine = self.engine.clone();
        let n = engine.shards.len();
        let mut owners = BTreeSet::new();
        if exec {
            owners.extend(self.watched.keys().map(|k| owner(k, n)))
        }
        for op in &ops {
            if let Some(keys) = op.keys() {
                owners.extend(keys.into_iter().map(|k| owner_parts(db, k, n)))
            } else {
                owners.extend(0..n);
                break;
            }
        }
        let clock_view = engine.clock_view();
        let t = clock_view.now();
        let later = clock_view.latest();
        let trusted = clock_view.trusted;
        if exec && clock_view.bounded && !trusted && !clock_view.loading && !self.watched.is_empty()
        {
            let has_gated = self.watched.keys().any(|(db, key)| {
                engine
                    .get_entry(*db, key)
                    .is_some_and(|e| e.deadline.is_some() || !e.field_ttls.is_empty())
            });
            if has_gated {
                return Reply::Error(
                    rr_kernel::ClockError::Untrusted(clock_view.state).to_string(),
                );
            }
        }
        let mut guards: BTreeMap<usize, RwLockWriteGuard<'_, Store>> = BTreeMap::new();
        for &i in &owners {
            guards.insert(i, engine.shards[i].write().unwrap());
        }
        if trusted {
            for guard in guards.values_mut() {
                guard.sweep(t);
            }
        }
        if exec && trusted && self.watched.values().any(|w| w.dirty(t)) {
            return Reply::Abort;
        }
        let needs_user = !acl_prechecked
            || ops
                .iter()
                .any(|op| matches!(op.name.as_str(), "EVAL" | "EVALSHA" | "FCALL" | "FCALL_RO"));
        let (reply, changes) = {
            let mut view = Overlay {
                db,
                now: t,
                now_latest: later,
                bounded: clock_view.bounded,
                clock_trusted: clock_view.trusted,
                clock_state: clock_view.state,
                loading: clock_view.loading,
                base: Base::Reserved(&guards, n),
                changes: Changes::new(),
                writes: 0,
                pubsub: &engine.pubsub,
                acl: &engine.acl,
                scripts: &engine.scripts,
                user: if needs_user {
                    user.to_string()
                } else {
                    String::new()
                },
                acl_prechecked,
            };
            if exec && let Some(err) = ops.iter().find_map(|op| view.gate_error(op)) {
                return err;
            }
            let reply = if exec {
                Reply::Array(ops.iter().map(|x| view.apply(x)).collect())
            } else {
                view.apply(&ops[0])
            };
            (reply, view.changes)
        };
        if changes.is_empty() {
            return reply;
        }
        if let Err(e) = engine.commit_gate() {
            return e;
        }
        let ack = if let Some(j) = &engine.journal {
            let submission = if engine.aof {
                j.submit_raw(rr_persistence::aof::encode(&changes))
            } else {
                j.submit(&changes)
            };
            match submission {
                Ok(a) => Some(a),
                Err(_) => return Reply::err("MISCONF journal admission failed"),
            }
        } else {
            None
        };
        if engine.feed.active() {
            engine.feed.publish(rr_persistence::aof::encode(&changes));
        }
        let mut groups = BTreeMap::<usize, Changes>::new();
        for (k, v) in changes {
            groups.entry(owner(&k, n)).or_default().insert(k, v);
        }
        self.serial += 1;
        let first_owner = owners.first().copied().unwrap_or(0);
        let id = TxId {
            epoch: self.client,
            serial: self.serial,
            home: Owner(first_owner as u16),
        };
        let participants: Vec<Owner> = owners.iter().map(|&i| Owner(i as u16)).collect();
        let mut install = Installation::new(id, &participants).unwrap();
        let had_changes = !groups.is_empty();
        for &i in &owners {
            if let Some(batch) = groups.remove(&i) {
                let guard = guards.get_mut(&i).unwrap();
                if trusted {
                    guard.sweep(t);
                }
                for (k, v) in batch {
                    guard.replace(k, v);
                }
            }
            install.installed(id, Owner(i as u16)).unwrap();
        }
        let permit = install.finish().unwrap();
        assert_eq!(permit.transaction(), id);
        drop(guards);
        if let Some(a) = ack
            && a.recv().is_err()
        {
            std::process::abort()
        }
        if had_changes {
            engine.notify_change();
        }
        reply
    }
}
