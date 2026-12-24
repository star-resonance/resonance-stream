//! Which game client is which character: a roster that maps each connection's own uid (read from
//! its world-state frames) to a nickname (read from chat lines), and the display names the
//! `game_clients` command answers. Pure: no clock inside (callers pass `now`), no OS calls.
//!
//! A name is built only from the nickname and [`UNKNOWN_NAME`]: a pid, an address, a port or an
//! executable name is never part of it (DS-0007).

use crate::protocol::own_player::OwnPlayer;
use resonance_types::ipc::GameClient;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::time::{Duration, Instant};

/// Shown while a client's character is not known.
pub const UNKNOWN_NAME: &str = "이름 확인 중";
/// Most uid -> nickname entries kept; the oldest go first.
pub const NAME_CAP: usize = 2048;
/// A connection not seen for this long is forgotten (the TCP table join ignores dead ones anyway).
pub const CLIENT_IDLE_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// A connection's local end (the game client's side), IPv4.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Endpoint {
    pub addr: [u8; 4],
    pub port: u16,
}

/// One connection and its character's nickname, when known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientFact {
    pub local: Endpoint,
    pub nickname: Option<String>,
    /// The character's ID, once the connection's own record has been seen.
    pub uid: Option<u64>,
}

struct Conn {
    own_uid: Option<u64>,
    /// The last own-player record this connection reported (uid and guild).
    player: Option<OwnPlayer>,
    nickname: Option<String>,
    last_seen: Instant,
}

#[derive(Default)]
pub struct Roster {
    names: HashMap<u64, String>,
    order: VecDeque<u64>,
    conns: BTreeMap<Endpoint, Conn>,
    /// Connections dropped (idle or closed) and not yet reported through `take_gone`.
    gone: Vec<Endpoint>,
    dirty: bool,
    last: Vec<ClientFact>,
}

impl Roster {
    pub fn new() -> Self {
        Self::default()
    }

    fn conn(&mut self, local: Endpoint, now: Instant) -> &mut Conn {
        let dirty = &mut self.dirty;
        let conn = self.conns.entry(local).or_insert_with(|| {
            *dirty = true;
            Conn {
                own_uid: None,
                player: None,
                nickname: None,
                last_seen: now,
            }
        });
        conn.last_seen = now;
        conn
    }

    /// A packet of this connection was seen.
    pub fn see_connection(&mut self, local: Endpoint, now: Instant) {
        self.conn(local, now);
    }

    /// The connection's own player is `uid`; its nickname is whatever `names` holds for it.
    pub fn own_uid(&mut self, local: Endpoint, uid: u64, now: Instant) {
        let name = self.names.get(&uid).cloned();
        let conn = self.conn(local, now);
        if conn.own_uid != Some(uid) {
            conn.own_uid = Some(uid);
            conn.nickname = name;
            self.dirty = true;
        }
    }

    /// The character ID this connection plays, once its own record has been seen.
    pub fn own_uid_of(&self, local: Endpoint) -> Option<u64> {
        self.conns.get(&local)?.own_uid
    }

    /// The connection's own-player record (uid and guild). `true` when it is new or differs from
    /// the connection's last one; each connection keeps its own, so interleaved clients never
    /// overwrite each other.
    pub fn own_record(&mut self, local: Endpoint, player: OwnPlayer, now: Instant) -> bool {
        self.own_uid(local, player.uid, now);
        let conn = self.conn(local, now);
        let changed = conn.player != Some(player);
        conn.player = Some(player);
        changed
    }

    /// Drops the connections idle for [`CLIENT_IDLE_TIMEOUT`]; `take_gone` names them.
    pub fn expire(&mut self, now: Instant) {
        let gone = &mut self.gone;
        let before = self.conns.len();
        self.conns.retain(|local, c| {
            let keep = now.saturating_duration_since(c.last_seen) < CLIENT_IDLE_TIMEOUT;
            if !keep {
                gone.push(*local);
            }
            keep
        });
        if self.conns.len() != before {
            self.dirty = true;
        }
    }

