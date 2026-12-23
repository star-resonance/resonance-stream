//! The game's second (world) connection, on a thread of its own. The capture loop only copies a
//! packet into a bounded queue (`resonance_core::world_tap`), so the world traffic cannot slow
//! the chat. This thread finds the connection from the game's own TCP table every second,
//! unpacks what arrives, and gives the book a friend's name, level and online state: nothing
//! else is kept, and **nothing here logs a name, an ID or a packet**.

use crate::AppState;
use crossbeam_channel::{Receiver, TryRecvError};
use resonance_core::protocol::world::WorldReader;
use resonance_core::world_tap::{world_tap, WorldTap};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

/// How often the TCP table is read while the sniffer runs (a placeholder: Kade's 1 second).
const TABLE_EVERY: Duration = Duration::from_secs(1);
/// The shortest time between two `conversations-changed` events from this thread.
const EMIT_EVERY: Duration = Duration::from_millis(250);

/// Starts the world thread; it ends when the sniffer's stop channel closes. Returns the tap the
/// capture loop offers every packet to.
pub fn start(app: AppHandle, stop: Receiver<()>) -> Arc<WorldTap> {
    let (tap, queue) = world_tap();
    let thread_tap = tap.clone();
    thread::spawn(move || {
        let state = app.state::<AppState>();
        let mut reader = WorldReader::new();
        let mut last_table: Option<Instant> = None;
        let mut last_emit = Instant::now();
        let mut to_emit = false;
        loop {
            if let Err(TryRecvError::Disconnected) = stop.try_recv() {
                thread_tap.set_endpoints(Default::default());
                break;
            }
            let now = Instant::now();
            if last_table.is_none_or(|t| now.duration_since(t) >= TABLE_EVERY) {
                last_table = Some(now);
                thread_tap.set_endpoints(crate::ingame::world_endpoints());
                // A conversation that joined since may now take a name that came early.
                let mut store = state.conversations.lock();
                if store.book.settle(now) {
                    store.gate.mark_dirty();
                    to_emit = true;
                }
            }
            match queue.recv_timeout(Duration::from_millis(100)) {
                Ok(packet) => {
                    for person in reader.feed(&packet, now) {
                        let mut store = state.conversations.lock();
                        if store.book.apply_social(&person, now) {
                            store.gate.mark_dirty();
                            to_emit = true;
                        }
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
            if to_emit && last_emit.elapsed() >= EMIT_EVERY {
                to_emit = false;
                last_emit = Instant::now();
                crate::io::friends::emit_all(&app);
            }
        }
    });
    tap
}
