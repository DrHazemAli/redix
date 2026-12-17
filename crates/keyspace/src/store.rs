use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
    },
};
pub type Bytes = Vec<u8>;
pub type Id = (u8, Bytes);
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct StreamId {
    pub ms: u64,
    pub seq: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pending {
    pub consumer: Bytes,
    pub delivery_time: i64,
    pub delivery_count: u64,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ConsumerState {
    pub seen_time: i64,
    pub active_time: i64,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ConsumerGroup {
    pub last_id: StreamId,
    pub entries_read: u64,
    pub pending: BTreeMap<StreamId, Pending>,
    pub consumers: BTreeMap<Bytes, ConsumerState>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StreamData {
    pub entries: BTreeMap<StreamId, Vec<(Bytes, Bytes)>>,
    pub last_id: StreamId,
    pub max_deleted_id: StreamId,
    pub entries_added: u64,
    pub groups: BTreeMap<Bytes, ConsumerGroup>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArrayData {
    pub count: u64,
    pub insert_idx: Option<u64>,
    pub elements: Vec<(u64, ArrayValue)>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ArrayValue {
    Str(Vec<u8>),
    SmallStr(Vec<u8>),
    Int(i64),
    Float(f64),
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Data {
    String(Bytes),
    List(VecDeque<Bytes>),
    Hash(BTreeMap<Bytes, Bytes>),
    Set(BTreeSet<Bytes>),
    Zset(BTreeMap<Bytes, f64>),
    Stream(StreamData),
    Array(ArrayData),
    Gcra(u64),
    Bitmap { byte_len: u64, payload: Vec<u8> },
    Module { id: u64, body: Vec<u8> },
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub data: Data,
    pub deadline: Option<i64>,
    #[serde(default)]
    pub field_ttls: BTreeMap<Bytes, i64>,
    #[serde(default)]
    pub attrs: Vec<Vec<u8>>,
}
impl Entry {
    pub fn new(data: Data) -> Self {
        Self {
            data,
            deadline: None,
            field_ttls: BTreeMap::new(),
            attrs: Vec::new(),
        }
    }
    pub fn with_deadline(data: Data, deadline: Option<i64>) -> Self {
        Self {
            data,
            deadline,
            field_ttls: BTreeMap::new(),
            attrs: Vec::new(),
        }
    }
    pub fn alive(&self, now: i64) -> bool {
        self.deadline.is_none_or(|x| x >= now)
    }
}
pub struct Watch(Arc<AtomicBool>, Option<i64>);
impl Watch {
    pub fn dirty(&self, now: i64) -> bool {
        self.0.load(Ordering::Acquire) || self.1.is_some_and(|d| d < now)
    }
}
#[derive(Default)]
pub struct Store {
    values: Image,
    watches: HashMap<Id, Weak<AtomicBool>>,
    deadlines: BTreeSet<(i64, Id)>,
}
impl Store {
    pub fn image(&self) -> Image {
        self.values.clone()
    }
    pub fn watch(&mut self, k: Id, t: i64) -> Watch {
        let deadline = self.get(&k, t).and_then(|x| x.deadline);
        let slot = self.watches.entry(k).or_default();
        let flag = slot.upgrade().unwrap_or_else(|| {
            let a = Arc::new(AtomicBool::new(false));
            *slot = Arc::downgrade(&a);
            a
        });
        Watch(flag, deadline)
    }
    pub fn sweep(&mut self, t: i64) {
        while let Some((d, k)) = self.deadlines.first().cloned() {
            if d >= t {
                break;
            }
            self.deadlines.remove(&(d, k.clone()));
            self.values.bucket_mut(&k).remove(&k);
        }
    }
    pub fn keys(&self, db: Option<u8>, t: i64) -> Vec<Id> {
        self.values
            .iter()
            .filter(|(k, v)| db.is_none_or(|d| d == k.0) && v.alive(t))
            .map(|(k, _)| k.clone())
            .collect()
    }
    pub fn raw_keys(&self, db: Option<u8>) -> Vec<Id> {
        self.values
            .iter()
            .filter(|(k, _)| db.is_none_or(|d| d == k.0))
            .map(|(k, _)| k.clone())
            .collect()
    }
    pub fn get(&self, k: &Id, t: i64) -> Option<&Entry> {
        self.values.pages[page(k)]
            .get(k)
            .map(Arc::as_ref)
            .filter(|x| x.alive(t))
    }
    pub fn raw_get(&self, k: &Id) -> Option<&Entry> {
        self.values.pages[page(k)].get(k).map(Arc::as_ref)
    }
    pub fn has_deadlines(&self) -> bool {
        self.values
            .iter()
            .any(|(_, e)| e.deadline.is_some() || !e.field_ttls.is_empty())
    }
    pub fn replace(&mut self, k: Id, v: Option<Entry>) {
        if !self.watches.is_empty()
            && let Some(a) = self.watches.remove(&k).and_then(|w| w.upgrade())
        {
            a.store(true, Ordering::Release)
        }
        let page = self.values.bucket_mut(&k);
        match v {
            Some(x) => {
                let new_deadline = x.deadline;
                if let Some(entry) = page.get_mut(&k) {
                    if let Some(d) = entry.deadline {
                        self.deadlines.remove(&(d, k.clone()));
                    }
                    if let Some(e) = Arc::get_mut(entry) {
                        *e = x;
                    } else {
                        *entry = Arc::new(x);
                    }
                    if let Some(d) = new_deadline {
                        self.deadlines.insert((d, k));
                    }
                } else {
                    if let Some(d) = new_deadline {
                        self.deadlines.insert((d, k.clone()));
                    }
                    page.insert(k, Arc::new(x));
                }
            }
            None => {
                if let Some(old) = page.remove(&k)
                    && let Some(d) = old.deadline
                {
                    self.deadlines.remove(&(d, k));
                }
            }
        }
    }
    pub fn prune(&mut self, k: &Id) {
        if self.watches.get(k).is_some_and(|w| w.strong_count() == 0) {
            self.watches.remove(k);
        }
    }
}

type Page = HashMap<Id, Arc<Entry>>;
#[derive(Clone)]
pub struct Image {
    pages: Vec<Arc<Page>>,
}
const PAGES: usize = 256;
fn page(id: &Id) -> usize {
    (rr_kernel::key_hash(id.0, &id.1) >> 32) as usize % PAGES
}
impl Default for Image {
    fn default() -> Self {
        Self {
            pages: {
                let empty = Arc::new(Page::new());
                vec![empty; PAGES]
            },
        }
    }
}
impl Image {
    fn bucket_mut(&mut self, id: &Id) -> &mut Page {
        Arc::make_mut(&mut self.pages[page(id)])
    }
    pub fn iter(&self) -> impl Iterator<Item = (&Id, &Entry)> {
        self.pages
            .iter()
            .flat_map(|p| p.iter().map(|(id, v)| (id, v.as_ref())))
    }
}
