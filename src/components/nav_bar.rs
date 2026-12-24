use crate::chat_view::{active_shown, bar_tabs, hide_tab, show_tab, shown_tabs, switch_shown, Tab};
use crate::components::friend_menu::{AddMenu, FriendTabButton, FriendTabMenu};
use crate::components::icons::{self, icon};
use crate::friend_view::{self, outside_unread, Opened};
use crate::readability::{
    nav_bar_bg, tab_label_class, WINDOW_BUTTON, WINDOW_BUTTON_ACTIVE, WINDOW_BUTTON_CLOSE,
};
use crate::store::{AppActions, AppSignals};
use crate::tauri_bridge::call;
use crate::ui_types::{default_tab_limit, Channel, SystemLogLevel};
use crate::utils::add_system_log;
use leptos::ev::{click, keydown, mousedown};
use leptos::html::{Button, Div, Input, Ul};
use leptos::portal::Portal;
use leptos::prelude::*;
use leptos::task::spawn_local;
use resonance_types::ipc::{event, CloseWindow, OpenPopup, SetAlwaysOnTop};
use resonance_types::PopupKind;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::JsValue;
use web_sys::Node;

/// One button of the bar's right-hand group: a flat 40 px box with an icon,
/// green while `active`. Every button there -- search, cheat sheet, favorites,
/// pin, the tools, expand -- is this one component, so they all share a width.
#[component]
fn NavButton<F>(
    title: &'static str,
    on_click: F,
    /// Lit up (green): the pin is on, a search is set, the tools are open.
    #[prop(into, optional)]
    active: Signal<bool>,
    #[prop(optional)] button_ref: NodeRef<Button>,
    children: Children,
) -> impl IntoView
where
    F: Fn(web_sys::MouseEvent) + 'static,
{
    view! {
        <button
            node_ref=button_ref
            class=move || if active.get() { WINDOW_BUTTON_ACTIVE } else { WINDOW_BUTTON }
            title=title
            on:click=on_click
        >
            {children()}
        </button>
    }
}

