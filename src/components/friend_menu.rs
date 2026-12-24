//! The friend part of the tab bar: one friend's tab, its right-click menu, and the 친구 part of
//! the (+) list. The model (order, names, counts, search) is `friend_view`; this only wires it.

use crate::chat_view::{hidden_tabs, relative_time, Tab};
use crate::friend_view::{self, add_list, count_text, tab_name, tab_text, Entry, FULL_LINE};
use crate::store::AppSignals;
use leptos::html::Div;
use leptos::portal::Portal;
use leptos::prelude::*;

/// The first letter of a name (what a tab that is not active shows when the bar is narrow).
fn first_letter(name: &str) -> String {
    name.chars().next().map(String::from).unwrap_or_default()
}

/// One friend's tab: a dot (green: online), the name, its unread count and a close button. A
/// click opens it, a middle click or × closes it, the right button opens its menu.
#[component]
pub fn FriendTabButton(
    own: u64,
    friend: u64,
    on_open: Callback<()>,
    on_close: Callback<()>,
    on_menu: Callback<(i32, i32)>,
) -> impl IntoView {
    let signals = use_context::<AppSignals>().expect("AppSignals missing");
    let text = tab_text(own, friend);
    let id = format!("tab-{}", text.replace(':', "-"));
    let is_active = {
        let text = text.clone();
        Memo::new(move |_| signals.config.active_tab.get() == text)
    };
    let conversation = Memo::new(move |_| {
        signals
            .chat
            .conversations
            .with(|lists| friend_view::find(lists, own, friend).cloned())
    });
    let name = Memo::new(move |_| {
        let saved = signals.config.friend_tabs.with(|tabs| {
            tabs.iter()
                .find(|t| t.own_uid == own && t.friend_uid == friend)
                .cloned()
                .unwrap_or_default()
        });
        tab_name(conversation.get().as_ref(), &saved)
    });
    let unread = Memo::new(move |_| conversation.get().map_or(0, |c| c.unread()));
    let online = Memo::new(move |_| conversation.get().and_then(|c| c.online) == Some(true));
    let compact = signals.config.compact_mode;
    view! {
        <div class="relative flex items-center h-full shrink-0">
            <button
                id=id
                title=move || name.get()
                class=move || format!(
                    "flex items-center gap-1.5 h-7 px-2.5 rounded-md text-xs whitespace-nowrap transition-colors {}",
                    if is_active.get() { "bg-base-100 shadow-sm font-bold text-base-content" } else { "font-medium text-base-content/60 hover:text-base-content hover:bg-base-content/5" }
                )
                on:click=move |_| on_open.run(())
                on:mousedown=move |ev| if ev.button() == 1 { ev.prevent_default() }
                on:auxclick=move |ev| if ev.button() == 1 {
                    ev.prevent_default();
                    on_close.run(());
                }
                on:contextmenu=move |ev| {
                    ev.prevent_default();
                    on_menu.run((ev.client_x(), ev.client_y()));
                }
            >
                <span
                    class=move || format!(
                        "size-2 rounded-full shrink-0 {}",
                        if online.get() { "bg-success" } else { "bg-base-content/30" }
                    )
                    title=move || if online.get() { "접속 중" } else { "" }
                ></span>
                // The whole name when this tab is active or the bar is wide; else its first letter.
                <span class=move || if is_active.get() { "" } else if compact.get() { "hidden" } else { "hidden @min-[760px]:inline" }>
                    {move || name.get()}
                </span>
                <span class=move || if is_active.get() { "hidden" } else if compact.get() { "inline" } else { "@min-[760px]:hidden" }>
                    {move || first_letter(&name.get())}
                </span>
                <Show when=move || { unread.get() > 0 }>
                    <span class="min-w-4 h-4 px-1 rounded-full bg-error text-error-content text-[10px] font-bold leading-4 text-center">
                        {move || count_text(unread.get())}
                    </span>
                </Show>
                <span
                    class="ml-0.5 size-4 leading-4 text-center rounded-full text-base-content/40 hover:text-error hover:bg-base-content/10"
                    title="탭 닫기"
                    on:click=move |ev| {
                        ev.stop_propagation();
                        on_close.run(());
                    }
                >
                    "×"
                </span>
            </button>
        </div>
    }
}

/// The right-click menu of a friend tab: close it. In a `Portal`, so the scrolling strip does
/// not cut it off.
#[component]
pub fn FriendTabMenu(
    #[prop(into)] open: Signal<bool>,
    pos: ReadSignal<(i32, i32)>,
    menu_ref: NodeRef<Div>,
    on_close: Callback<()>,
) -> impl IntoView {
    view! {
        <Show when=move || open.get()>
            <Portal>
                <div
                    node_ref=menu_ref
                    class="fixed z-[100] bg-base-300 border border-base-content/10 rounded-box shadow-2xl p-1 min-w-[110px] animate-in fade-in zoom-in-95 duration-100"
                    style=move || {
                        let (x, y) = pos.get();
                        format!("top: {}px; left: min({}px, calc(100vw - 7.5rem));", y + 6, x)
                    }
                    on:click=move |ev| ev.stop_propagation()
                >
                    <button
                        class="btn btn-ghost btn-xs w-full justify-start text-error"
                        on:click=move |_| on_close.run(())
                    >
                        "탭 닫기"
                    </button>
                </div>
            </Portal>
        </Show>
    }
}

