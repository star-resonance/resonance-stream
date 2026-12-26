use crate::composer_view::{
    add_block, block_from, block_from_friend, box_key, channel_options, clears_choice,
    client_from_value, client_options, counter_over, counter_text, counting, enter_sends,
    friend_seconds_left, module_line, outgoing, placeholder_for, prune, seconds_left, send_allowed,
    send_plan, send_request, send_target, show_picker, shown_status, stored_channel, tab_pick,
    target_line, unknown_refusal_code, BoxKey, Boxes, CooldownBlock, Outgoing, SendPlan, Tone,
    COUNTER_TITLE,
};
use crate::event_listener::Listener;
use crate::store::{AppActions, AppSignals};
use crate::tauri_bridge::call;
use crate::ui_types::ProgressPayload;
use leptos::html::Input;
use leptos::leptos_dom::helpers::IntervalHandle;
use leptos::prelude::*;
use leptos::task::spawn_local;
use resonance_types::ipc::{
    event, GameClient, GameClients, SendChat, SendFriendChat, CLIENT_GONE_LINE,
};
use resonance_types::SendChatChannel;
use std::time::Duration;

/// The wall clock in ms. A clock change during a countdown (at most 10 minutes) can move it; the
/// backend's gate stays the authority and answers `Cooldown` again if the ui ends early.
fn now_ms() -> u64 {
    js_sys::Date::now() as u64
}

