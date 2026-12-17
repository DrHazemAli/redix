//! Redis Cluster legacy bus framing (RCmb, protocol version 1).
pub const HEADER_LEN: usize = 2256;
pub const GOSSIP_LEN: usize = 104;
pub const SLOTS: usize = 16384;
pub const SLOT_BYTES: usize = SLOTS / 8;
pub const NAME_LEN: usize = 40;

pub const TYPE_PING: u16 = 0;
pub const TYPE_PONG: u16 = 1;
pub const TYPE_MEET: u16 = 2;
pub const TYPE_FAIL: u16 = 3;
pub const TYPE_PUBLISH: u16 = 4;
pub const TYPE_FAILOVER_AUTH_REQUEST: u16 = 5;
pub const TYPE_FAILOVER_AUTH_ACK: u16 = 6;
pub const TYPE_UPDATE: u16 = 7;
pub const TYPE_PUBLISHSHARD: u16 = 10;

pub const NODE_MASTER: u16 = 1;
pub const NODE_SLAVE: u16 = 2;
pub const NODE_PFAIL: u16 = 4;
pub const NODE_FAIL: u16 = 8;
pub const NODE_MYSELF: u16 = 16;
pub const NODE_HANDSHAKE: u16 = 32;
pub const NODE_NOADDR: u16 = 64;
pub const NODE_NOFAILOVER: u16 = 512;

pub struct Header {
    pub port: u16,
    pub msg_type: u16,
    pub count: u16,
    pub current_epoch: u64,
    pub config_epoch: u64,
    pub sender: String,
    pub slots: Vec<u8>,
    pub slaveof: Option<String>,
    pub myip: String,
    pub cport: u16,
    pub flags: u16,
}

pub struct Gossip {
    pub id: String,
    pub ip: String,
    pub port: u16,
    pub cport: u16,
    pub flags: u16,
    pub ping_sent: u32,
    pub pong_received: u32,
}

pub struct BuildHeader<'a> {
    pub msg_type: u16,
    pub sender: &'a str,
    pub slots: &'a [u8; SLOT_BYTES],
    pub slaveof: Option<&'a str>,
    pub ip: &'a str,
    pub port: u16,
    pub cport: u16,
    pub flags: u16,
    pub state: u8,
    pub current_epoch: u64,
    pub config_epoch: u64,
    pub offset: u64,
    pub mflags: [u8; 3],
}

fn put_u16(v: &mut [u8], off: usize, n: u16) {
    v[off..off + 2].copy_from_slice(&n.to_be_bytes());
}
fn put_u32(v: &mut [u8], off: usize, n: u32) {
    v[off..off + 4].copy_from_slice(&n.to_be_bytes());
}
fn put_u64(v: &mut [u8], off: usize, n: u64) {
    v[off..off + 8].copy_from_slice(&n.to_be_bytes());
}
fn get_u16(v: &[u8], off: usize) -> u16 {
    u16::from_be_bytes(v[off..off + 2].try_into().unwrap())
}
fn get_u32(v: &[u8], off: usize) -> u32 {
    u32::from_be_bytes(v[off..off + 4].try_into().unwrap())
}
fn get_u64(v: &[u8], off: usize) -> u64 {
    u64::from_be_bytes(v[off..off + 8].try_into().unwrap())
}
fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|&x| x == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).to_string()
}
fn idstr(b: &[u8]) -> String {
    let end = b.iter().position(|&x| x == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).trim().to_string()
}