#[component]
pub fn NavBar() -> impl IntoView {
    let signals = use_context::<AppSignals>().expect("AppSignals missing");
    let actions = use_context::<AppActions>().expect("AppActions missing");

    let (is_search_open, set_is_search_open) = signal(false);
    let (is_controls_open, set_is_controls_open) = signal(false);
    let (context_menu_open, set_context_menu_open) = signal(None::<String>);
    // The (+) button's list: hidden tabs, then the conversations without a tab.
    let (add_menu_open, set_add_menu_open) = signal(false);
    // Where the open menus go (they are in a `Portal`, so the scrolling strip cannot cut them).
    let (menu_pos, set_menu_pos) = signal((0, 0));
    let (add_menu_pos, set_add_menu_pos) = signal((0, 0));
    // A friend tab's own right-click menu: which tab.
    let (friend_menu_open, set_friend_menu_open) = signal(None::<(u64, u64)>);
    // The 21st friend tab was refused: said in the (+) list.
    let (add_refused, set_add_refused) = signal(false);

    // Opens `tab` as `active_tab`, clearing what it had unread.
    let open_tab = move |tab: Tab| {
        signals.config.set_active_tab.set(tab.stored());
        // A friend tab opened by a click or the shortcut is seen at once; one restored at start is not.
        signals.chat.set_friend_seen_armed.set(tab.is_friend());
        signals.chat.set_unread_count.set(0);
        let filters = signals.config.custom_tab_filters.get_untracked();
        signals
            .chat
            .set_unread_counts
            .update(|counts| tab.clear_unread(counts, &filters));
        signals.chat.set_is_at_bottom.set(true);
        signals.chat.set_is_system_at_bottom.set(true);
        actions.save_config.dispatch(());
    };

    // Closes a friend tab; the active one gives way to the tab on its left.
    let close_friend = move |own: u64, friend: u64| {
        let tab = Tab::Friend(own, friend);
        let active = Tab::from_label(&signals.config.active_tab.get_untracked());
        let bar = bar_tabs(
            &signals.config.nav_tabs.get_untracked(),
            signals.config.debug_mode.get_untracked(),
            &signals.config.friend_tabs.get_untracked(),
        );
        signals.config.set_friend_tabs.update(|tabs| {
            friend_view::close(tabs, own, friend);
        });
        set_friend_menu_open.set(None);
        if active == tab {
            if let Some(next) = friend_view::after_close(&bar, tab) {
                open_tab(next);
                return;
            }
        }
        actions.save_config.dispatch(());
    };
    // Opens (or goes to) a friend's tab; the 21st is refused with a line in the (+) list.
    let open_friend = move |own: u64, friend: u64, name: String| {
        let mut opened = Opened::New;
        signals
            .config
            .set_friend_tabs
            .update(|tabs| opened = friend_view::open(tabs, own, friend, &name));
        if opened == Opened::Full {
            set_add_refused.set(true);
            return;
        }
        set_add_menu_open.set(false);
        open_tab(Tab::Friend(own, friend));
    };

    // A hidden active tab (hidden just now, or the system tab after debug
    // mode goes off) gives way to the bar's first tab.
    Effect::new(move |_| {
        let active = signals.config.active_tab.get();
        let shown = active_shown(
            &active,
            &signals.config.nav_tabs.get(),
            signals.config.debug_mode.get(),
            &signals.config.friend_tabs.get(),
        );
        if shown.stored() != active {
            open_tab(shown);
        }
    });

    let strip_ref = NodeRef::<Div>::new();
    // The strip scrolls sideways when full: the active tab is brought into view.
    Effect::new(move |_| {
        let active = signals.config.active_tab.get();
        signals.config.friend_tabs.track();
        let id = format!("tab-{}", active.replace(':', "-"));
        request_animation_frame(move || {
            let found = strip_ref
                .get()
                .and_then(|strip| strip.query_selector(&format!("[id='{id}']")).ok().flatten());
            if let Some(tab) = found {
                tab.scroll_into_view();
            }
        });
    });

    // The buttons both modes show -- cheat sheet, favorites, pin -- share their handlers.
    // Both open in a window of their own (`open_popup`).
    let open_popup = |kind: PopupKind| {
        spawn_local(async move {
            if let Err(e) = call(&OpenPopup { kind }).await {
                add_system_log(SystemLogLevel::Error, "Popup", &e);
            }
        });
    };
    let open_cheatsheet = move |_| open_popup(PopupKind::CheatSheet);
    let open_favorites = move |_| open_popup(PopupKind::Favorites);
    let toggle_pin = move |_| {
        let new_state = !signals.config.always_on_top.get();
        signals.config.set_always_on_top.set(new_state);
        spawn_local(async move {
            let _ = call(&SetAlwaysOnTop { on_top: new_state }).await;
        });
        actions.save_config.dispatch(());
    };

    // --- NODE REFERENCES ---
    let search_input_ref = NodeRef::<Input>::new();
    let search_container_ref = NodeRef::<Div>::new();
    let search_btn_ref = NodeRef::<Button>::new();
    let controls_container_ref = NodeRef::<Div>::new();
    let folder_btn_ref = NodeRef::<Button>::new();
    // The open right-click menu (only one is open at a time).
    let tab_menu_ref = NodeRef::<Ul>::new();
    let add_menu_ref = NodeRef::<Div>::new();
    let add_btn_ref = NodeRef::<Button>::new();
    let friend_menu_ref = NodeRef::<Div>::new();

    let toggle_search = move |_| {
        let new_state = !is_search_open.get_untracked();
        set_is_search_open.set(new_state);
        if new_state {
            request_animation_frame(move || {
                if let Some(el) = search_input_ref.get() {
                    let _ = el.focus();
                    el.select();
                }
            });
        }
    };

    // ==========================================
    // GLOBAL KEYBOARD SHORTCUT (Ctrl+F)
    // ==========================================
    crate::utils::window_listener(keydown, move |ev| {
        if (ev.ctrl_key() || ev.meta_key()) && ev.key().to_lowercase() == "f" {
            ev.prevent_default();
            set_is_search_open.set(true);
            request_animation_frame(move || {
                if let Some(el) = search_input_ref.get() {
                    let _ = el.focus();
                    el.select();
                }
            });
        }
    });

    Effect::new(move |_| {
        spawn_local(async move {
            let closure = Closure::wrap(Box::new(move |_: JsValue| {
                let next_tab = switch_shown(
                    &signals.config.active_tab.get_untracked(),
                    &signals.config.nav_tabs.get_untracked(),
                    &signals.config.friend_tabs.get_untracked(),
                );

                signals.config.set_active_tab.set(next_tab.stored());
                signals.chat.set_unread_count.set(0);

                let filters = signals.config.custom_tab_filters.get_untracked();
                signals
                    .chat
                    .set_unread_counts
                    .update(|counts| next_tab.clear_unread(counts, &filters));

                signals.chat.set_is_at_bottom.set(true);
                actions.save_config.dispatch(());
            }) as Box<dyn FnMut(JsValue)>);

            let _ = crate::tauri_bridge::listen(event::GLOBAL_TAB_SWITCH, &closure).await;
            closure.forget();
        });
    });

    // ==========================================
    // CLICK-OUTSIDE TO CLOSE LISTENERS
    // ==========================================
    // The right-click menu closes on a press anywhere outside it. `mousedown`,
    // not `click`: the tab bar and the title bar are drag regions, and a press
    // there starts a window drag that never becomes a click.
    // The (+) list closes the same way.
    crate::utils::window_listener(mousedown, move |ev| {
        let target = event_target::<Node>(&ev);
        let outside =
            |menu: Option<web_sys::Element>| !menu.is_some_and(|menu| menu.contains(Some(&target)));
        if context_menu_open.get_untracked().is_some()
            && outside(tab_menu_ref.get().map(Into::into))
        {
            set_context_menu_open.set(None);
        }
        if add_menu_open.get_untracked()
            && outside(add_menu_ref.get().map(Into::into))
            && outside(add_btn_ref.get().map(Into::into))
        {
            set_add_menu_open.set(false);
        }
        if friend_menu_open.get_untracked().is_some()
            && outside(friend_menu_ref.get().map(Into::into))
        {
            set_friend_menu_open.set(None);
        }
    });

    crate::utils::window_listener(click, move |ev| {
        let target = event_target::<Node>(&ev);

        // 1. Close Search
        if is_search_open.get_untracked() {
            let container = search_container_ref.get();
            let btn = search_btn_ref.get();
            let clicked_inside = container
                .map(|c| c.contains(Some(&target)))
                .unwrap_or(false);
            let clicked_btn = btn.map(|b| b.contains(Some(&target))).unwrap_or(false);
            if !clicked_inside && !clicked_btn {
                set_is_search_open.set(false);
            }
        }

        // 2. Close Controls
        if is_controls_open.get_untracked() {
            let container = controls_container_ref.get();
            let btn = folder_btn_ref.get();
            let clicked_inside = container
                .map(|c| c.contains(Some(&target)))
                .unwrap_or(false);
            let clicked_btn = btn.map(|b| b.contains(Some(&target))).unwrap_or(false);
            if !clicked_inside && !clicked_btn {
                set_is_controls_open.set(false);
            }
        }
    });

    view! {
        <nav
            class=move || format!("@container relative z-50 flex flex-nowrap items-center justify-between gap-x-2 px-2 py-1.5 border-b border-base-content/5 min-h-[44px] select-none transition-all duration-300 overflow-visible {}", if signals.config.compact_mode.get() { "!absolute top-0 inset-x-0 !h-8 !min-h-0 !py-0 !pr-0 opacity-0 hover:opacity-100 focus-within:opacity-100 bg-base-300/95 backdrop-blur-md shadow-lg transition-opacity duration-200" } else { nav_bar_bg(signals.config.overlay_opacity.get()) })
            data-tauri-drag-region
        >
            // --- LEFT: DaisyUI Tabs ---
            <div
                node_ref=strip_ref
                class="flex items-center gap-0.5 bg-base-content/5 p-0.5 rounded-lg min-w-0 overflow-x-auto [scrollbar-width:none]"
            >
                {move || {
                    bar_tabs(&signals.config.nav_tabs.get(), signals.config.debug_mode.get(), &signals.config.friend_tabs.get()).into_iter().map(|tab| {
                        if let Tab::Friend(own, friend) = tab {
                            return view! {
                                <FriendTabButton
                                    own=own
                                    friend=friend
                                    on_open=Callback::new(move |_| open_tab(tab))
                                    on_close=Callback::new(move |_| close_friend(own, friend))
                                    on_menu=Callback::new(move |pos| {
                                        set_context_menu_open.set(None);
                                        set_menu_pos.set(pos);
                                        set_friend_menu_open.set(Some((own, friend)));
                                    })
                                />
                            }.into_any();
                        }
                        let full = tab.label();
                        let db_key = tab.key();
                                                let has_archive_setting = tab.has_archive_setting();
                        let db_key_click = db_key.to_string();
                        let db_key_drop = db_key.to_string();
                        let is_active = move || signals.config.active_tab.get() == full;

                        let unread = Memo::new(move |_| match tab {
                            Tab::Channel(_) | Tab::System => {
                                *signals.chat.unread_counts.get().get(db_key).unwrap_or(&0)
                            }
                            Tab::All | Tab::Custom | Tab::Friend(..) => 0,
                        });

                                                let dot = tab.dot_class();

                        view! {
                            // REMOVED dropdown classes, replaced with standard relative flex
                            <div class="relative flex items-center h-full shrink-0">

                                // 1. THE TAB BUTTON
                                <button
                                    id=format!("tab-{}", tab.stored())
                                    title=full
                                    class=move || format!(
                                        "flex items-center gap-1.5 h-7 px-2.5 rounded-md text-xs whitespace-nowrap transition-colors {}",
                                        if is_active() { "bg-base-100 shadow-sm font-bold text-base-content" } else { "font-medium text-base-content/60 hover:text-base-content hover:bg-base-content/5" }
                                    )
                                    on:click=move |_| open_tab(tab)
                                    on:contextmenu=move |ev| {
                                        ev.prevent_default();
                                        if tab != Tab::System {
                                            set_menu_pos.set((ev.client_x(), ev.client_y()));
                                            set_friend_menu_open.set(None);
                                            set_context_menu_open.set(Some(db_key_click.clone()));
                                        }
                                    }
                                >
                                    <span class=format!("size-2 rounded-full shrink-0 {dot}")></span>
                                    <span class=move || tab_label_class(is_active(), signals.config.compact_mode.get())>{full}</span>
                                    <Show when={move || unread.get() > 0}>
                                        <span class="min-w-4 h-4 px-1 rounded-full bg-error text-error-content text-[10px] font-bold leading-4 text-center">
                                            {move || if unread.get() > 99 { "99+".to_string() } else { unread.get().to_string() }}
                                        </span>
                                    </Show>
                                </button>

                                // 2. THE SETTINGS DROPDOWN MENU
                                <Show when=move || context_menu_open.get() == Some(db_key_drop.clone())>
                                    <Portal>
                                    <ul
                                        node_ref=tab_menu_ref
                                        class="fixed z-[100] menu p-3 shadow-2xl bg-base-300 rounded-box w-64 border border-base-content/10 space-y-3 cursor-default animate-in fade-in slide-in-from-top-2 duration-100"
                                        style=move || {
                                            let (x, y) = menu_pos.get();
                                            format!("top: {}px; left: min({}px, calc(100vw - 16.5rem));", y + 6, x)
                                        }
                                        on:click=move |ev| ev.stop_propagation() // Prevent clicks from closing the menu
                                    >
                                        <h3 class="text-[11px] font-black opacity-50 border-b border-base-content/10 pb-1.5 uppercase tracking-wider">
                                            {full} " 채널 설정"
                                        </h3>

                                        // --- ONLY FOR CUSTOM TAB: Channel filter selection ---
                                        <Show when=move || tab == Tab::Custom>
                                            <div class="space-y-1 mb-2">
                                                <span class="text-[10px] font-bold text-success">"표시할 채널 선택:"</span>
                                                {Channel::ALL.into_iter().map(|channel| {
                                                    let ch = channel.as_str().to_string();
                                                    let ch_clone = ch.clone();
                                                    view! {
                                                        <label class="label cursor-pointer flex justify-between px-1.5 py-0 hover:bg-base-content/10 rounded">
                                                            <span class="label-text text-[10px] font-bold">{channel.as_str()}</span>
                                                            <input type="checkbox" class="checkbox checkbox-xs checkbox-success"
                                                                checked=move || signals.config.custom_tab_filters.get().contains(&ch_clone)
                                                                on:change=move |ev| {
                                                                    let checked = event_target_checked(&ev);
                                                                    signals.config.set_custom_tab_filters.update(|f| {
                                                                        if checked { f.push(ch.clone()); }
                                                                        else { f.retain(|x| x != &ch); }
                                                                    });
                                                                    actions.save_config.dispatch(());
                                                                }
                                                            />
                                                        </label>
                                                    }
                                                }).collect_view()}
                                            </div>
                                        </Show>

                                        // --- MAX RAM LIMIT INPUT (Hidden for All and Custom since they aggregate dynamically) ---
                                        <Show when=move || matches!(tab, Tab::Channel(_))>
                                            <div class="flex items-center justify-between">
                                                <span class="text-xs font-bold text-base-content/80">"최대 메시지 유지:"</span>
                                                <input type="number" class="input input-xs input-bordered w-16 text-right font-mono bg-base-200 focus:border-success"
                                                    prop:value=move || signals.config.tab_limits.get().get(db_key).copied().unwrap_or_else(|| default_tab_limit(db_key)).to_string()
                                                    on:change=move |ev| {
                                                        let val = event_target_value(&ev).parse::<usize>().unwrap_or_else(|_| default_tab_limit(db_key));
                                                        signals.config.set_tab_limits.update(|map| { map.insert(db_key.to_string(), val); });
                                                        actions.save_config.dispatch(());
                                                    }
                                                />
                                            </div>
                                        </Show>

                                        // --- DISK LOGGING SAVE TOGGLE ---
                                        <Show when=move || has_archive_setting>
                                            <div class="form-control mt-1 pt-2 border-t border-base-content/5">
                                                <label class="label cursor-pointer p-0 hover:bg-transparent">
                                                    <span class="label-text text-xs font-bold text-success">"디스크 자동 저장"</span>
                                                    <input type="checkbox" class="checkbox checkbox-xs checkbox-success"
                                                        prop:checked=move || !signals.config.archive_ignored_channels.get().contains(&db_key.to_string())
                                                        on:change=move |ev| {
                                                            let is_checked = event_target_checked(&ev);
                                                            signals.config.set_archive_ignored_channels.update(|list| {
                                                                if is_checked {
                                                                    // Enable saving = Remove from the ignored list
                                                                    list.retain(|c| c != db_key);
                                                                } else {
                                                                    // Disable saving = Add to the ignored list
                                                                    if !list.contains(&db_key.to_string()) { list.push(db_key.to_string()); }
                                                                }
                                                            });
                                                            actions.save_config.dispatch(());
                                                        }
                                                    />
                                                </label>
                                            </div>
                                        </Show>

                                        // --- HIDE THE TAB (the (+) button brings it back) ---
                                        <button
                                            class="btn btn-ghost btn-xs w-full justify-start text-error disabled:text-base-content/30"
                                            disabled=move || shown_tabs(&signals.config.nav_tabs.get(), false).len() <= 1
                                            title=move || if shown_tabs(&signals.config.nav_tabs.get(), false).len() <= 1 { "마지막 탭은 숨길 수 없습니다" } else { "＋ 버튼으로 다시 추가할 수 있습니다" }
                                            on:click=move |_| {
                                                let mut hidden = false;
                                                signals.config.set_nav_tabs.update(|list| hidden = hide_tab(list, tab));
                                                if hidden {
                                                    set_context_menu_open.set(None);
                                                    actions.save_config.dispatch(());
                                                }
                                            }
                                        >
                                            "탭 숨기기"
                                        </button>
                                    </ul>
                                    </Portal>
                                </Show>
                            </div>
                        }.into_any()
                    }).collect_view()
                }}

                // --- (+): add a hidden tab back, or open a friend's tab ---
                <div class="relative flex items-center h-full shrink-0">
                    <button
                        node_ref=add_btn_ref
                        class="relative h-7 w-7 rounded-md text-sm font-bold text-base-content/50 hover:text-base-content hover:bg-base-content/5 disabled:opacity-30 disabled:hover:bg-transparent"
                        title="탭 추가"
                        on:click=move |ev| {
                            // Under the pointer: the menu is clamped to the window in its style.
                            set_add_menu_pos.set((ev.client_x() - 12, ev.client_y() + 10));
                            set_add_refused.set(false);
                            set_add_menu_open.update(|open| *open = !*open);
                        }
                    >
                        "＋"
                        <Show when=move || { signals.chat.conversations.with(|lists| signals.config.friend_tabs.with(|open| outside_unread(lists, open))) > 0 }>
                            <span
                                class="absolute top-0 right-0 min-w-3.5 h-3.5 px-0.5 rounded-full bg-error text-error-content text-[9px] font-bold leading-[14px] text-center"
                                title="탭이 없는 친구의 읽지 않은 메시지"
                            >
                                {move || friend_view::count_text(signals.chat.conversations.with(|lists| signals.config.friend_tabs.with(|open| outside_unread(lists, open))))}
                            </span>
                        </Show>
                    </button>
                </div>
            </div>
            <AddMenu
                open=add_menu_open
                pos=add_menu_pos
                menu_ref=add_menu_ref
                refused=add_refused
                on_channel=Callback::new(move |tab: Tab| {
                    signals.config.set_nav_tabs.update(|list| show_tab(list, tab));
                    set_add_menu_open.set(false);
                    open_tab(tab);
                })
                on_friend=Callback::new(move |(own, friend, name): (u64, u64, String)| open_friend(own, friend, name))
            />
            <FriendTabMenu
                open=Signal::derive(move || friend_menu_open.get().is_some())
                pos=menu_pos
                menu_ref=friend_menu_ref
                on_close=Callback::new(move |_| {
                    if let Some((own, friend)) = friend_menu_open.get_untracked() {
                        close_friend(own, friend);
                    }
                })
            />

            // ==========================================
            // CENTER: GLOBAL SEARCH PALETTE
            // ==========================================
            <div
                node_ref=search_container_ref
                class=move || format!(
                    "absolute left-1/2 -translate-x-1/2 top-full mt-2 p-1.5 bg-base-300 border border-base-content/10 rounded-lg shadow-2xl z-50 transition-all duration-200 origin-top {}",
                    if is_search_open.get() { "opacity-100 scale-100 pointer-events-auto" } else { "opacity-0 scale-95 pointer-events-none" }
                )
            >
                <div class="flex items-center gap-1">
                    <input type="text" placeholder="대화 검색 (Ctrl+F)..."
                        node_ref=search_input_ref
                        class="input input-xs input-bordered w-64 bg-base-200 text-xs focus:outline-none focus:border-success"
                        prop:value=move || signals.chat.search_term.get()
                        on:input=move |ev| signals.chat.set_search_term.set(event_target_value(&ev))
                        on:keydown=move |ev| {
                            if ev.key() == "Escape" {
                                set_is_search_open.set(false);
                            }
                        }
                    />
                    <button class="btn btn-ghost btn-xs btn-circle text-base-content/50 hover:text-error"
                        on:click=move |_| {
                            signals.chat.set_search_term.set("".to_string());
                            set_is_search_open.set(false);
                        }>
                        "✕"
                    </button>
                </div>
            </div>

            // --- RIGHT: search, cheat sheet, favorites, pin, then the folded tools
            //     (normal mode) or expand + close (compact mode). Every button is a
            //     title-bar sized `NavButton`, so expand sits where the title bar's
            //     compact button is. ---
            <div class="relative z-10 flex items-center h-full ml-auto shrink-0" data-tauri-no-drag>
                <NavButton title="대화 검색 (Ctrl+F)" button_ref=search_btn_ref
                    active=Signal::derive(move || !signals.chat.search_term.get().is_empty())
                    on_click=toggle_search>
                    {icon(icons::SEARCH, "size-4")}
                </NavButton>
                <NavButton title="직업 · 던전 이름 (일본어 / 한국어)" on_click=open_cheatsheet>
                    {icon(icons::BOOK, "size-4")}
                </NavButton>
                <NavButton title="자주 쓰는 메시지" on_click=open_favorites>
                    {icon(icons::STAR, "size-4")}
                </NavButton>
                <NavButton title="항상 위에 표시" on_click=toggle_pin
                    active=Signal::derive(move || signals.config.always_on_top.get())>
                    <span class=move || if signals.config.always_on_top.get() { "block" } else { "block rotate-45 opacity-60" }>{icon(icons::PIN, "size-4")}</span>
                </NavButton>

                <Show
                    when=move || signals.config.compact_mode.get()
                    fallback=move || view! {
                        // The tools are always folded behind one button: they open
                        // below the bar, so they never cover the tabs.
                        <div class="relative h-full"
                            on:mouseenter=move |_| set_is_controls_open.set(true)
                            on:mouseleave=move |_| set_is_controls_open.set(false)
                        >
                            <NavButton title="도구" button_ref=folder_btn_ref
                                active=is_controls_open
                                on_click=move |_| set_is_controls_open.set(true)>
                                {icon(icons::MORE, "size-4")}
                            </NavButton>

                            <div
                                node_ref=controls_container_ref
                                class=move || if is_controls_open.get() {
                                    "absolute right-0 top-full pt-1 z-[55]"
                                } else {
                                    "hidden"
                                }
                            >
                                <ToolsMenu signals=signals actions=actions />
                            </div>
                        </div>
                    }
                >
                    <NavButton title="컴팩트 모드 끄기"
                        on_click=move |_| {
                            signals.config.set_compact_mode.set(false);
                            actions.save_config.dispatch(());
                        }>
                        {icon(icons::EXPAND, "size-4")}
                    </NavButton>
                    <button class=WINDOW_BUTTON_CLOSE title="닫기"
                        on:click=move |_| { spawn_local(async { let _ = call(&CloseWindow {}).await; }); }>
                        {icon(icons::CLOSE, "size-4")}
                    </button>
                </Show>
            </div>
        </nav>
    }
}

