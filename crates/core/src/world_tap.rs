//! The hand-over from the capture thread to the world connection's own thread: the capture
//! thread only **copies** a packet of the game's world connection into a bounded queue, so the
//! world traffic cannot slow the chat. When the queue is full the world packet is dropped
//! (counted, never logged per packet); a chat packet never goes through here. Pure: the app
//! owns the thread and the table read.

use crate::game_clients::Endpoint;
use crate::ingame_send::CHAT_PORT;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, RwLock};

/// Packets the queue holds (a placeholder).
pub const QUEUE_PACKETS: usize = 1024;

/// What [`WorldTap::offer`] did with a packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offer {
    /// Not the world connection's traffic: left to the chat pipeline.
    NotWorld,
    /// Copied into the queue.
    Queued,
    /// The queue was full (or the reader is gone): dropped, counted.
    Dropped,
}

pub struct WorldTap {
    endpoints: RwLock<BTreeSet<Endpoint>>,
    queue: SyncSender<Vec<u8>>,
    dropped: AtomicU64,
}

/// A tap and the end the world thread reads from.
pub fn world_tap() -> (Arc<WorldTap>, Receiver<Vec<u8>>) {
    world_tap_sized(QUEUE_PACKETS)
}

fn world_tap_sized(size: usize) -> (Arc<WorldTap>, Receiver<Vec<u8>>) {
    let (queue, rx) = sync_channel(size);
    let tap = WorldTap {
        endpoints: RwLock::new(BTreeSet::new()),
        queue,
        dropped: AtomicU64::new(0),
    };
    (Arc::new(tap), rx)
}

/// The destination end of a server-to-client IPv4/TCP packet that carries data (or closes the
/// stream), and only when the source port is not the chat port. A glance at the headers:
/// nothing is parsed further.
fn destination(packet: &[u8]) -> Option<Endpoint> {
    let first = *packet.first()?;
    if first >> 4 != 4 {
        return None;
    }
    let ihl = usize::from(first & 0x0F) * 4;
    if ihl < 20 || packet.get(9) != Some(&6) {
        return None;
    }
    let tcp = packet.get(ihl..ihl + 20)?;
    let source_port = u16::from_be_bytes([tcp[0], tcp[1]]);
    if source_port == CHAT_PORT {
        return None;
    }
    let total = usize::from(u16::from_be_bytes([packet[2], packet[3]]));
    let header = usize::from(tcp[12] >> 4) * 4;
    let closes = tcp[13] & 0b101 != 0; // FIN or RST
    if total.min(packet.len()) <= ihl + header && !closes {
        return None; // an empty acknowledgement
    }
    Some(Endpoint {
        addr: packet[16..20].try_into().ok()?,
        port: u16::from_be_bytes([tcp[2], tcp[3]]),
    })
}

impl WorldTap {
    /// The game's world connections, as the table says now.
    pub fn set_endpoints(&self, endpoints: BTreeSet<Endpoint>) {
        *self.endpoints.write().unwrap_or_else(|e| e.into_inner()) = endpoints;
    }

