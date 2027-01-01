//! Finding phones that announce their transfer page in the local network by mDNS.
//!
//! The question goes out on every IPv4 interface with a private address and asks for an answer to
//! this program alone. It is repeated while the page that shows the phones is open.

use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket},
    os::windows::io::AsRawSocket,
    time::{Duration, Instant},
};

use windows::Win32::{
    NetworkManagement::IpHelper::{
        GetIpAddrTable, MIB_IPADDR_DELETED, MIB_IPADDR_DISCONNECTED, MIB_IPADDRROW_XP, MIB_IPADDRTABLE,
    },
    Networking::WinSock::{IP_MULTICAST_IF, IPPROTO_IP, SOCKET, setsockopt},
};

use super::address::is_local;
use crate::prelude::*;

/// The phones that answer now. Sent when it changes.
pub static PHONES: Topic<Vec<Phone>> = Topic::new();

const SERVICE: &str = "_amr-transfer._tcp.local";
const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
const PORT: u16 = 5353;
const ROUND: Duration = Duration::from_secs(3);
/// A phone that was silent this long has closed its page.
const PATIENCE: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Phone {
    pub name: String,
    pub address: SocketAddr,
}

/// Looks for phones until it is dropped.
#[must_use = "the search ends when this is dropped"]
pub struct Search(CancelToken);

impl Drop for Search {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

pub fn search() -> Search {
    let cancel = CancelToken::new();
    let stop = cancel.clone();
    task::detach("phones", move || look(&stop));
    Search(cancel)
}

fn look(stop: &CancelToken) {
    let mut known = Known::default();
    while !stop.is_canceled() {
        ask(&mut |phones| known.heard(phones), stop);
        known.forget_silent();
    }
}

#[derive(Default)]
struct Known {
    phones: HashMap<SocketAddr, (String, Instant)>,
    shown: Vec<Phone>,
}

impl Known {
    fn heard(&mut self, phones: Vec<Phone>) {
        let now = Instant::now();
        self.phones.extend(phones.into_iter().map(|phone| (phone.address, (phone.name, now))));
        self.tell();
    }

    fn forget_silent(&mut self) {
        self.phones.retain(|_, (_, heard)| heard.elapsed() < PATIENCE);
        self.tell();
    }

    fn tell(&mut self) {
        let phones = self.phones.iter().map(|(address, (name, _))| Phone { name: name.clone(), address: *address });
        let mut phones: Vec<_> = phones.collect();
        phones.sort_by(|left, right| (&left.name, left.address).cmp(&(&right.name, right.address)));
        if phones != self.shown {
            self.shown.clone_from(&phones);
            PHONES.emit(phones);
        }
    }
}

/// Asks once everywhere and listens for a round.
fn ask(found: &mut dyn FnMut(Vec<Phone>), stop: &CancelToken) {
    let query = question();
    // A network can come up while the page is open, so they are looked for each time.
    let sockets: Vec<UdpSocket> = interfaces().into_iter().filter_map(|own| open(own, &query)).collect();
    let started = Instant::now();
    let mut packet = [0; 9000];
    while started.elapsed() < ROUND && stop.sleep(Duration::from_millis(50)) {
        for socket in &sockets {
            while let Ok((length, from)) = socket.recv_from(&mut packet) {
                let IpAddr::V4(from) = from.ip() else { continue };
                let phones = answers(&packet[..length], from);
                if !phones.is_empty() {
                    found(phones);
                }
            }
        }
    }
}

/// The addresses of this computer in networks a phone can be in.
fn interfaces() -> Vec<Ipv4Addr> {
    let mut size = 0;
    // SAFETY: without a table only the size it needs is written.
    unsafe { GetIpAddrTable(None, &mut size, false) };
    // The table wants the alignment of its numbers.
    let mut table = vec![0u32; (size as usize).div_ceil(4) + 64];
    size = (table.len() * 4) as u32;
    // SAFETY: the table has the size it is said to have.
    if unsafe { GetIpAddrTable(Some(table.as_mut_ptr().cast::<MIB_IPADDRTABLE>()), &mut size, false) } != 0 {
        return Vec::new();
    }
    let most = (table.len() - 1) * 4 / size_of::<MIB_IPADDRROW_XP>();
    let count = (table[0] as usize).min(most);
    // SAFETY: the rows follow the number of them, and only those that fit are read.
    let rows = unsafe { std::slice::from_raw_parts(table.as_ptr().add(1).cast::<MIB_IPADDRROW_XP>(), count) };
    let gone = MIB_IPADDR_DISCONNECTED | MIB_IPADDR_DELETED;
    let up = rows.iter().filter(|row| u32::from(row.wType) & gone == 0);
    let addresses = up.map(|row| Ipv4Addr::from(row.dwAddr.to_ne_bytes()));
    addresses.filter(|address| is_local((*address).into()) && !address.is_loopback()).collect()
}

/// A socket on one interface that has sent the question.
fn open(own: Ipv4Addr, query: &[u8]) -> Option<UdpSocket> {
    let socket = UdpSocket::bind((own, 0)).ok()?;
    socket.set_nonblocking(true).ok()?;
    // SAFETY: the socket is open, and the option takes the address in network order.
    unsafe { setsockopt(SOCKET(socket.as_raw_socket() as usize), IPPROTO_IP.0, IP_MULTICAST_IF, Some(&own.octets())) };
    socket.send_to(query, (GROUP, PORT)).ok()?;
    Some(socket)
}

/// "Who offers the transfer?", to be answered directly.
fn question() -> Vec<u8> {
    let mut packet = vec![0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in SERVICE.split('.') {
        packet.push(label.len() as u8);
        packet.extend(label.bytes());
    }
    packet.push(0);
    packet.extend([0, POINTER as u8, 0x80, 1]);
    packet
}

const ADDRESS: u16 = 1;
const POINTER: u16 = 12;
const PLACE: u16 = 33;

/// Reads a packet from its start. Every read fails at its end instead of beyond it.
struct Reader<'a> {
    packet: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, count: usize) -> Option<&[u8]> {
        let bytes = self.packet.get(self.at..self.at.checked_add(count)?)?;
        self.at += count;
        Some(bytes)
    }

