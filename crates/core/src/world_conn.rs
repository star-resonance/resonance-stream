//! Which connections are the game's world connection: from the TCP table's rows and the game's
//! process IDs to a set of local endpoints. **No port number is built in**: every connection of
//! the game's own process counts, except the ones this app already knows (chat 5003) or that
//! carry web traffic (443, 80). Pure: the app reads the table and hands the rows in.

use crate::game_clients::{is_established, Endpoint};
use crate::ingame_send::CHAT_PORT;
use std::collections::BTreeSet;

/// Remote ports that are never the world connection: the chat port and the web.
pub const NOT_WORLD_PORTS: [u16; 3] = [CHAT_PORT, 443, 80];

/// One row of the IPv4 TCP table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TcpRow {
    pub pid: u32,
    /// `MIB_TCP_STATE_*`.
    pub state: u32,
    pub local: Endpoint,
    pub remote_port: u16,
}

/// The local ends of the game processes' established connections that may be the world
/// connection. A row of another process is never in the set; neither is one to port 5003.
pub fn world_endpoints(rows: &[TcpRow], game_pids: &[u32]) -> BTreeSet<Endpoint> {
    rows.iter()
        .filter(|r| {
            is_established(r.state)
                && game_pids.contains(&r.pid)
                && !NOT_WORLD_PORTS.contains(&r.remote_port)
        })
        .map(|r| r.local)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ESTABLISHED: u32 = 5;
    const LISTEN: u32 = 2;

    fn ep(port: u16) -> Endpoint {
        Endpoint {
            addr: [10, 0, 0, 7],
            port,
        }
    }

    fn row(pid: u32, state: u32, local: u16, remote: u16) -> TcpRow {
        TcpRow {
            pid,
            state,
            local: ep(local),
            remote_port: remote,
        }
    }

    #[test]
    fn the_games_own_connection_on_any_port_is_in_the_set() {
        // Not 10056: no port number is built in.
        for remote in [10056, 7001, 31337] {
            let rows = [row(100, ESTABLISHED, 50000, remote)];
            assert_eq!(world_endpoints(&rows, &[100]), BTreeSet::from([ep(50000)]));
        }
    }

    #[test]
    fn another_programs_connection_is_never_in_the_set() {
        let rows = [
            row(200, ESTABLISHED, 50001, 10056),
            row(100, ESTABLISHED, 50002, 10056),
        ];
        assert_eq!(world_endpoints(&rows, &[100]), BTreeSet::from([ep(50002)]));
        assert!(world_endpoints(&rows, &[]).is_empty());
    }

    #[test]
    fn the_chat_port_and_the_web_are_never_in_the_set() {
        let rows = [
            row(100, ESTABLISHED, 50003, 5003),
            row(100, ESTABLISHED, 50004, 443),
            row(100, ESTABLISHED, 50005, 80),
            row(100, ESTABLISHED, 50006, 10056),
        ];
        assert_eq!(world_endpoints(&rows, &[100]), BTreeSet::from([ep(50006)]));
    }

    #[test]
    fn a_connection_that_is_not_established_is_not_in_the_set() {
        let rows = [row(100, LISTEN, 50007, 0), row(100, 8, 50008, 10056)];
        assert!(world_endpoints(&rows, &[100]).is_empty());
    }

    #[test]
    fn two_games_give_every_connection_of_both() {
        let rows = [
            row(100, ESTABLISHED, 50010, 10056),
            row(101, ESTABLISHED, 50011, 10057),
        ];
        assert_eq!(
            world_endpoints(&rows, &[100, 101]),
            BTreeSet::from([ep(50010), ep(50011)])
        );
    }
}
