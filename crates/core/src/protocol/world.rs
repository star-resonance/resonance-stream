//! The game's second (world) connection: what SRchat takes from it and what it drops.
//!
//! **Only a person's name, level and online state leave this module**, and only from the reply
//! to the game's `GetSocialData` call. Positions, fights, other players and every other frame
//! are dropped as soon as they are unpacked; nothing here logs, keeps or counts a name.
//!
//! Frames have the chat connection's outer shape: `[u32 length, header included][u16 type][body]`.
//! The server sends `0x0006` (plain) and `0x8006` (bit 15: one zstd block); the body is a `u32`
//! sequence number, then whole nested frames. A nested `0x0003` / `0x8003` is a Return: 12 header
//! bytes, then a root `0A <len> <message>` (zstd for `0x8003`). The reply to `GetSocialData`:
//! `{1: mask, 2: {1: ID, 3: {1: ID, 3: name, 6: level, 9: offline time in ms, 16: online time}}}`.
//! **Online is field 9 missing or 0.**
//!
//! Limits (placeholders): a frame is at most 1 MiB, an outer frame inflates to at most 8 MiB
//! in all, nesting is one level, and a stream whose first 64 KB hold no valid frame is ignored
//! until it closes.

use crate::protocol::compression::decompress_limited;
use crate::protocol::decoder::{field_end, read_varint, Fields, Value};
use etherparse::{NetHeaders, PacketHeaders, TransportHeader};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// A frame longer than this is not a frame.
pub const MAX_FRAME: usize = 1 << 20;
/// The most an outer frame may inflate to, nested frames together.
pub const MAX_INFLATED: usize = 8 << 20;
/// A stream with no valid frame in its first bytes this long is ignored until it closes.
pub const SYNC_WINDOW: usize = 64 * 1024;
/// A name longer than this is not a name.
const MAX_NAME: usize = 64;
/// A stream not seen for this long is forgotten.
const IDLE: Duration = Duration::from_secs(60);
const PRUNE_EVERY: Duration = Duration::from_secs(10);

const PREFIX: usize = 6;
const COMPRESSED: u16 = 0x8000;
const TYPE_KEEPALIVE: u16 = 0x0004;
const TYPE_NEST: u16 = 0x0006;
const TYPE_RETURN: u16 = 0x0003;
const RETURN_HEADER: usize = 12;
const ROOT_TAG: u8 = 0x0A;

/// What the world connection says about one person: the only thing kept from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Social {
    pub id: u64,
    pub name: String,
    pub level: Option<u32>,
    pub online: bool,
}

/// The `GetSocialData` reply in a Return's root, if it is one. Its two IDs must agree and it
/// must hold a plausible name; anything else is not a reply of this kind.
pub fn social_reply(root: &[u8]) -> Option<Social> {
    if root.first() != Some(&ROOT_TAG) {
        return None;
    }
    let (len, read) = read_varint(&root[1..]);
    if read == 0 {
        return None;
    }
    let start = 1 + read;
    let message = &root[start..field_end(start, len, root.len())];
    for field in Fields::new(message) {
        if let (2, Value::Bytes(person)) = (field.number(), field.value) {
            if let Some(social) = person_block(person) {
                return Some(social);
            }
        }
    }
    None
}

/// `{1: ID, 3: {1: ID, 3: name, 6: level, 9: offline time}}`.
fn person_block(block: &[u8]) -> Option<Social> {
    let mut id = 0;
    let mut data = None;
    for field in Fields::new(block) {
        match (field.number(), field.value) {
            (1, Value::Varint(v)) => id = v,
            (3, Value::Bytes(b)) => data = Some(b),
            _ => {}
        }
    }
    let (mut inner_id, mut name, mut level, mut offline) = (0, None, None, 0);
    for field in Fields::new(data?) {
        match (field.number(), field.value) {
            (1, Value::Varint(v)) => inner_id = v,
            (3, Value::Bytes(b)) => name = std::str::from_utf8(b).ok(),
            (6, Value::Varint(v)) => level = u32::try_from(v).ok(),
            (9, Value::Varint(v)) => offline = v,
            _ => {}
        }
    }
    let name = name.filter(|n| !n.is_empty() && n.len() <= MAX_NAME)?;
    (id != 0 && id == inner_id).then(|| Social {
        id,
        name: name.to_owned(),
        level,
        online: offline == 0,
    })
}

