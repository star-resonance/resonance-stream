//! Platform-independent logic of Resonance Stream: turning captured TCP
//! payloads into chat messages, and preparing text for / cleaning text from
//! the translation model. No Tauri, no Windows APIs — builds and tests on any OS.

pub mod bridge;
pub mod capture;
pub mod click_through;
pub mod config_migration;
pub mod conversations;
pub mod crash_log;
pub mod data_dir_migration;
pub mod download;
pub mod favorites_migration;
pub mod flow;
pub mod furigana;
pub mod game_clients;
pub mod guild_relay;
pub mod hints;
pub mod history;
pub mod ingame_fetch;
pub mod ingame_send;
pub mod ingame_sessions;
pub mod kanji_on;
pub mod log_throttle;
pub mod paste;
pub mod protocol;
pub mod replay;
pub mod send_cooldown;
pub mod send_hub;
pub mod send_text;
pub mod send_verdict;
pub mod server_pins;
pub mod signed_metadata;
pub mod sniffer_net;
pub mod test_env;
pub mod text;
pub mod update_feed;
pub mod update_signature;
pub mod window;
pub mod workers;
pub mod world_conn;
pub mod world_tap;