/// One conversation of the (+) list: dot, name, pin mark, time and unread count.
#[component]
fn FriendEntry(entry: Entry, on_pick: Callback<(u64, u64, String)>) -> impl IntoView {
    let signals = use_context::<AppSignals>().expect("AppSignals missing");
    let (own, friend, name) = (entry.own_uid, entry.friend_uid, entry.name.clone());
    let last_time = entry.last_time;
    view! {
        <li>
            <button
                class="flex items-center gap-2 text-xs"
                on:click=move |_| on_pick.run((own, friend, name.clone()))
            >
                <span class=format!(
                    "size-2 rounded-full shrink-0 {}",
                    if entry.online == Some(true) { "bg-success" } else { "bg-base-content/30" }
                )></span>
                <span class="truncate flex-1 text-left">{entry.name.clone()}</span>
                {entry.pinned.then(|| view! { <span title="고정" class="opacity-60">"📌"</span> })}
                <span class="text-[10px] opacity-50 tabular-nums">
                    {move || relative_time(last_time, signals.chat.current_time.get())}
                </span>
                {(entry.unread > 0).then(|| view! {
                    <span class="min-w-4 h-4 px-1 rounded-full bg-error text-error-content text-[10px] font-bold leading-4 text-center">
                        {count_text(entry.unread)}
                    </span>
                })}
            </button>
        </li>
    }
}

/// The menu the (+) button opens: the hidden channel tabs, then 친구 -- the conversations that
/// have no tab, newest first, in one group for each character when there are two or more.
#[component]
pub fn AddMenu(
    #[prop(into)] open: Signal<bool>,
    pos: ReadSignal<(i32, i32)>,
    menu_ref: NodeRef<Div>,
    on_channel: Callback<Tab>,
    on_friend: Callback<(u64, u64, String)>,
    /// Set by the caller when a friend tab was refused (the limit).
    refused: ReadSignal<bool>,
) -> impl IntoView {
    let signals = use_context::<AppSignals>().expect("AppSignals missing");
    let (search, set_search) = signal(String::new());
    let list = Memo::new(move |_| {
        signals.chat.conversations.with(|lists| {
            signals
                .config
                .friend_tabs
                .with(|open| add_list(lists, open, &search.get()))
        })
    });
    view! {
        <Show when=move || open.get()>
            <Portal>
                <div
                    node_ref=menu_ref
                    class="fixed z-[100] bg-base-300 border border-base-content/10 rounded-box shadow-2xl p-1.5 w-56 max-h-[70vh] overflow-y-auto animate-in fade-in zoom-in-95 duration-100"
                    style=move || {
                        let (x, y) = pos.get();
                        format!("top: {}px; left: min({}px, calc(100vw - 14.5rem));", y + 4, x)
                    }
                    on:click=move |ev| ev.stop_propagation()
                >
                    <ul class="menu menu-xs p-0">
                        <Show when=move || !hidden_tabs(&signals.config.nav_tabs.get()).is_empty()>
                            <li class="menu-title text-[10px] px-2 py-1">"탭 추가"</li>
                            {move || hidden_tabs(&signals.config.nav_tabs.get()).into_iter().map(|tab| view! {
                                <li>
                                    <button class="flex items-center gap-2 text-xs" on:click=move |_| on_channel.run(tab)>
                                        <span class=format!("size-2 rounded-full shrink-0 {}", tab.dot_class())></span>
                                        {tab.label()}
                                    </button>
                                </li>
                            }).collect_view()}
                        </Show>
                        <li class="menu-title text-[10px] px-2 py-1">"친구"</li>
                        <Show when=move || refused.get()>
                            <li class="px-2 py-1 text-[10px] text-error">{FULL_LINE}</li>
                        </Show>
                        <Show when=move || list.get().show_search()>
                            <li class="px-1 pb-1">
                                <input
                                    type="text"
                                    placeholder="이름 검색"
                                    class="input input-xs input-bordered w-full"
                                    prop:value=move || search.get()
                                    on:input=move |ev| set_search.set(event_target_value(&ev))
                                />
                            </li>
                        </Show>
                        <Show
                            when=move || !list.get().groups.is_empty()
                            fallback=move || view! {
                                <li class="px-2 py-1 text-[10px] opacity-50">
                                    {move || if list.get().total == 0 { "주고받은 대화가 없습니다" } else { "검색 결과가 없습니다" }}
                                </li>
                            }
                        >
                            {move || {
                                let list = list.get();
                                let headings = list.show_headings();
                                list.groups.into_iter().map(|group| view! {
                                    {headings.then(|| view! {
                                        <li class="menu-title text-[10px] px-2 pt-1.5 pb-0.5 normal-case">{group.heading.clone()}</li>
                                    })}
                                    {group.entries.into_iter().map(|entry| view! {
                                        <FriendEntry entry=entry on_pick=on_friend />
                                    }).collect_view()}
                                }).collect_view()
                            }}
                        </Show>
                    </ul>
                </div>
            </Portal>
        </Show>
    }
}
