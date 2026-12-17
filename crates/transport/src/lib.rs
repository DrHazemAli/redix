use rr_kernel::{Args, Reply};
use rr_resp::{Protocol, read, write};
mod tls;
use std::{
    io::{self, BufReader, BufWriter, Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, Ordering},
    },
    thread,
    time::Duration,
};
pub use tls::{listen_tls, server_config};
#[derive(Clone)]
pub struct Outbound {
    writer: Arc<Mutex<BufWriter<TcpStream>>>,
    proto: Arc<AtomicU8>,
}
impl Outbound {
    fn proto(&self) -> Protocol {
        if self.proto.load(Ordering::Acquire) == 3 {
            Protocol::Resp3
        } else {
            Protocol::Resp2
        }
    }
    pub fn send(&self, reply: Reply) {
        let p = self.proto();
        if let Ok(mut out) = self.writer.lock() {
            if write(&mut *out, p, &reply).is_ok() && out.flush().is_ok() {
                return;
            }
            let _ = out.get_ref().shutdown(Shutdown::Both);
        }
    }
}
pub trait Client {
    fn takeover(&mut self, _args: &Args, _socket: &TcpStream) -> io::Result<bool> {
        Ok(false)
    }
    fn attach(&mut self, _outbound: Outbound) {}
    fn request(&mut self, args: Args, protocol: &mut Protocol) -> (Reply, bool);
}
pub(crate) struct TlsPrefixed<'a> {
    pending: Vec<u8>,
    pos: usize,
    stream: &'a mut rustls::StreamOwned<rustls::ServerConnection, TcpStream>,
}
impl Read for TlsPrefixed<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pos < self.pending.len() {
            let n = (self.pending.len() - self.pos).min(buf.len());
            buf[..n].copy_from_slice(&self.pending[self.pos..self.pos + n]);
            self.pos += n;
            return Ok(n);
        }
        self.stream.read(buf)
    }
}
pub(crate) fn read_command_tls(
    stream: &mut rustls::StreamOwned<rustls::ServerConnection, TcpStream>,
    pending: &mut Vec<u8>,
) -> io::Result<Option<Args>> {
    let old = std::mem::take(pending);
    let mut prefixed = TlsPrefixed {
        pending: old,
        pos: 0,
        stream,
    };
    let mut br = BufReader::with_capacity(16 * 1024, &mut prefixed);
    let res = read(&mut br);
    let leftover = br.buffer().to_vec();
    drop(br);
    let mut rest = leftover;
    if prefixed.pos < prefixed.pending.len() {
        rest.extend_from_slice(&prefixed.pending[prefixed.pos..]);
    }
    *pending = rest;
    res
}
fn flushes(writer: &Arc<Mutex<BufWriter<TcpStream>>>, data: &mut Vec<u8>) -> io::Result<()> {
    if data.is_empty() {
        return Ok(());
    }
    let mut out = writer.lock().unwrap();
    let result = out.write_all(data).and_then(|_| out.flush());
    data.clear();
    if result.is_err() {
        let _ = out.get_ref().shutdown(Shutdown::Both);
    }
    result
}
fn serve(mut socket: TcpStream, mut client: impl Client) -> io::Result<()> {
    socket.set_nodelay(true)?;
    socket.set_read_timeout(Some(Duration::from_secs(300)))?;
    socket.set_write_timeout(Some(Duration::from_secs(30)))?;
    let writer_socket = socket.try_clone()?;
    let proto = Arc::new(AtomicU8::new(2));
    let writer = Arc::new(Mutex::new(BufWriter::with_capacity(
        64 * 1024,
        writer_socket,
    )));
    let outbound = Outbound {
        writer: writer.clone(),
        proto: proto.clone(),
    };
    client.attach(outbound.clone());
    let mut input = Vec::with_capacity(64 * 1024);
    let mut output = Vec::with_capacity(64 * 1024);
    let mut scratch = [0u8; 64 * 1024];
    let mut p = Protocol::Resp2;
    let result = (|| -> io::Result<()> {
        loop {
            let mut ended = false;
            let mut cursor = 0usize;
            loop {
                let (args, next) = match rr_resp::parse_buffer(&input, cursor) {
                    Ok(Some(parsed)) => parsed,
                    Ok(None) => break,
                    Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                        let _ = write(&mut output, p, &Reply::err("ERR Protocol error"));
                        let _ = flushes(&writer, &mut output);
                        input.clear();
                        let _ = socket.shutdown(Shutdown::Both);
                        return Ok(());
                    }
                    Err(e) => return Err(e),
                };
                cursor = next;
                if args.is_empty() {
                    continue;
                }
                if client.takeover(&args, &socket)? {
                    ended = true;
                    break;
                }
                let (reply, end) = client.request(args, &mut p);
                proto.store(
                    match p {
                        Protocol::Resp3 => 3,
                        Protocol::Resp2 => 2,
                    },
                    Ordering::Release,
                );
                write(&mut output, p, &reply)?;
                if end {
                    ended = true;
                    break;
                }
            }
            flushes(&writer, &mut output)?;
            if ended {
                break;
            }
            if cursor > 0 {
                if cursor == input.len() {
                    input.clear();
                } else {
                    input.drain(..cursor);
                }
            }
            let n = socket.read(&mut scratch)?;
            if n == 0 {
                break;
            }
            if input.len().saturating_add(n) > 64 * 1024 * 1024 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "pipeline buffer limit",
                ));
            }
            input.extend_from_slice(&scratch[..n]);
        }
        Ok(())
    })();
    drop(outbound);
    drop(client);
    let _ = socket.shutdown(Shutdown::Both);
    result
}
pub fn listen<C: Client + Send + 'static>(
    listener: TcpListener,
    factory: impl Fn(u64) -> C,
) -> io::Result<()> {
    let live = Arc::new(());
    for (id, entry) in listener.incoming().enumerate() {
        let mut socket = entry?;
        if Arc::strong_count(&live) > 256 {
            let _ = socket.write_all(b"-ERR max number of clients reached\r\n");
            continue;
        }
        let guard = live.clone();
        let c = factory(id as u64 + 1);
        thread::Builder::new()
            .name(format!("client-{id}"))
            .spawn(move || {
                let _guard = guard;
                let _ = serve(socket, c);
            })?;
    }
    Ok(())
}
