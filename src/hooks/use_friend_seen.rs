//! SRchat's own seen number: while a friend tab is open and armed (see
//! `friend_view::should_mark`), tell the backend the newest number the tab now shows.

use crate::chat_view::Tab;
use crate::friend_view::{refresh_names, should_mark};
use crate::store::{AppActions, AppSignals};
use crate::tauri_bridge::call;
use crate::ui_types::SystemLogLevel;
use crate::utils::add_system_log;
use leptos::prelude::*;
use leptos::task::spawn_local;
use resonance_types::ipc::MarkConversationSeen;

/// Sets the seen number whenever the active friend tab, the lists, the arming or the scroll
/// position say it is due. The backend answers with `conversations-changed` only when the number
/// moved, so a repeat call ends the loop by itself.
pub fn sync_friend_seen(signals: AppSignals, actions: AppActions) {
    // The saved names of the open tabs follow the conversations (and are saved when one moves).
    Effect::new(move |_| {
        let lists = signals.chat.conversations.get();
        let mut tabs = signals.config.friend_tabs.get_untracked();
        if refresh_names(&mut tabs, &lists) {
            signals.config.set_friend_tabs.set(tabs);
            actions.save_config.dispatch(());
        }
    });

    Effect::new(move |_| {
        let tab = Tab::from_label(&signals.config.active_tab.get());
        let armed = signals.chat.friend_seen_armed.get();
        let at_bottom = signals.chat.is_at_bottom.get();
        let due = signals
            .chat
            .conversations
            .with(|lists| should_mark(tab, lists, armed, at_bottom));
        if let Some((own_uid, friend_uid, number)) = due {
            spawn_local(async move {
                if let Err(e) = call(&MarkConversationSeen {
                    own_uid,
                    friend_uid,
                    number,
                })
                .await
                {
                    add_system_log(SystemLogLevel::Warning, "Friends", &e);
                }
            });
        }
    });
}