    /// The connection was closed (FIN or RST): drops it; `take_gone` names it.
    pub fn forget(&mut self, local: Endpoint) {
        if self.conns.remove(&local).is_some() {
            self.gone.push(local);
            self.dirty = true;
        }
    }

    /// The connections dropped since the last call, in the order they went.
    pub fn take_gone(&mut self) -> Vec<Endpoint> {
        std::mem::take(&mut self.gone)
    }

    /// A chat line from `uid` named `nickname` (`uid == 0` and blank names carry nothing).
    pub fn see_line(&mut self, uid: u64, nickname: &str) {
        let nickname = nickname.trim();
        if uid == 0 || nickname.is_empty() {
            return;
        }
        if self.names.insert(uid, nickname.to_string()).is_none() {
            self.order.push_back(uid);
            if self.order.len() > NAME_CAP {
                if let Some(old) = self.order.pop_front() {
                    self.names.remove(&old);
                }
            }
        }
        for conn in self.conns.values_mut() {
            if conn.own_uid == Some(uid) && conn.nickname.as_deref() != Some(nickname) {
                conn.nickname = Some(nickname.to_string());
                self.dirty = true;
            }
        }
    }

    /// The snapshot (sorted by endpoint) if it differs from the last one returned; connections
    /// idle for [`CLIENT_IDLE_TIMEOUT`] are dropped first.
    pub fn take_changed(&mut self, now: Instant) -> Option<Vec<ClientFact>> {
        self.expire(now);
        if !self.dirty {
            return None;
        }
        self.dirty = false;
        let snapshot: Vec<ClientFact> = self
            .conns
            .iter()
            .map(|(local, c)| ClientFact {
                local: *local,
                nickname: c.nickname.clone(),
                uid: c.own_uid,
            })
            .collect();
        if snapshot == self.last {
            return None;
        }
        self.last = snapshot.clone();
        Some(snapshot)
    }
}

/// A TCP table row's `dwLocalAddr` (network-order bytes in a little-endian `u32`) and
/// `dwLocalPort`.
pub fn row_endpoint(raw_addr: u32, raw_port: u32) -> Endpoint {
    Endpoint {
        addr: raw_addr.to_le_bytes(),
        port: crate::ingame_send::remote_port(raw_port),
    }
}

/// `MIB_TCP_STATE_ESTAB`.
pub fn is_established(state: u32) -> bool {
    state == 5
}

/// Known nicknames (in pid order) with an ordinal where one occurs 2 or more times:
/// "Aria (1)", "Aria (2)". The match is exact and case-sensitive; a unique nickname is unchanged.
pub fn number_duplicates(names: &[String]) -> Vec<String> {
    let mut seen: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for n in names {
        *seen.entry(n.as_str()).or_default() += 1;
    }
    let mut next: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    names
        .iter()
        .map(|n| {
            if seen[n.as_str()] > 1 {
                let k = next.entry(n.as_str()).or_default();
                *k += 1;
                format!("{n} ({k})")
            } else {
                n.clone()
            }
        })
        .collect()
}

/// The game process that plays character `own_uid`: the one pid owning a connection whose fact
/// carries that ID. `None` when no game plays it, its character is not known yet, or more than
/// one game does; there is no fallback to "the only game running".
pub fn pid_of_character(
    pids: &[u32],
    rows: &[(u32, Endpoint)],
    facts: &[ClientFact],
    own_uid: u64,
) -> Option<u32> {
    let mut found: Option<u32> = None;
    for pid in pids {
        let plays = rows
            .iter()
            .filter(|(owner, _)| owner == pid)
            .any(|(_, end)| {
                facts
                    .iter()
                    .any(|f| f.local == *end && f.uid == Some(own_uid))
            });
        if plays {
            match found {
                Some(other) if other != *pid => return None,
                _ => found = Some(*pid),
            }
        }
    }
    found
}

