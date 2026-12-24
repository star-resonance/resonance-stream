//! `friends.json` in the app's data folder: the whisper conversations' IDs, names, message
//! numbers, times and pinned flags, by character. **Never a message text.** It is read at start,
//! written at most every 5 seconds (`SaveGate`) and at exit, atomically. A damaged file is set
//! aside as `friends.json.bad` and an empty book starts. Nothing here logs a name, an ID or a text.

use crate::AppState;
use resonance_core::conversations::{Book, Store};
use resonance_core::download::write_atomic;
use resonance_types::{ipc::event, ConversationList};
use std::path::PathBuf;
use std::time::Instant;
use tauri::{AppHandle, Emitter, Manager};

fn path(app: &AppHandle) -> Option<PathBuf> {
    let dir = crate::app_dirs::data(app).ok()?;
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir.join("friends.json"))
}

/// The book the file holds; empty when there is none, or when it is damaged (kept as `.bad`).
pub fn load(app: &AppHandle) -> Store {
    let mut store = Store::default();
    let Some(path) = path(app) else {
        return store;
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return store;
    };
    match Book::from_json(&text) {
        Ok(book) => store.book = book,
        Err(_) => {
            let _ = std::fs::rename(&path, path.with_extension("json.bad"));
            log::warn!("friends.json could not be read; it was set aside as friends.json.bad");
        }
    }
    store
}

fn write(app: &AppHandle, text: &str) -> bool {
    path(app).is_some_and(|path| write_atomic(&path, text.as_bytes()).is_ok())
}

/// Writes the file when a change is waiting and the window since the last write has passed.
pub fn flush_if_due(app: &AppHandle) {
    let state = app.state::<AppState>();
    let text = {
        let mut store = state.conversations.lock();
        if !store.gate.due(Instant::now()) {
            return;
        }
        store.book.to_json()
    };
    if !write(app, &text) {
        state.conversations.lock().gate.mark_dirty();
    }
}

/// Writes whatever is waiting, at exit.
pub fn flush_now(app: &AppHandle) {
    let state = app.state::<AppState>();
    let text = {
        let mut store = state.conversations.lock();
        if !store.gate.flush() {
            return;
        }
        store.book.to_json()
    };
    write(app, &text);
}

/// Every character's conversations, the block list read now.
pub fn lists(app: &AppHandle) -> Vec<ConversationList> {
    let state = app.state::<AppState>();
    let config = state.config.read();
    let blocked = |uid| config.blocked_users.contains_key(&uid);
    let lists = state.conversations.lock().book.lists(blocked);
    lists
}

/// Sets SRchat's own seen number; the windows hear of it only when it moved.
pub fn mark_seen(app: &AppHandle, own: u64, friend: u64, number: u64) {
    let state = app.state::<AppState>();
    let changed = {
        let mut store = state.conversations.lock();
        let changed = store.book.apply_seen(own, friend, number);
        if changed {
            store.gate.mark_dirty();
        }
        changed
    };
    if changed {
        emit_changed(app, own);
    }
}

/// Tells the windows one character's whole list.
pub fn emit_changed(app: &AppHandle, own: u64) {
    let state = app.state::<AppState>();
    let list = {
        let config = state.config.read();
        let blocked = |uid| config.blocked_users.contains_key(&uid);
        state.conversations.lock().book.list(own, blocked)
    };
    let _ = app.emit(event::CONVERSATIONS_CHANGED, list);
}

/// Tells the windows every list again (the block list changed).
pub fn emit_all(app: &AppHandle) {
    for list in lists(app) {
        let _ = app.emit(event::CONVERSATIONS_CHANGED, list);
    }
}

/// Empties the book and the file (the settings' clear action); the windows get empty lists.
pub fn clear(app: &AppHandle) {
    let state = app.state::<AppState>();
    let owners: Vec<u64> = lists(app).iter().map(|l| l.own_uid).collect();
    let text = {
        let mut store = state.conversations.lock();
        store.book.clear();
        store.gate.flush();
        store.book.to_json()
    };
    write(app, &text);
    for own in owners {
        let _ = app.emit(
            event::CONVERSATIONS_CHANGED,
            ConversationList {
                own_uid: own,
                own_name: None,
                conversations: Vec::new(),
            },
        );
    }
}