/// The composer under the chat list: channel picker, draft, live counter, Send
/// and one status line. The draft stays on a failed send; a cooldown verdict shows a live
/// countdown and disables Send for that client and channel until it ends. Mounted under a
/// `<Show>` on `ingame_send`, so turning the setting off drops draft, status and timer.
#[component]
pub fn ChatComposer() -> impl IntoView {
    let signals = use_context::<AppSignals>().expect("AppSignals missing");
    let actions = use_context::<AppActions>().expect("AppActions missing");
    let active_tab = signals.config.active_tab;
    let send_channel = signals.config.send_channel;
    let set_send_channel = signals.config.set_send_channel;
    // The picker shows, and sends to, the saved channel: one value for both.
    let channel = move || stored_channel(&send_channel.get());
    let choose = move |c: SendChatChannel| {
        if c.as_str() != send_channel.get_untracked() {
            set_send_channel.set(c.as_str().to_owned());
            actions.save_config.dispatch(());
        }
    };

    // One box for each key: the channel tabs share `Public`, a friend tab has its own. Kept while
    // SRchat runs, not saved; closing a friend tab drops its box.
    let boxes = RwSignal::new(Boxes::default());
    // The box of the open tab; `None` for a stored `FRIEND:` text that is no friend tab.
    let key = move || box_key(&active_tab.get());
    let draft_of =
        move |k: Option<BoxKey>| k.map(|k| boxes.with(|b| b.draft(k))).unwrap_or_default();
    let draft = move || draft_of(key());
    let sending = move || key().is_some_and(|k| boxes.with(|b| b.sending(k)));
    let status = move || key().and_then(|k| boxes.with(|b| b.status(k)));
    let friend_tabs = signals.config.friend_tabs;
    Effect::new(move |_| {
        let open: Vec<(u64, u64)> =
            friend_tabs.with(|t| t.iter().map(|t| (t.own_uid, t.friend_uid)).collect());
        boxes.update(|b| b.keep_friends(&open));
    });
    // Who a friend tab sends to: the name of the friend, and mine with two or more characters.
    let conversations = signals.chat.conversations;
    let friend_line = move || match key() {
        Some(BoxKey::Friend(own, friend)) => {
            let name = friend_tabs.with(|tabs| {
                conversations.with(|lists| {
                    let saved = tabs
                        .iter()
                        .find(|t| t.own_uid == own && t.friend_uid == friend)
                        .cloned()
                        .unwrap_or_default();
                    crate::friend_view::tab_name(
                        crate::friend_view::find(lists, own, friend),
                        &saved,
                    )
                })
            });
            let own_name = conversations.with(|lists| {
                (lists.len() >= 2).then(|| {
                    lists
                        .iter()
                        .find(|l| l.own_uid == own)
                        .and_then(|l| l.own_name.clone())
                        .unwrap_or_else(|| crate::friend_view::UNKNOWN_NAME.to_owned())
                })
            });
            Some((name.clone(), target_line(&name, own_name.as_deref())))
        }
        _ => None,
    };
    let on_friend_box = move || matches!(key(), Some(BoxKey::Friend(..)));
    // Cooldowns by (client, channel), the clock they count against, and the one-second timer that
    // runs exactly while a cooldown does.
    let blocks = RwSignal::new(Vec::<CooldownBlock>::new());
    let now = RwSignal::new(now_ms());
    let timer = StoredValue::new_local(None::<IntervalHandle>);
    let input_ref = NodeRef::<Input>::new();
    // The game clients last read and the one chosen (a pid means nothing after a restart, so
    // neither is saved). The picker shows with two or more clients.
    let clients = RwSignal::new(Vec::<GameClient>::new());
    let chosen = RwSignal::new(None::<u32>);
    // Reads the list (the old one stays on an error) and returns what is now known.
    let refresh = move || async move {
        if let Ok(list) = call::<GameClients>(&GameClients {}).await {
            // The signal is gone once the composer is (setting off).
            let _ = clients.try_set(list);
        }
        clients.try_get_untracked().unwrap_or_default()
    };
    spawn_local(async move {
        refresh().await;
    });
    // The module's download, while it runs: its progress label is the only thing this listens for.
    let module = RwSignal::new(None::<String>);
    Listener::new().start(event::DOWNLOAD_PROGRESS, move |event_obj| {
        if let Ok(ev) = serde_wasm_bindgen::from_value::<serde_json::Value>(event_obj) {
            if let Ok(payload) = serde_json::from_value::<ProgressPayload>(ev["payload"].clone()) {
                if payload.current_file.starts_with("게임 내 전송 모듈") {
                    // The signal is gone once the composer is (setting off).
                    let _ = module.try_set(module_line(&payload.current_file, payload.percent));
                }
            }
        }
    });

    // A tab change to a chat channel moves the picker to it; any other tab leaves it. Not on the
    // first run: on start the saved channel wins over the restored tab.
    Effect::new(move |prev: Option<()>| {
        if let Some(c) = tab_pick(
            prev.is_none(),
            &active_tab.get(),
            &send_channel.get_untracked(),
        ) {
            choose(c);
        }
    });

    // Seconds left on the cooldown of the channel and client the next send goes with.
    let left = move || match key() {
        Some(BoxKey::Friend(own, _)) => friend_seconds_left(&blocks.get(), own, now.get()),
        _ => seconds_left(
            &blocks.get(),
            send_target(&clients.get(), chosen.get()),
            channel(),
            now.get(),
        ),
    };
    let shown = move || shown_status(status().as_ref(), left());
    let can_send_view = move || send_allowed(&active_tab.get(), &draft(), sending(), left());
    // A stored `FRIEND:` text that is no friend tab has no box and sends nothing.
    let no_box = move || key().is_none();

    Effect::new(move |_| {
        let running = counting(&blocks.get(), now.get_untracked());
        let has_handle = timer.with_value(|h| h.is_some());
        if running && !has_handle {
            let handle = set_interval_with_handle(
                move || {
                    let t = now_ms();
                    // The signals are gone once the composer is (setting off).
                    let _ = now.try_set(t);
                    let _ = blocks.try_update(|b| prune(b, t));
                },
                Duration::from_millis(1000),
            );
            if let Ok(handle) = handle {
                timer.set_value(Some(handle));
            }
        } else if !running {
            if let Some(handle) = timer.try_update_value(|h| h.take()).flatten() {
                handle.clear();
            }
        }
    });
    on_cleanup(move || {
        if let Some(handle) = timer.try_update_value(|h| h.take()).flatten() {
            handle.clear();
        }
    });

    let draft_untracked = move || {
        key()
            .map(|k| boxes.with_untracked(|b| b.draft(k)))
            .unwrap_or_default()
    };
    let sending_untracked = move || key().is_some_and(|k| boxes.with_untracked(|b| b.sending(k)));
    let send = move || {
        if !send_allowed(
            &active_tab.get_untracked(),
            &draft_untracked(),
            sending_untracked(),
            left(),
        ) {
            return;
        }
        // What goes out, and to which box its answer goes, is decided here, at the key press,
        // before anything waits: a tab change in between changes neither.
        let Some(box_at_press) = box_key(&active_tab.get_untracked()) else {
            return;
        };
        let text = draft_untracked();
        let Some(out) = outgoing(
            &active_tab.get_untracked(),
            channel(),
            chosen.get_untracked(),
            &text,
        ) else {
            return;
        };
        boxes.update(|b| b.set_sending(box_at_press, true));
        spawn_local(async move {
            match out {
                Outgoing::Friend {
                    own_uid,
                    friend_uid,
                    text,
                } => {
                    let reply = call::<SendFriendChat>(&SendFriendChat {
                        own_uid,
                        friend_uid,
                        text,
                    })
                    .await;
                    // The signals are gone once the composer is (setting off).
                    match reply {
                        Ok(verdict) => {
                            let t = now_ms();
                            let _ = now.try_set(t);
                            if let Some(b) = block_from_friend(&verdict, own_uid, t) {
                                let _ = blocks.try_update(|v| add_block(v, b));
                            }
                            if let Some(code) = unknown_refusal_code(&verdict) {
                                leptos::logging::warn!("friend send refused, code {code}");
                            }
                            let _ = boxes.try_update(|b| b.finish(box_at_press, &verdict));
                        }
                        Err(e) => {
                            let _ = boxes.try_update(|b| b.fail(box_at_press, &e));
                        }
                    }
                }
                Outgoing::Chat {
                    channel,
                    client,
                    text,
                } => {
                    // The decision uses the list this refresh read, not the signal.
                    let list = refresh().await;
                    match send_plan(&list, client) {
                        SendPlan::Gone => {
                            chosen.set(None);
                            let _ = boxes.try_update(|b| b.fail(box_at_press, CLIENT_GONE_LINE));
                        }
                        SendPlan::Send(client) => {
                            match call::<SendChat>(&send_request(channel, &text, client)).await {
                                Ok(verdict) => {
                                    let t = now_ms();
                                    let _ = now.try_set(t);
                                    if let Some(b) = block_from(&verdict, client, channel, t) {
                                        let _ = blocks.try_update(|v| add_block(v, b));
                                    }
                                    let _ = boxes.try_update(|b| b.finish(box_at_press, &verdict));
                                }
                                Err(e) => {
                                    if clears_choice(&e) {
                                        chosen.set(None);
                                    }
                                    let _ = boxes.try_update(|b| b.fail(box_at_press, &e));
                                }
                            }
                        }
                    }
                }
            }
            if let Some(input) = input_ref.get_untracked() {
                let _ = input.focus();
            }
        });
    };

    view! {
        <div class="flex flex-col shrink-0 border-t border-base-content/10" class:hidden=no_box>
            <div class="flex items-center gap-1 px-2 py-1">
                <Show when=on_friend_box>
                    <span
                        class="text-[11px] text-base-content/70 shrink-0 max-w-[40%] truncate"
                        title=move || friend_line().map(|l| l.1).unwrap_or_default()
                    >
                        {move || friend_line().map(|l| l.1).unwrap_or_default()}
                    </span>
                </Show>
                <Show when=move || !on_friend_box()>
                <select
                    class="select select-xs w-auto"
                    on:change=move |ev| {
                        let value = event_target_value(&ev);
                        if let Some(c) = SendChatChannel::ALL.into_iter().find(|c| c.as_str() == value) {
                            choose(c);
                        }
                    }
                >
                    {channel_options()
                        .into_iter()
                        .map(|(value, label)| {
                            view! {
                                <option value=value prop:selected=move || channel().as_str() == value>
                                    {label}
                                </option>
                            }
                        })
                        .collect_view()}
                </select>
                <Show when=move || show_picker(&clients.get())>
                    <select
                        class="select select-xs w-auto"
                        on:change=move |ev| chosen.set(client_from_value(&event_target_value(&ev)))
                    >
                        <option value="" prop:selected=move || chosen.get().is_none()>
                            "게임 선택"
                        </option>
                        {move || {
                            client_options(&clients.get())
                                .into_iter()
                                .map(|(value, label)| {
                                    let target = client_from_value(&value);
                                    view! {
                                        <option value=value prop:selected=move || chosen.get() == target>
                                            {label}
                                        </option>
                                    }
                                })
                                .collect_view()
                        }}
                    </select>
                </Show>
                </Show>
                <input
                    node_ref=input_ref
                    type="text"
                    class="input input-xs flex-1 min-w-0"
                    placeholder=move || match friend_line() {
                        Some((name, _)) => placeholder_for(&name),
                        None => "메시지 입력 (Enter: 보내기)".to_owned(),
                    }
                    prop:value=move || draft()
                    prop:readOnly=move || sending()
                    on:input=move |ev| {
                        if let Some(k) = key() {
                            boxes.update(|b| b.set_draft(k, &event_target_value(&ev)));
                        }
                    }
                    on:keydown=move |ev| {
                        if enter_sends(&ev.key(), ev.shift_key(), ev.is_composing(), ev.key_code()) {
                            ev.prevent_default();
                            send();
                        }
                    }
                />
                <span
                    class="text-[10px] tabular-nums"
                    class=("text-error", move || counter_over(&draft()))
                    class=("text-base-content/50", move || !counter_over(&draft()))
                    title=COUNTER_TITLE
                >
                    {move || counter_text(&draft())}
                </span>
                <button
                    class="btn btn-xs btn-success"
                    disabled=move || !can_send_view()
                    on:click=move |_| send()
                >
                    "보내기"
                </button>
            </div>
            <div
                class="px-2 pb-1 text-[10px] text-base-content/70 truncate"
                class:hidden=move || module.get().is_none()
            >
                {move || module.get().unwrap_or_default()}
            </div>
            <div
                class="px-2 pb-1 text-[10px] truncate"
                class=("text-error", move || shown().is_some_and(|s| s.tone == Tone::Error))
                class=("text-base-content/70", move || shown().is_some_and(|s| s.tone == Tone::Notice))
                class:hidden=move || shown().is_none()
                title=move || shown().map(|s| s.text).unwrap_or_default()
            >
                {move || shown().map(|s| s.text).unwrap_or_default()}
            </div>
        </div>
    }
}