    /// Copies the packet into the queue when it is the world connection's.
    pub fn offer(&self, packet: &[u8]) -> Offer {
        let Some(to) = destination(packet) else {
            return Offer::NotWorld;
        };
        let ours = self
            .endpoints
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&to);
        if !ours {
            return Offer::NotWorld;
        }
        match self.queue.try_send(packet.to_vec()) {
            Ok(()) => Offer::Queued,
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                Offer::Dropped
            }
        }
    }

    /// The packets dropped since the last call.
    pub fn take_dropped(&self) -> u64 {
        self.dropped.swap(0, Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::synth::{live_chat_frame, world_nest_frame};
    use crate::capture::{ChatPipeline, PipelineAction};
    use etherparse::PacketBuilder;
    use resonance_types::{Channel, ChatMessage};

    const CLIENT: [u8; 4] = [10, 0, 0, 2];

    fn ep(port: u16) -> Endpoint {
        Endpoint { addr: CLIENT, port }
    }

    fn packet(from: u16, to: u16, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        PacketBuilder::ipv4([172, 65, 0, 9], CLIENT, 64)
            .tcp(from, to, 1000, 0)
            .write(&mut out, payload)
            .unwrap();
        out
    }

    fn world(to: u16) -> Vec<u8> {
        packet(10056, to, &world_nest_frame(&[], false, 1))
    }

    fn tap_for(ports: &[u16], size: usize) -> (Arc<WorldTap>, Receiver<Vec<u8>>) {
        let (tap, rx) = world_tap_sized(size);
        tap.set_endpoints(ports.iter().map(|p| ep(*p)).collect());
        (tap, rx)
    }

    #[test]
    fn the_games_world_packet_is_copied_into_the_queue() {
        let (tap, rx) = tap_for(&[40001], 8);
        let p = world(40001);
        assert_eq!(tap.offer(&p), Offer::Queued);
        assert_eq!(rx.try_recv().unwrap(), p);
    }

    #[test]
    fn another_connection_and_the_chat_port_are_left_alone() {
        let (tap, rx) = tap_for(&[40001], 8);
        // Another program's connection (not in the set).
        assert_eq!(tap.offer(&world(40009)), Offer::NotWorld);
        // Port 5003 is never world, even to a connection in the set.
        assert_eq!(
            tap.offer(&packet(5003, 40001, b"chat bytes")),
            Offer::NotWorld
        );
        // Client to server, an empty acknowledgement, not IPv4, too short.
        assert_eq!(tap.offer(&packet(40001, 10056, b"x")), Offer::NotWorld);
        assert_eq!(tap.offer(&packet(10056, 40001, b"")), Offer::NotWorld);
        assert_eq!(tap.offer(&[0x60; 60]), Offer::NotWorld);
        assert_eq!(tap.offer(&[0x45, 0]), Offer::NotWorld);
        assert!(rx.try_recv().is_err());
        assert_eq!(tap.take_dropped(), 0);
    }

    #[test]
    fn a_closing_packet_without_data_still_reaches_the_reader() {
        let (tap, rx) = tap_for(&[40001], 8);
        let mut fin = Vec::new();
        PacketBuilder::ipv4([172, 65, 0, 9], CLIENT, 64)
            .tcp(10056, 40001, 1000, 0)
            .fin()
            .write(&mut fin, &[])
            .unwrap();
        assert_eq!(tap.offer(&fin), Offer::Queued);
        assert!(rx.try_recv().is_ok());
    }

    #[test]
    fn no_endpoint_means_nothing_is_taken() {
        let (tap, _rx) = tap_for(&[], 8);
        assert_eq!(tap.offer(&world(40001)), Offer::NotWorld);
    }

    #[test]
    fn a_full_queue_drops_world_packets_and_no_chat_line() {
        let (tap, rx) = tap_for(&[40001], QUEUE_PACKETS);
        let mut pipeline = ChatPipeline::new();
        let mut chat_lines = Vec::new();
        let mut pid = 0;
        let mut seq = 1000u32;
        let mut queued = 0;
        let extra = 100;
        for round in 0..QUEUE_PACKETS + extra {
            if tap.offer(&world(40001)) == Offer::Queued {
                queued += 1;
            }
            if round % 300 == 0 {
                let line = ChatMessage {
                    channel: Channel::World,
                    nickname: "Amber".into(),
                    uid: 77,
                    level: 5,
                    sequence_id: round as u64 + 1,
                    timestamp: 1_700_000_000,
                    message: format!("line {round}"),
                    ..Default::default()
                };
                let frame = live_chat_frame(&line);
                // The same packet goes to the tap first, as in the capture loop.
                let p = packet_seq(&frame, seq);
                assert_eq!(tap.offer(&p), Offer::NotWorld);
                let actions = pipeline.feed_network_packet(
                    &p,
                    |_| false,
                    || {
                        pid += 1;
                        pid
                    },
                    || {},
                );
                seq = seq.wrapping_add(frame.len() as u32);
                chat_lines.extend(actions.into_iter().filter_map(|a| match a {
                    PipelineAction::EmitNewMessage(m, _, _) => Some(m.message),
                    _ => None,
                }));
            }
        }
        assert_eq!(queued, QUEUE_PACKETS);
        assert_eq!(tap.take_dropped(), extra as u64);
        assert_eq!(tap.take_dropped(), 0);
        assert_eq!(chat_lines.len(), 4, "{chat_lines:?}");
        drop(rx);
    }

    fn packet_seq(payload: &[u8], seq: u32) -> Vec<u8> {
        let mut out = Vec::new();
        PacketBuilder::ipv4([172, 65, 0, 1], CLIENT, 64)
            .tcp(5003, 40000, seq, 0)
            .write(&mut out, payload)
            .unwrap();
        out
    }

    #[test]
    fn a_reader_that_is_gone_counts_as_dropped_not_as_a_crash() {
        let (tap, rx) = tap_for(&[40001], 8);
        drop(rx);
        assert_eq!(tap.offer(&world(40001)), Offer::Dropped);
        assert_eq!(tap.take_dropped(), 1);
    }
}