/// Whether `data` starts a frame the world connection has: a keepalive, or a nest.
fn valid_header(data: &[u8]) -> Option<usize> {
    let len = usize::try_from(u32::from_be_bytes(data.get(..4)?.try_into().ok()?)).ok()?;
    let ty = u16::from_be_bytes(data.get(4..PREFIX)?.try_into().ok()?);
    if !(PREFIX..=MAX_FRAME).contains(&len) {
        return None;
    }
    match ty & !COMPRESSED {
        TYPE_KEEPALIVE => (ty == TYPE_KEEPALIVE && len == PREFIX).then_some(len),
        TYPE_NEST => (len >= PREFIX + 4).then_some(len),
        _ => None,
    }
}

/// A length that could be a frame's.
fn sane_len(data: &[u8]) -> Option<usize> {
    let len = usize::try_from(u32::from_be_bytes(data.get(..4)?.try_into().ok()?)).ok()?;
    (PREFIX..=MAX_FRAME).contains(&len).then_some(len)
}

/// The first offset where a valid frame starts and the lengths after it chain to the end.
fn find_sync(data: &[u8]) -> Option<usize> {
    (0..data.len().saturating_sub(PREFIX - 1)).find(|&start| {
        let Some(first) = valid_header(&data[start..]) else {
            return false;
        };
        let mut at = start + first;
        while data.len() - at.min(data.len()) >= PREFIX {
            match sane_len(&data[at..]) {
                Some(len) => at += len,
                None => return false,
            }
        }
        true
    })
}