pub fn build(h: &BuildHeader<'_>, gossip: &[Gossip]) -> Vec<u8> {
    let count = gossip.len().min(1024) as u16;
    let totlen = HEADER_LEN + count as usize * GOSSIP_LEN;
    let mut v = vec![0u8; totlen];
    v[0..4].copy_from_slice(b"RCmb");
    put_u32(&mut v, 4, totlen as u32);
    put_u16(&mut v, 8, 1);
    put_u16(&mut v, 10, h.port);
    put_u16(&mut v, 12, h.msg_type);
    put_u16(&mut v, 14, count);
    put_u64(&mut v, 16, h.current_epoch);
    put_u64(&mut v, 24, h.config_epoch);
    put_u64(&mut v, 32, h.offset);
    let sid = h.sender.as_bytes();
    let n = sid.len().min(NAME_LEN);
    v[40..40 + n].copy_from_slice(&sid[..n]);
    v[80..80 + SLOT_BYTES].copy_from_slice(h.slots);
    if let Some(m) = h.slaveof {
        let b = m.as_bytes();
        let n = b.len().min(NAME_LEN);
        v[2128..2128 + n].copy_from_slice(&b[..n]);
    }
    let ip = h.ip.as_bytes();
    let n = ip.len().min(45);
    v[2168..2168 + n].copy_from_slice(&ip[..n]);
    put_u16(&mut v, 2214, 0);
    put_u16(&mut v, 2246, 0);
    put_u16(&mut v, 2248, h.cport);
    put_u16(&mut v, 2250, h.flags);
    v[2252] = h.state;
    v[2253..2256].copy_from_slice(&h.mflags);
    for (i, g) in gossip.iter().take(count as usize).enumerate() {
        let off = HEADER_LEN + i * GOSSIP_LEN;
        let id = g.id.as_bytes();
        let n = id.len().min(NAME_LEN);
        v[off..off + n].copy_from_slice(&id[..n]);
        put_u32(&mut v, off + 40, g.ping_sent);
        put_u32(&mut v, off + 44, g.pong_received);
        let ip = g.ip.as_bytes();
        let n = ip.len().min(45);
        v[off + 48..off + 48 + n].copy_from_slice(&ip[..n]);
        put_u16(&mut v, off + 94, g.port);
        put_u16(&mut v, off + 96, g.cport);
        put_u16(&mut v, off + 98, g.flags);
    }
    v
}

pub fn build_fail(sender: &str, current_epoch: u64, config_epoch: u64, target: &str) -> Vec<u8> {
    let empty = [0u8; SLOT_BYTES];
    let h = BuildHeader {
        msg_type: TYPE_FAIL,
        sender,
        slots: &empty,
        slaveof: None,
        ip: "",
        port: 0,
        cport: 0,
        flags: NODE_MASTER,
        state: 0,
        current_epoch,
        config_epoch,
        offset: 0,
        mflags: [0; 3],
    };
    let mut v = build(&h, &[]);
    v.resize(HEADER_LEN + NAME_LEN, 0);
    let b = target.as_bytes();
    let n = b.len().min(NAME_LEN);
    v[HEADER_LEN..HEADER_LEN + n].copy_from_slice(&b[..n]);
    let len = v.len() as u32;
    put_u32(&mut v, 4, len);
    v
}

pub fn build_update(
    sender: &str,
    current_epoch: u64,
    config_epoch: u64,
    target: &str,
    target_epoch: u64,
    slots: &[u8; SLOT_BYTES],
) -> Vec<u8> {
    let empty = [0u8; SLOT_BYTES];
    let h = BuildHeader {
        msg_type: TYPE_UPDATE,
        sender,
        slots: &empty,
        slaveof: None,
        ip: "",
        port: 0,
        cport: 0,
        flags: NODE_MASTER,
        state: 0,
        current_epoch,
        config_epoch,
        offset: 0,
        mflags: [0; 3],
    };
    let mut v = build(&h, &[]);
    let data_len = 8 + NAME_LEN + SLOT_BYTES;
    v.resize(HEADER_LEN + data_len, 0);
    put_u64(&mut v, HEADER_LEN, target_epoch);
    let b = target.as_bytes();
    let n = b.len().min(NAME_LEN);
    v[HEADER_LEN + 8..HEADER_LEN + 8 + n].copy_from_slice(&b[..n]);
    v[HEADER_LEN + 8 + NAME_LEN..].copy_from_slice(slots);
    let len = v.len() as u32;
    put_u32(&mut v, 4, len);
    v
}