/// The folded tools -- opacity, clear history, settings -- under the bar's `…` button.
#[component]
fn ToolsMenu(signals: AppSignals, actions: AppActions) -> impl IntoView {
    view! {
        <div class="flex items-center gap-1 bg-base-300 p-1 rounded-lg shadow-2xl border border-white/10 animate-in fade-in duration-150">
            <div class="relative group flex items-center justify-center">
                <div class="tooltip tooltip-bottom" data-tip="Background Opacity">
                    <button class="btn btn-ghost btn-sm btn-square text-base-content/60 hover:text-base-content">
                        {icon(icons::CONTRAST, "size-4")}
                    </button>
                </div>
                <div class="absolute top-full right-1/2 translate-x-1/2 pt-1.5 z-50 opacity-0 pointer-events-none group-hover:opacity-100 group-hover:pointer-events-auto transition-all duration-200">
                    <div class="bg-base-300 border border-base-content/10 rounded-lg shadow-xl p-3 w-32 flex flex-col gap-2 items-center cursor-default">
                        <span class="text-[9px] font-black text-success uppercase tracking-widest opacity-80">
                            {move || format!("투명도: {:.0}%", signals.config.overlay_opacity.get() * 100.0)}
                        </span>
                        <input type="range" min="0.0" max="1.0" step="0.05"
                            class="range range-xs range-success w-full"
                            prop:value=move || signals.config.overlay_opacity.get().to_string()
                            on:input=move |ev| {
                                let val = event_target_value(&ev).parse::<f32>().unwrap_or(0.85);
                                signals.config.set_overlay_opacity.set(val);
                            }
                            on:change=move |ev| {
                                let val = event_target_value(&ev).parse::<f32>().unwrap_or(0.85);
                                signals.config.set_overlay_opacity.set(val);
                                actions.save_config.dispatch(());
                            }
                        />
                    </div>
                </div>
            </div>

            <div class="tooltip tooltip-bottom" data-tip="Clear History">
                <button class="btn btn-ghost btn-sm btn-square text-base-content/60 hover:text-base-content hover:!text-error"
                    on:click=move |_| { actions.clear_history.dispatch(()); }>
                    {icon(icons::TRASH, "size-4")}
                </button>
            </div>

            <div class="tooltip tooltip-bottom" data-tip="Settings">
                <button class="btn btn-ghost btn-sm btn-square text-base-content/60 hover:text-base-content" aria-label="Settings" on:click=move |_| signals.ui.set_show_settings.set(true)>
                    {icon(icons::GEAR, "size-4")}
                </button>
            </div>
        </div>
    }
}