/// The clients `pids` with their display names: a pid's nickname is the first one a fact gives
/// for one of its `rows` (owner pid, local end); equal nicknames read "Name (1)", "Name (2)" in pid
/// order (see [`number_duplicates`]). Unknown is [`UNKNOWN_NAME`], numbered 1, 2, ...
/// in pid order only when two or more are unknown.
pub fn client_views(
    pids: &[u32],
    rows: &[(u32, Endpoint)],
    facts: &[ClientFact],
) -> Vec<GameClient> {
    let mut pids = pids.to_vec();
    pids.sort_unstable();
    pids.dedup();
    let nicks: Vec<Option<String>> = pids
        .iter()
        .map(|pid| {
            rows.iter()
                .filter(|(owner, _)| owner == pid)
                .find_map(|(_, end)| {
                    facts
                        .iter()
                        .find(|f| f.local == *end)
                        .and_then(|f| f.nickname.as_deref())
                        .map(str::trim)
                        .filter(|n| !n.is_empty())
                        .map(str::to_string)
                })
        })
        .collect();
    let unknown = nicks.iter().filter(|n| n.is_none()).count();
    let known: Vec<String> = nicks.iter().flatten().cloned().collect();
    let mut known = number_duplicates(&known).into_iter();
    let mut ordinal = 0;
    pids.iter()
        .zip(nicks)
        .map(|(&target, nick)| GameClient {
            target,
            name: match nick {
                Some(_) => known.next().unwrap_or_default(),
                None if unknown > 1 => {
                    ordinal += 1;
                    format!("{UNKNOWN_NAME} {ordinal}")
                }
                None => UNKNOWN_NAME.to_string(),
            },
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ingame_send::{pick_target, send_chat_flow, SendBackend, SendError};
    use crate::protocol::own_player::OwnPlayer;
    use crate::send_text::ClientSpacing;
    use resonance_types::ingame_pipe::SendTarget;
    use resonance_types::ipc::GameClient;
    use resonance_types::SendChatChannel;
    use std::time::{Duration, Instant};

    const A: Endpoint = Endpoint {
        addr: [10, 0, 0, 5],
        port: 51000,
    };
    const B: Endpoint = Endpoint {
        addr: [10, 0, 0, 5],
        port: 51001,
    };

    fn fact(local: Endpoint, nick: Option<&str>) -> ClientFact {
        ClientFact {
            local,
            nickname: nick.map(str::to_string),
            uid: None,
        }
    }

    fn with_uid(mut f: ClientFact, uid: u64) -> ClientFact {
        f.uid = Some(uid);
        f
    }

    fn fact_of(local: Endpoint, uid: Option<u64>) -> ClientFact {
        ClientFact {
            uid,
            ..fact(local, None)
        }
    }

    #[test]
    fn a_fact_carries_the_character_id() {
        let t0 = Instant::now();
        let mut roster = Roster::new();
        roster.see_connection(A, t0);
        assert_eq!(roster.take_changed(t0), Some(vec![fact_of(A, None)]));
        roster.own_uid(A, 10, t0);
        assert_eq!(roster.take_changed(t0), Some(vec![fact_of(A, Some(10))]));
    }

    #[test]
    fn the_game_that_plays_a_character() {
        // two games, characters 10 and 11 (invented)
        let rows = [(100, A), (200, B)];
        let facts = [fact_of(A, Some(10)), fact_of(B, Some(11))];
        let pids = [100, 200];
        assert_eq!(pid_of_character(&pids, &rows, &facts, 11), Some(200));
        assert_eq!(pid_of_character(&pids, &rows, &facts, 10), Some(100));
        assert_eq!(pid_of_character(&pids, &rows, &facts, 12), None);
        // one game whose character is not known: no fallback to it
        let unknown = [fact_of(A, None)];
        assert_eq!(pid_of_character(&[100], &[(100, A)], &unknown, 10), None);
        // two games that both say 10
        let both = [fact_of(A, Some(10)), fact_of(B, Some(10))];
        assert_eq!(pid_of_character(&pids, &rows, &both, 10), None);
        // a pid that is not a game client is not asked
        assert_eq!(pid_of_character(&[200], &rows, &facts, 10), None);
        // two connections of one game, both the same character: one game
        let c = Endpoint { port: 51002, ..A };
        let rows2 = [(100, A), (100, c)];
        let facts2 = [fact_of(A, Some(10)), fact_of(c, Some(10))];
        assert_eq!(pid_of_character(&[100], &rows2, &facts2, 10), Some(100));
    }

    // 1
    #[test]
    fn line_then_record_names_the_connection_once() {
        let t0 = Instant::now();
        let mut roster = Roster::new();
        roster.see_line(7, "Aria");
        roster.see_connection(A, t0);
        roster.own_uid(A, 7, t0);
        assert_eq!(
            roster.take_changed(t0),
            Some(vec![with_uid(fact(A, Some("Aria")), 7)])
        );
        assert_eq!(roster.take_changed(t0), None);
    }

    // 2
    #[test]
    fn record_then_line_names_it_when_the_line_arrives() {
        let t0 = Instant::now();
        let mut roster = Roster::new();
        roster.own_uid(A, 7, t0);
        assert_eq!(
            roster.take_changed(t0),
            Some(vec![with_uid(fact(A, None), 7)])
        );
        roster.see_line(7, "Aria");
        assert_eq!(
            roster.take_changed(t0),
            Some(vec![with_uid(fact(A, Some("Aria")), 7)])
        );
    }

    // 3
    #[test]
    fn two_connections_keep_their_own_names_when_records_alternate() {
        let t0 = Instant::now();
        let mut roster = Roster::new();
        roster.own_uid(A, 7, t0);
        roster.own_uid(B, 9, t0);
        roster.see_line(7, "Aria");
        roster.see_line(9, "Bob");
        assert_eq!(
            roster.take_changed(t0),
            Some(vec![
                with_uid(fact(A, Some("Aria")), 7),
                with_uid(fact(B, Some("Bob")), 9)
            ])
        );
        for local_uid in [(A, 7), (B, 9), (A, 7), (B, 9)] {
            roster.own_uid(local_uid.0, local_uid.1, t0);
        }
        assert_eq!(roster.take_changed(t0), None);
    }

    // 4
    #[test]
    fn empty_names_are_ignored_renames_apply_and_a_new_uid_resets() {
        let t0 = Instant::now();
        let mut roster = Roster::new();
        roster.own_uid(A, 7, t0);
        roster.see_line(0, "Me");
        roster.see_line(7, "  ");
        assert_eq!(
            roster.take_changed(t0),
            Some(vec![with_uid(fact(A, None), 7)])
        );
        roster.see_line(7, "Aria");
        roster.see_line(7, "Ari");
        assert_eq!(
            roster.take_changed(t0),
            Some(vec![with_uid(fact(A, Some("Ari")), 7)])
        );
        roster.own_uid(A, 8, t0);
        assert_eq!(
            roster.take_changed(t0),
            Some(vec![with_uid(fact(A, None), 8)])
        );
    }

    // 5
    #[test]
    fn the_roster_is_bounded_and_forgets_idle_connections() {
        let t0 = Instant::now();
        let mut roster = Roster::new();
        roster.see_line(1, "First");
        roster.own_uid(A, 1, t0);
        for uid in 2..=(NAME_CAP as u64 + 1) {
            roster.see_line(uid, "x");
        }
        // uid 1's name is gone from the map, but A keeps what it had.
        roster.own_uid(B, 1, t0);
        assert_eq!(
            roster.take_changed(t0),
            Some(vec![
                with_uid(fact(A, Some("First")), 1),
                with_uid(fact(B, None), 1)
            ])
        );
        let later = t0 + CLIENT_IDLE_TIMEOUT + Duration::from_secs(1);
        roster.see_connection(B, later);
        assert_eq!(
            roster.take_changed(later),
            Some(vec![with_uid(fact(B, None), 1)])
        );
    }

    fn record(uid: u64, guild: u64) -> OwnPlayer {
        OwnPlayer {
            uid,
            guild_id: Some(guild),
        }
    }

    // F-GR 1
    #[test]
    fn each_connection_keeps_its_own_record() {
        let t0 = Instant::now();
        let mut roster = Roster::new();
        let p7 = record(7, 100);
        let p9 = record(9, 200);
        assert!(roster.own_record(A, p7, t0));
        assert!(!roster.own_record(A, p7, t0), "the same record is not news");
        assert!(roster.own_record(A, record(7, 101), t0));
        assert!(roster.own_record(B, p9, t0));
        // Alternating frames overwrite nothing.
        assert!(roster.own_record(A, p7, t0));
        for _ in 0..3 {
            assert!(!roster.own_record(A, p7, t0));
            assert!(!roster.own_record(B, p9, t0));
        }
    }

    // F-GR 2
    #[test]
    fn a_closed_or_idle_connection_is_queued_as_gone_once() {
        let t0 = Instant::now();
        let mut roster = Roster::new();
        roster.own_record(A, record(7, 100), t0);
        roster.forget(A);
        assert_eq!(roster.take_gone(), [A]);
        assert!(roster.take_gone().is_empty());

        roster.own_record(A, record(7, 100), t0);
        roster.own_record(B, record(9, 200), t0 + Duration::from_secs(9 * 60));
        roster.expire(t0 + CLIENT_IDLE_TIMEOUT + Duration::from_secs(1));
        assert_eq!(roster.take_gone(), [A]);
        // A forgotten connection reports its record as new again.
        assert!(roster.own_record(A, record(7, 100), t0));
    }

    // 8
    #[test]
    fn names_follow_the_pids_rows_and_facts() {
        let named = |pid, name: &str| GameClient {
            target: pid,
            name: name.to_string(),
        };
        let rows = [(7, A)];
        let facts = [fact(A, Some("Aria"))];
        assert_eq!(client_views(&[7], &rows, &facts), [named(7, "Aria")]);
        assert_eq!(client_views(&[7], &[], &facts), [named(7, UNKNOWN_NAME)]);
        assert_eq!(client_views(&[7], &rows, &[]), [named(7, UNKNOWN_NAME)]);
        assert_eq!(
            client_views(&[7, 42], &[], &[]),
            [named(7, "이름 확인 중 1"), named(42, "이름 확인 중 2")]
        );
        let rows2 = [(7, A), (42, B)];
        assert_eq!(
            client_views(&[7, 42], &rows2, &facts),
            [named(7, "Aria"), named(42, UNKNOWN_NAME)]
        );
        assert_eq!(
            client_views(&[7], &rows, &[fact(A, Some("  "))]),
            [named(7, UNKNOWN_NAME)]
        );
        assert_eq!(
            client_views(&[7], &[(7, B), (7, A)], &facts),
            [named(7, "Aria")]
        );
        assert_eq!(
            client_views(&[7], &rows, &[fact(B, Some("Bob"))]),
            [named(7, UNKNOWN_NAME)]
        );
        assert_eq!(
            client_views(
                &[42, 7],
                &rows2,
                &[fact(A, Some("Aria")), fact(B, Some("Bob"))]
            ),
            [named(7, "Aria"), named(42, "Bob")]
        );
    }

    #[test]
    fn equal_nicknames_get_ordinals_in_order() {
        let v =
            |a: &[&str]| number_duplicates(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(v(&["Aria", "Bob", "Aria"]), ["Aria (1)", "Bob", "Aria (2)"]);
        assert_eq!(
            v(&["Aria", "Aria", "Aria"]),
            ["Aria (1)", "Aria (2)", "Aria (3)"]
        );
        assert_eq!(v(&["Aria", "aria"]), ["Aria", "aria"]);
        assert_eq!(v(&["Aria", "Aria2"]), ["Aria", "Aria2"]);
        assert!(v(&[]).is_empty());
        assert_eq!(v(&["Aria"]), ["Aria"]);
    }

    #[test]
    fn client_views_numbers_duplicate_nicknames_by_pid() {
        let named = |pid, name: &str| GameClient {
            target: pid,
            name: name.to_string(),
        };
        let rows = [(7, A), (42, B)];
        let both = [fact(A, Some("Aria")), fact(B, Some("Aria"))];
        assert_eq!(
            client_views(&[42, 7], &rows, &both),
            [named(7, "Aria (1)"), named(42, "Aria (2)")]
        );
        assert_eq!(
            client_views(
                &[7, 42],
                &rows,
                &[fact(A, Some("Aria")), fact(B, Some("Bob"))]
            ),
            [named(7, "Aria"), named(42, "Bob")]
        );
        assert_eq!(
            client_views(&[7, 42, 50], &rows, &both),
            [
                named(7, "Aria (1)"),
                named(42, "Aria (2)"),
                named(50, UNKNOWN_NAME)
            ]
        );
        assert_eq!(
            client_views(&[7, 42, 50], &rows[..1], &both[..1]),
            [
                named(7, "Aria"),
                named(42, "이름 확인 중 1"),
                named(50, "이름 확인 중 2")
            ]
        );
        assert_eq!(
            client_views(
                &[7, 42],
                &rows,
                &[fact(A, Some("  Aria ")), fact(B, Some("Aria"))]
            ),
            [named(7, "Aria (1)"), named(42, "Aria (2)")]
        );
    }

    // 9
    #[test]
    fn a_name_never_shows_a_technical_id() {
        let views = client_views(&[4242], &[(4242, A)], &[]);
        assert_eq!(views[0].name, "이름 확인 중");
        for bad in ["4242", "10.0.0.5", "51000", "StarSEA", ":"] {
            assert!(!views[0].name.contains(bad), "{bad}");
        }
    }

    // 10
    #[test]
    fn a_table_row_becomes_an_endpoint_and_only_established_counts() {
        assert_eq!(
            row_endpoint(0x0500_000A, 0x0000_58C8),
            Endpoint {
                addr: [10, 0, 0, 5],
                port: 51288
            }
        );
        assert!(is_established(5));
        for state in [1, 2, 11, 12] {
            assert!(!is_established(state), "{state}");
        }
    }

    // 11
    struct Fake(Vec<Option<u32>>);
    impl SendBackend for Fake {
        fn send(
            &mut self,
            target: Option<u32>,
            _channel: SendTarget,
            _text: &str,
        ) -> Result<Option<u32>, SendError> {
            self.0.push(target);
            Ok(None)
        }
    }

    #[test]
    fn the_target_of_a_client_reaches_send_chat() {
        let views = client_views(&[7, 42], &[], &[]);
        assert_eq!(views.len(), 2);
        let target = views[0].target;
        assert_eq!(pick_target(&[7, 42], Some(target)), Ok(7));
        let spacing = ClientSpacing::default();
        let mut fake = Fake(Vec::new());
        send_chat_flow(
            true,
            &spacing,
            &crate::send_hub::VerdictHub::default(),
            &mut fake,
            Some(target),
            SendTarget::Public(SendChatChannel::World),
            "hi",
        )
        .unwrap();
        assert_eq!(fake.0, [Some(7)]);

        // With two clients and no target, the real backend answers ChooseClient; pick_target
        // is what decides it.
        assert_eq!(pick_target(&[7, 42], None), Err(SendError::ChooseClient));
        assert_eq!(pick_target(&[7, 42], Some(9)), Err(SendError::ClientGone));
        assert_eq!(
            SendError::ChooseClient.to_string(),
            "게임이 둘 이상 연결되어 있습니다. 보낼 게임을 골라 주세요."
        );
    }
}