/// Unpacks an outer frame's body (what follows `[len][type]`) and hands every person it names
/// to `out`; all else is dropped here.
fn unpack(ty: u16, body: &[u8], out: &mut Vec<Social>) {
    let Some(region) = body.get(4..) else {
        return;
    };
    let inflated;
    let nested = if ty & COMPRESSED != 0 {
        match decompress_limited(region, MAX_INFLATED) {
            Some(bytes) => {
                inflated = bytes;
                &inflated[..]
            }
            None => return,
        }
    } else {
        region
    };
    let mut budget = MAX_INFLATED;
    let mut at = 0;
    while let Some(len) = sane_len(&nested[at..]) {
        if at + len > nested.len() {
            break;
        }
        let frame = &nested[at..at + len];
        at += len;
        let ty = u16::from_be_bytes([frame[4], frame[5]]);
        if ty & !COMPRESSED != TYPE_RETURN {
            continue; // including a nest in a nest: one level only
        }
        let Some(payload) = frame.get(PREFIX + RETURN_HEADER..) else {
            continue;
        };
        let packed;
        let root = if ty & COMPRESSED != 0 {
            match decompress_limited(payload, budget) {
                Some(bytes) => {
                    budget -= bytes.len();
                    packed = bytes;
                    &packed[..]
                }
                None => continue,
            }
        } else {
            payload
        };
        out.extend(social_reply(root));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sync {
    Looking,
    Synced,
    /// No valid frame in the first [`SYNC_WINDOW`] bytes: nothing more is read until it closes.
    Ignored,
}

/// One TCP stream's bytes, in order, cut into world frames.
#[derive(Debug)]
pub struct WorldStream {
    buf: Vec<u8>,
    sync: Sync,
    /// Bytes given while looking for the first valid frame.
    seen: usize,
    /// A valid frame has been seen: the stream is never ignored for noise after that.
    ever_synced: bool,
}

impl Default for WorldStream {
    fn default() -> Self {
        Self {
            buf: Vec::new(),
            sync: Sync::Looking,
            seen: 0,
            ever_synced: false,
        }
    }
}

impl WorldStream {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_ignored(&self) -> bool {
        self.sync == Sync::Ignored
    }

    /// Feeds the next in-order bytes; the people the complete frames name go to `out`.
    pub fn push(&mut self, segment: &[u8], out: &mut Vec<Social>) {
        if self.sync == Sync::Ignored {
            return;
        }
        self.buf.extend_from_slice(segment);
        loop {
            if self.sync == Sync::Looking {
                match find_sync(&self.buf) {
                    Some(start) => {
                        self.buf.drain(..start);
                        self.sync = Sync::Synced;
                        self.ever_synced = true;
                    }
                    None => {
                        self.seen += segment.len();
                        let keep = self.buf.len().min(PREFIX - 1);
                        self.buf.drain(..self.buf.len() - keep);
                        if !self.ever_synced && self.seen > SYNC_WINDOW {
                            self.sync = Sync::Ignored;
                            self.buf = Vec::new();
                        }
                        return;
                    }
                }
            }
            if self.buf.len() < PREFIX {
                return;
            }
            let Some(len) = valid_header(&self.buf) else {
                self.sync = Sync::Looking;
                self.seen = 0;
                self.buf.drain(..1);
                continue;
            };
            if self.buf.len() < len {
                return;
            }
            let ty = u16::from_be_bytes([self.buf[4], self.buf[5]]);
            if ty & !COMPRESSED == TYPE_NEST {
                unpack(ty, &self.buf[PREFIX..len], out);
            }
            self.buf.drain(..len);
        }
    }

    /// The stream is cut (a segment went missing): the partial frame is forgotten.
    pub fn reset(&mut self) {
        self.buf.clear();
        if self.sync == Sync::Synced {
            self.sync = Sync::Looking;
            self.seen = 0;
        }
    }
}

type StreamKey = [u8; 12];

struct Tracked {
    stream: WorldStream,
    next_seq: Option<u32>,
    last_seen: Instant,
}

/// Reads world packets: raw IPv4/TCP bytes in, people out. Retransmits are dropped, a gap costs
/// the broken frame, a closed stream is forgotten.
#[derive(Default)]
pub struct WorldReader {
    streams: HashMap<StreamKey, Tracked>,
    last_prune: Option<Instant>,
}

impl WorldReader {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn stream_count(&self) -> usize {
        self.streams.len()
    }

    pub fn feed(&mut self, packet: &[u8], now: Instant) -> Vec<Social> {
        let mut out = Vec::new();
        let Ok(headers) = PacketHeaders::from_ip_slice(packet) else {
            return out;
        };
        let (Some(NetHeaders::Ipv4(ip, _)), Some(TransportHeader::Tcp(tcp))) =
            (&headers.net, &headers.transport)
        else {
            return out;
        };
        let mut key: StreamKey = [0; 12];
        key[0..4].copy_from_slice(&ip.source);
        key[4..6].copy_from_slice(&tcp.source_port.to_be_bytes());
        key[6..10].copy_from_slice(&ip.destination);
        key[10..12].copy_from_slice(&tcp.destination_port.to_be_bytes());

        let last_prune = *self.last_prune.get_or_insert(now);
        if now.saturating_duration_since(last_prune) >= PRUNE_EVERY {
            self.streams
                .retain(|_, t| now.saturating_duration_since(t.last_seen) <= IDLE);
            self.last_prune = Some(now);
        }
        if tcp.fin || tcp.rst {
            self.streams.remove(&key);
            return out;
        }
        let payload = headers.payload.slice();
        if payload.is_empty() {
            return out;
        }
        let tracked = self.streams.entry(key).or_insert_with(|| Tracked {
            stream: WorldStream::new(),
            next_seq: None,
            last_seen: now,
        });
        tracked.last_seen = now;
        if tracked.stream.is_ignored() {
            return out;
        }
        let (mut start, mut payload) = (tcp.sequence_number, payload);
        if let Some(next) = tracked.next_seq {
            let ahead = start.wrapping_sub(next) as i32;
            if ahead < 0 {
                let seen = ahead.unsigned_abs() as usize;
                if seen >= payload.len() {
                    return out;
                }
                (start, payload) = (next, &payload[seen..]);
            } else if ahead > 0 {
                tracked.stream.reset();
            }
        }
        tracked.next_seq = Some(start.wrapping_add(payload.len() as u32));
        tracked.stream.push(payload, &mut out);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::synth::{
        social_reply_root, world_nest_frame, world_other_frame, world_return_frame, SynthSocial,
    };
    use etherparse::PacketBuilder;
    use ruzstd::encoding::{compress_to_vec, CompressionLevel};

    fn person(id: u64, name: &str, level: u64, offline_ms: Option<u64>) -> SynthSocial {
        SynthSocial {
            id,
            name: name.into(),
            level,
            offline_ms,
        }
    }

    fn reply(p: &SynthSocial, compressed: bool) -> Vec<u8> {
        world_return_frame(&social_reply_root(p, p.id), compressed)
    }

    fn social(id: u64, name: &str, level: u32, online: bool) -> Social {
        Social {
            id,
            name: name.into(),
            level: Some(level),
            online,
        }
    }

    fn read_all(bytes: &[u8]) -> Vec<Social> {
        let mut out = Vec::new();
        WorldStream::new().push(bytes, &mut out);
        out
    }

    #[test]
    fn a_reply_gives_name_level_and_the_online_state() {
        let offline = person(1001, "Amber", 60, Some(1_700_000_000_000));
        let online = person(1002, "Birch", 12, None);
        assert_eq!(
            social_reply(&social_reply_root(&offline, 1001)),
            Some(social(1001, "Amber", 60, false))
        );
        assert_eq!(
            social_reply(&social_reply_root(&online, 1002)),
            Some(social(1002, "Birch", 12, true))
        );
        // A field 9 of 0 is online too.
        let zero = person(1003, "Cedar", 7, Some(0));
        assert_eq!(
            social_reply(&social_reply_root(&zero, 1003)),
            Some(social(1003, "Cedar", 7, true))
        );
    }

    #[test]
    fn a_reply_whose_two_ids_differ_is_refused() {
        let p = person(1001, "Amber", 60, None);
        assert_eq!(social_reply(&social_reply_root(&p, 1002)), None);
        let zero = person(0, "Amber", 60, None);
        assert_eq!(social_reply(&social_reply_root(&zero, 0)), None);
    }

    #[test]
    fn a_reply_without_a_plausible_name_is_refused() {
        for name in ["", &"x".repeat(MAX_NAME + 1)] {
            let p = person(1001, name, 60, None);
            assert_eq!(social_reply(&social_reply_root(&p, 1001)), None, "{name:?}");
        }
        // Not UTF-8.
        let mut root = social_reply_root(&person(1001, "Amber", 60, None), 1001);
        let at = root.windows(5).position(|w| w == b"Amber").unwrap();
        root[at] = 0xFF;
        assert_eq!(social_reply(&root), None);
    }

    #[test]
    fn a_root_that_is_not_a_reply_gives_nobody() {
        assert_eq!(social_reply(b""), None);
        assert_eq!(social_reply(&[0x0A, 0x00]), None);
        assert_eq!(social_reply(&[0x0A, 0x02, 0x08, 0x05]), None);
        assert_eq!(social_reply(b"not a root at all"), None);
    }

    #[test]
    fn plain_and_packed_frames_both_give_their_people() {
        let a = person(1001, "Amber", 60, None);
        let b = person(1002, "Birch", 12, Some(5));
        for outer_packed in [false, true] {
            for inner_packed in [false, true] {
                let nest = world_nest_frame(
                    &[reply(&a, inner_packed), reply(&b, inner_packed)],
                    outer_packed,
                    1,
                );
                assert_eq!(
                    read_all(&nest),
                    [
                        social(1001, "Amber", 60, true),
                        social(1002, "Birch", 12, false)
                    ],
                    "outer {outer_packed}, inner {inner_packed}"
                );
            }
        }
    }

    #[test]
    fn everything_but_a_reply_is_dropped() {
        let a = person(1001, "Amber", 60, None);
        let inner_nest = world_nest_frame(&[reply(&person(1009, "Fir", 3, None), false)], false, 9);
        let nest = world_nest_frame(
            &[
                world_other_frame(b"positions and fights"),
                reply(&a, false),
                inner_nest, // one level of nesting only
                world_return_frame(&[0x0A, 0x02, 0x08, 0x05], false),
            ],
            false,
            2,
        );
        assert_eq!(read_all(&nest), [social(1001, "Amber", 60, true)]);
    }

    #[test]
    fn a_stream_cut_anywhere_gives_the_same_people() {
        let frames: Vec<Vec<u8>> = (0..4u64)
            .map(|n| {
                let p = person(1000 + n, &format!("Name{n}"), 10 + n, None);
                world_nest_frame(&[reply(&p, n % 2 == 0)], n % 2 == 1, n as u32)
            })
            .collect();
        let whole: Vec<u8> = frames.concat();
        let want = read_all(&whole);
        assert_eq!(want.len(), 4);
        for cut in 1..whole.len() {
            let mut got = Vec::new();
            let mut stream = WorldStream::new();
            stream.push(&whole[..cut], &mut got);
            stream.push(&whole[cut..], &mut got);
            assert_eq!(got, want, "cut at {cut}");
        }
        let mut got = Vec::new();
        let mut stream = WorldStream::new();
        for byte in &whole {
            stream.push(std::slice::from_ref(byte), &mut got);
        }
        assert_eq!(got, want);
    }

    #[test]
    fn a_stream_joined_in_the_middle_finds_the_next_frame() {
        let first = world_nest_frame(&[reply(&person(1001, "Amber", 60, None), false)], false, 1);
        let second = world_nest_frame(&[reply(&person(1002, "Birch", 12, None), false)], false, 2);
        let third = world_nest_frame(&[reply(&person(1003, "Cedar", 7, None), false)], false, 3);
        let mut bytes = first[9..].to_vec(); // the tail of a frame we never saw the start of
        bytes.extend(&second);
        bytes.extend(&third);
        let got = read_all(&bytes);
        assert_eq!(got.last(), Some(&social(1003, "Cedar", 7, true)));
        assert!(!got.iter().any(|s| s.id == 1001));
    }

    #[test]
    fn a_gap_costs_the_broken_frame_only() {
        let lost = world_nest_frame(&[reply(&person(1001, "Amber", 60, None), false)], false, 1);
        let next = world_nest_frame(&[reply(&person(1002, "Birch", 12, None), false)], false, 2);
        let after = world_nest_frame(&[reply(&person(1003, "Cedar", 7, None), false)], false, 3);
        let mut reader = WorldReader::new();
        let now = Instant::now();
        assert!(reader
            .feed(&packet(&lost[..10], 1000, 10056), now)
            .is_empty());
        // The rest of `lost` never arrives.
        let seq = 1000 + lost.len() as u32;
        let got = reader.feed(&packet(&next, seq, 10056), now);
        let got2 = reader.feed(&packet(&after, seq + next.len() as u32, 10056), now);
        assert!(!got.iter().any(|s| s.id == 1001));
        assert!(got.iter().chain(&got2).any(|s| s.id == 1003));
    }

    /// A TCP segment from the server (port `from`) to a client.
    fn packet(payload: &[u8], seq: u32, from: u16) -> Vec<u8> {
        let mut out = Vec::new();
        PacketBuilder::ipv4([172, 65, 0, 9], [10, 0, 0, 2], 64)
            .tcp(from, 40001, seq, 0)
            .write(&mut out, payload)
            .unwrap();
        out
    }

    #[test]
    fn a_retransmitted_segment_is_read_once() {
        let nest = world_nest_frame(&[reply(&person(1001, "Amber", 60, None), false)], false, 1);
        let mut reader = WorldReader::new();
        let now = Instant::now();
        assert_eq!(reader.feed(&packet(&nest, 500, 10056), now).len(), 1);
        assert!(reader.feed(&packet(&nest, 500, 10056), now).is_empty());
    }

    #[test]
    fn a_closed_stream_is_forgotten() {
        let nest = world_nest_frame(&[reply(&person(1001, "Amber", 60, None), false)], false, 1);
        let mut reader = WorldReader::new();
        let now = Instant::now();
        reader.feed(&packet(&nest, 500, 10056), now);
        assert_eq!(reader.stream_count(), 1);
        let mut fin = Vec::new();
        PacketBuilder::ipv4([172, 65, 0, 9], [10, 0, 0, 2], 64)
            .tcp(10056, 40001, 500 + nest.len() as u32, 0)
            .fin()
            .write(&mut fin, &[])
            .unwrap();
        reader.feed(&fin, now);
        assert_eq!(reader.stream_count(), 0);
    }

    /// Bytes from a small linear generator: the same every run.
    fn noise(len: usize) -> Vec<u8> {
        let mut x = 0x2545_F491_4F6C_DD1Du64;
        (0..len)
            .map(|_| {
                x = x
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                (x >> 33) as u8
            })
            .collect()
    }

    #[test]
    fn random_bytes_give_nobody_and_a_stream_without_a_frame_is_ignored() {
        let mut stream = WorldStream::new();
        let mut got = Vec::new();
        for chunk in noise(SYNC_WINDOW + 4096).chunks(1000) {
            stream.push(chunk, &mut got);
        }
        assert!(got.is_empty());
        assert!(stream.is_ignored());
        // Even a good frame is not read once the stream is ignored.
        let nest = world_nest_frame(&[reply(&person(1001, "Amber", 60, None), false)], false, 1);
        stream.push(&nest, &mut got);
        assert!(got.is_empty());
    }

    #[test]
    fn a_stream_that_starts_well_is_not_ignored_by_later_noise() {
        let mut stream = WorldStream::new();
        let mut got = Vec::new();
        let nest = world_nest_frame(&[reply(&person(1001, "Amber", 60, None), false)], false, 1);
        stream.push(&nest, &mut got);
        for chunk in noise(SYNC_WINDOW * 2).chunks(1000) {
            stream.push(chunk, &mut got);
        }
        assert!(!stream.is_ignored());
        assert_eq!(got.len(), 1);
    }

    #[test]
    fn a_frame_that_inflates_past_the_limit_is_dropped() {
        let bomb = compress_to_vec(&vec![0u8; MAX_INFLATED + 1][..], CompressionLevel::Fastest);
        let mut frame = vec![0u8; 4];
        frame.extend(0x8006u16.to_be_bytes());
        frame.extend(1u32.to_be_bytes());
        frame.extend(bomb);
        let len = frame.len() as u32;
        frame[..4].copy_from_slice(&len.to_be_bytes());
        let good = world_nest_frame(&[reply(&person(1001, "Amber", 60, None), false)], false, 2);
        let got = read_all(&[frame, good].concat());
        assert_eq!(got, [social(1001, "Amber", 60, true)]);
    }

    #[test]
    fn a_frame_longer_than_the_limit_is_not_a_frame() {
        let mut frame = ((MAX_FRAME + 1) as u32).to_be_bytes().to_vec();
        frame.extend(0x0006u16.to_be_bytes());
        frame.extend(vec![0u8; 100]);
        assert_eq!(valid_header(&frame), None);
        assert!(read_all(&frame).is_empty());
    }

    #[test]
    fn keepalives_between_frames_are_fine() {
        let nest = world_nest_frame(&[reply(&person(1001, "Amber", 60, None), false)], false, 1);
        let keepalive = vec![0, 0, 0, 6, 0, 4];
        let got = read_all(&[keepalive.clone(), nest, keepalive].concat());
        assert_eq!(got.len(), 1);
    }

    /// A synthetic 1 MB/s for 10 s through the tap and the reader takes under 5 % of one core:
    /// under 0.5 s of work for the 10 MB. Only a release build is held to it.
    #[test]
    fn ten_seconds_of_one_megabyte_a_second_costs_under_five_percent_of_a_core() {
        use crate::game_clients::Endpoint;
        use crate::world_tap::{world_tap, Offer};
        let mut stream = Vec::new();
        let mut n = 0u64;
        while stream.len() < 10 * 1_000_000 {
            let filler = world_other_frame(&noise(1500));
            let ask = reply(&person(1000 + n % 40, "Amber", 60, None), true);
            stream.extend(world_nest_frame(&[filler, ask], n % 2 == 0, n as u32));
            n += 1;
        }
        let packets: Vec<Vec<u8>> = stream
            .chunks(1400)
            .enumerate()
            .map(|(i, c)| packet(c, 1000 + (i * 1400) as u32, 10056))
            .collect();
        let (tap, rx) = world_tap();
        tap.set_endpoints(
            [Endpoint {
                addr: [10, 0, 0, 2],
                port: 40001,
            }]
            .into(),
        );
        let mut reader = WorldReader::new();
        let now = Instant::now();
        let started = Instant::now();
        let mut people = 0;
        for p in &packets {
            assert_eq!(tap.offer(p), Offer::Queued);
            while let Ok(p) = rx.try_recv() {
                people += reader.feed(&p, now).len();
            }
        }
        let took = started.elapsed();
        assert_eq!(people as u64, n);
        eprintln!("10 MB through the tap and the reader: {took:?}");
        if !cfg!(debug_assertions) {
            assert!(took < Duration::from_millis(500), "{took:?}");
        }
    }
}