    fn number(&mut self) -> Option<u16> {
        self.take(2).map(|bytes| u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    fn long(&mut self) -> Option<u32> {
        Some(u32::from(self.number()?) << 16 | u32::from(self.number()?))
    }

    /// The labels of a name. The rest of one can be elsewhere in the packet; it only ever leads
    /// back, so a name ends.
    fn name(&mut self) -> Option<Vec<String>> {
        let mut labels = Vec::new();
        let mut at = self.at;
        let mut end = None;
        let mut limit = at;
        loop {
            let length = usize::from(*self.packet.get(at)?);
            match length {
                0 => {
                    self.at = end.unwrap_or(at + 1);
                    return Some(labels);
                }
                1..=63 => {
                    let label = self.packet.get(at + 1..at + 1 + length)?;
                    labels.push(String::from_utf8_lossy(label).into_owned());
                    at += 1 + length;
                }
                0xc0.. => {
                    let to = (length & 0x3f) << 8 | usize::from(*self.packet.get(at + 1)?);
                    end = end.or(Some(at + 2));
                    if to >= limit {
                        return None;
                    }
                    (at, limit) = (to, to);
                }
                _ => return None,
            }
        }
    }
}

fn same(left: &[String], right: &[String]) -> bool {
    left.len() == right.len() && left.iter().zip(right).all(|(left, right)| left.eq_ignore_ascii_case(right))
}

/// The phones a packet names. What is no answer about the transfer gives none.
fn answers(packet: &[u8], from: Ipv4Addr) -> Vec<Phone> {
    #[derive(Default)]
    struct Told {
        names: Vec<Vec<String>>,
        places: Vec<(Vec<String>, u16, Vec<String>)>,
        addresses: Vec<(Vec<String>, Ipv4Addr)>,
    }
    fn read(packet: &[u8], told: &mut Told) -> Option<()> {
        let service: Vec<String> = SERVICE.split('.').map(str::to_owned).collect();
        let mut reader = Reader { packet, at: 2 };
        // Only answers without an error count.
        if reader.number()? & 0x800f != 0x8000 {
            return None;
        }
        let questions = reader.number()?;
        let records = [reader.number()?, reader.number()?, reader.number()?];
        for _ in 0..questions {
            reader.name()?;
            reader.take(4)?;
        }
        for _ in 0..records.into_iter().map(u32::from).sum::<u32>() {
            let owner = reader.name()?;
            let (kind, _class, lasts, length) = (reader.number()?, reader.number()?, reader.long()?, reader.number()?);
            let start = reader.at;
            reader.take(length.into())?;
            // One that lasts no time takes back what was said before.
            if lasts == 0 {
                continue;
            }
            let mut data = Reader { packet: &packet[..reader.at], at: start };
            match kind {
                POINTER if same(&owner, &service) => told.names.push(data.name()?),
                PLACE => {
                    data.take(4)?;
                    let port = data.number()?;
                    told.places.push((owner, port, data.name()?));
                }
                ADDRESS if length == 4 => {
                    let bytes: [u8; 4] = data.take(4)?.try_into().ok()?;
                    told.addresses.push((owner, bytes.into()));
                }
                _ => {}
            }
        }
        Some(())
    }
    let mut told = Told::default();
    // What was read before a packet turned out to be cut still counts.
    let _ = read(packet, &mut told);
    let phone = |name: &Vec<String>| {
        let (_, port, host) = told.places.iter().find(|(owner, port, _)| same(owner, name) && *port != 0)?;
        let own: Vec<_> = told.addresses.iter().filter(|(owner, _)| same(owner, host)).map(|(_, own)| *own).collect();
        // The sender is reachable for sure, unless a router passed the answer on.
        let direct = own.is_empty() || own.contains(&from);
        let address = if direct { from } else { own.into_iter().find(|own| is_local((*own).into()))? };
        if !is_local(address.into()) {
            return None;
        }
        let label = name.first()?;
        let shown = label.strip_prefix("AMR ").unwrap_or(label).trim();
        let shown = if shown.is_empty() { "AMR" } else { shown };
        Some(Phone { name: shown.chars().take(60).collect(), address: (address, *port).into() })
    };
    let mut phones: Vec<Phone> = told.names.iter().filter_map(phone).collect();
    phones.dedup();
    phones
}

#[cfg(test)]
mod tests {
    use super::*;

    const FROM: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 5);

    fn label(text: &str) -> Vec<u8> {
        [&[text.len() as u8], text.as_bytes()].concat()
    }

    /// An answer as a phone sends it: names are written once and pointed to afterwards.
    fn packet(own: Ipv4Addr, port: u16, lasts: u32) -> Vec<u8> {
        let mut packet = vec![0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 2];
        let service = packet.len();
        packet.extend([label("_amr-transfer"), label("_tcp"), label("local"), vec![0]].concat());
        let local = service + 14 + 5;
        let point = |to: usize| (0xc000 | to as u16).to_be_bytes();
        let head = |kind: u16, length: usize| {
            [&kind.to_be_bytes()[..], &[0x80, 1], &lasts.to_be_bytes(), &(length as u16).to_be_bytes()].concat()
        };
        let instance = [label("AMR 小米 13"), point(service).to_vec()].concat();
        packet.extend(head(POINTER, instance.len()));
        let name = packet.len();
        packet.extend(instance);
        let host = [label("Android"), point(local).to_vec()].concat();
        packet.extend(point(name));
        packet.extend(head(PLACE, 6 + host.len()));
        packet.extend([0, 0, 0, 0]);
        packet.extend(port.to_be_bytes());
        let host_at = packet.len();
        packet.extend(host);
        packet.extend(point(host_at));
        packet.extend(head(ADDRESS, 4));
        packet.extend(own.octets());
        packet
    }

    #[test]
    fn an_answer_names_the_phone_and_where_it_listens() {
        let found = answers(&packet(FROM, 38311, 120), FROM);
        assert_eq!(found, [Phone { name: "小米 13".into(), address: "192.168.1.5:38311".parse().unwrap() }]);
        // Passed on by a router the address in the answer counts, but only one of this network.
        let own = Ipv4Addr::new(10, 0, 0, 8);
        assert_eq!(answers(&packet(own, 40001, 120), FROM)[0].address, "10.0.0.8:40001".parse().unwrap());
        assert!(answers(&packet(Ipv4Addr::new(8, 8, 8, 8), 38311, 120), FROM).is_empty());
        assert!(answers(&packet(FROM, 38311, 0), FROM).is_empty(), "the page was closed");
        assert!(answers(&question(), FROM).is_empty(), "a question of somebody else");
    }

    #[test]
    fn garbage_ends_without_an_answer() {
        let whole = packet(FROM, 38311, 120);
        for length in 0..whole.len() {
            answers(&whole[..length], FROM);
        }
        for at in 0..whole.len() {
            for value in [0, 0x3f, 0xc0, 0xff] {
                let mut changed = whole.clone();
                changed[at] = value;
                answers(&changed, FROM);
            }
        }
        // A name that points to itself.
        let mut looped = vec![0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0xc0, 12];
        looped.extend([0, 12, 0, 1, 0, 0, 0, 120, 0, 0]);
        assert!(answers(&looped, FROM).is_empty());
    }
}
