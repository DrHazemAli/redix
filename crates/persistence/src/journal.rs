use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs::OpenOptions,
    io::{self, Read, Seek, Write},
    path::Path,
    sync::mpsc::{Receiver, SyncSender, sync_channel},
    thread,
};
type Record = (Vec<u8>, SyncSender<()>);
pub struct Journal(SyncSender<Record>);
const LIMIT: usize = 256 << 20;
fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "invalid or incomplete journal record",
    )
}
impl Journal {
    pub fn open<T: DeserializeOwned>(path: &Path, mut replay: impl FnMut(T)) -> io::Result<Self> {
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .read(true)
            .open(path)?;
        file.try_lock()?;
        if file.metadata()?.len() == 0 {
            file.write_all(b"RRJ1")?;
            file.sync_all()?
        }
        file.rewind()?;
        let mut word = [0; 4];
        file.read_exact(&mut word)?;
        if word != *b"RRJ1" {
            return Err(invalid());
        }
        loop {
            if file.read(&mut word[..1])? == 0 {
                break;
            }
            file.read_exact(&mut word[1..])?;
            let n = u32::from_le_bytes(word) as usize;
            if n > LIMIT {
                return Err(invalid());
            }
            let mut data = vec![0; n];
            file.read_exact(&mut data)?;
            file.read_exact(&mut word)?;
            if crc32fast::hash(&data) != u32::from_le_bytes(word) {
                return Err(invalid());
            }
            replay(bincode::deserialize(&data).map_err(|_| invalid())?);
        }
        Self::writer(file, false)
    }
    pub fn open_aof(
        path: &Path,
        apply: impl FnMut(Vec<rr_kernel::Args>) -> io::Result<()>,
    ) -> io::Result<Self> {
        Self::open_aof_from(path, 0, apply)
    }
    pub fn open_aof_from(
        path: &Path,
        start: u64,
        mut apply: impl FnMut(Vec<rr_kernel::Args>) -> io::Result<()>,
    ) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .open(path)?;
        file.try_lock()?;
        {
            let mut reader = io::BufReader::new(&file);
            if start > 0 {
                reader.seek(io::SeekFrom::Start(start))?;
            }
            let mut db = 0i64;
            let mut multi: Option<Vec<Vec<Vec<u8>>>> = None;
            let invalid = || {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "expected complete AOF command stream",
                )
            };
            while let Some(cmd) = crate::aof::next_command(&mut reader)? {
                let name = cmd[0].to_ascii_uppercase();
                if let Some(ops) = &mut multi {
                    if name == b"MULTI" {
                        return Err(invalid());
                    }
                    if name == b"EXEC" {
                        let batch = multi.take().unwrap();
                        if let Some(last) = batch.iter().rev().find_map(|op| {
                            if op
                                .first()
                                .is_some_and(|x| x.eq_ignore_ascii_case(b"SELECT"))
                                && op.len() == 2
                            {
                                rr_kernel::integer(&op[1]).filter(|d| (0..16).contains(d))
                            } else {
                                None
                            }
                        }) {
                            db = last;
                        }
                        apply(batch)?;
                    } else {
                        ops.push(cmd);
                    }
                    continue;
                }
                match name.as_slice() {
                    b"PING" => {}
                    b"MULTI" => multi = Some(vec![]),
                    b"SELECT" => {
                        if cmd.len() != 2 {
                            return Err(invalid());
                        }
                        db = rr_kernel::integer(&cmd[1])
                            .filter(|d| (0..16).contains(d))
                            .ok_or_else(invalid)?;
                    }
                    b"EXEC" | b"DISCARD" => return Err(invalid()),
                    _ => {
                        let select = vec![b"SELECT".to_vec(), db.to_string().into_bytes()];
                        apply(vec![select, cmd])?;
                    }
                }
            }
            if multi.is_some() {
                return Err(invalid());
            }
        }
        Self::writer(file, true)
    }
    fn writer(mut file: std::fs::File, raw: bool) -> io::Result<Self> {
        let (tx, rx) = sync_channel::<Record>(128);
        thread::Builder::new()
            .name("journal".into())
            .spawn(move || {
                while let Ok(first) = rx.recv() {
                    let mut acks = vec![];
                    for (v, ack) in std::iter::once(first).chain(rx.try_iter().take(63)) {
                        let result = if raw {
                            file.write_all(&v)
                        } else {
                            file.write_all(&(v.len() as u32).to_le_bytes())
                                .and_then(|_| file.write_all(&v))
                                .and_then(|_| file.write_all(&crc32fast::hash(&v).to_le_bytes()))
                        };
                        if result.is_err() {
                            std::process::abort()
                        }
                        acks.push(ack);
                    }
                    if file.sync_data().is_err() {
                        std::process::abort()
                    }
                    for ack in acks {
                        let _ = ack.send(());
                    }
                }
            })?;
        Ok(Self(tx))
    }
    pub fn submit<T: Serialize>(&self, value: &T) -> io::Result<Receiver<()>> {
        if bincode::serialized_size(value).map_err(|_| invalid())? > LIMIT as u64 {
            return Err(invalid());
        }
        let data = bincode::serialize(value).map_err(|_| invalid())?;
        self.submit_raw(data)
    }
    pub fn submit_raw(&self, data: Vec<u8>) -> io::Result<Receiver<()>> {
        if data.len() > LIMIT {
            return Err(invalid());
        }
        let (tx, rx) = sync_channel(1);
        self.0
            .try_send((data, tx))
            .map_err(|_| io::ErrorKind::WouldBlock)?;
        Ok(rx)
    }
}