pub fn build_publish(
    sender: &str,
    current_epoch: u64,
    config_epoch: u64,
    msg_type: u16,
    channel: &[u8],
    message: &[u8],
) -> Vec<u8> {
    let empty = [0u8; SLOT_BYTES];
    let h = BuildHeader {
        msg_type,
        sender,
        slots: &empty,
        slaveof: None,
        ip: "",
        port: 0,
        cport: 0,
        flags: NODE_MASTER,
        state: 0,
        current_epoch,
        config_epoch,
        offset: 0,
        mflags: [0; 3],
    };
    let mut v = build(&h, &[]);
    let payload = 8 + channel.len() + message.len();
    v.resize(HEADER_LEN + payload, 0);
    put_u32(&mut v, HEADER_LEN, channel.len() as u32);
    put_u32(&mut v, HEADER_LEN + 4, message.len() as u32);
    v[HEADER_LEN + 8..HEADER_LEN + 8 + channel.len()].copy_from_slice(channel);
    v[HEADER_LEN + 8 + channel.len()..].copy_from_slice(message);
    let len = v.len() as u32;
    put_u32(&mut v, 4, len);
    v
}

pub fn build_auth(msg_type: u16, sender: &str, current_epoch: u64, config_epoch: u64) -> Vec<u8> {
    let empty = [0u8; SLOT_BYTES];
    let h = BuildHeader {
        msg_type,
        sender,
        slots: &empty,
        slaveof: None,
        ip: "",
        port: 0,
        cport: 0,
        flags: NODE_MASTER,
        state: 0,
        current_epoch,
        config_epoch,
        offset: 0,
        mflags: [0; 3],
    };
    build(&h, &[])
}

pub fn parse(buf: &[u8]) -> Result<Header, ()> {
    if buf.len() < HEADER_LEN || &buf[0..4] != b"RCmb" {
        return Err(());
    }
    let totlen = get_u32(buf, 4) as usize;
    if totlen < HEADER_LEN || totlen > buf.len() {
        return Err(());
    }
    if get_u16(buf, 8) != 1 {
        return Err(());
    }
    let slave = idstr(&buf[2128..2128 + NAME_LEN]);
    Ok(Header {
        port: get_u16(buf, 10),
        msg_type: get_u16(buf, 12),
        count: get_u16(buf, 14),
        current_epoch: get_u64(buf, 16),
        config_epoch: get_u64(buf, 24),
        sender: idstr(&buf[40..80]),
        slots: buf[80..80 + SLOT_BYTES].to_vec(),
        slaveof: if slave.is_empty() { None } else { Some(slave) },
        myip: cstr(&buf[2168..2214]),
        cport: get_u16(buf, 2248),
        flags: get_u16(buf, 2250),
    })
}

pub fn gossip(buf: &[u8], count: usize) -> Vec<Gossip> {
    let mut out = Vec::new();
    for i in 0..count.min(1024) {
        let off = HEADER_LEN + i * GOSSIP_LEN;
        if off + GOSSIP_LEN > buf.len() {
            break;
        }
        out.push(Gossip {
            id: idstr(&buf[off..off + NAME_LEN]),
            ping_sent: get_u32(buf, off + 40),
            pong_received: get_u32(buf, off + 44),
            ip: cstr(&buf[off + 48..off + 94]),
            port: get_u16(buf, off + 94),
            cport: get_u16(buf, off + 96),
            flags: get_u16(buf, off + 98),
        });
    }
    out
}

pub fn parse_fail(buf: &[u8]) -> Option<String> {
    if buf.len() < HEADER_LEN + NAME_LEN {
        return None;
    }
    Some(idstr(&buf[HEADER_LEN..HEADER_LEN + NAME_LEN]))
}

pub fn parse_update(buf: &[u8]) -> Option<(u64, String, Vec<u8>)> {
    if buf.len() < HEADER_LEN + 8 + NAME_LEN + SLOT_BYTES {
        return None;
    }
    Some((
        get_u64(buf, HEADER_LEN),
        idstr(&buf[HEADER_LEN + 8..HEADER_LEN + 8 + NAME_LEN]),
        buf[HEADER_LEN + 8 + NAME_LEN..HEADER_LEN + 8 + NAME_LEN + SLOT_BYTES].to_vec(),
    ))
}

pub fn parse_publish(buf: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    if buf.len() < HEADER_LEN + 8 {
        return None;
    }
    let cl = get_u32(buf, HEADER_LEN) as usize;
    let ml = get_u32(buf, HEADER_LEN + 4) as usize;
    let start = HEADER_LEN + 8;
    if start.checked_add(cl)?.checked_add(ml)? > buf.len() {
        return None;
    }
    Some((
        buf[start..start + cl].to_vec(),
        buf[start + cl..start + cl + ml].to_vec(),
    ))
}
