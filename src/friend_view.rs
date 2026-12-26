//! Friend tabs, pure: the tab's text form, opening and closing, the (+) list with its order,
//! search and groups, and the count on (+). Host-tested; the components only wire signals.
//! Nothing here holds a message text.

use crate::chat_view::Tab;
use crate::ui_types::{Channel, ChatMessage};
use resonance_types::{Conversation, ConversationList, FriendTab, MAX_FRIEND_TABS};

/// The name of a friend whose name is not known.
pub const UNKNOWN_NAME: &str = "이름 미확인";
/// From this many entries the (+) list gets a search box (a placeholder).
pub const SEARCH_FROM: usize = 9;
/// The line on a friend tab that has no message yet.
pub const EMPTY_LINE: &str = "SRchat을 켠 뒤에 주고받은 메시지만 표시됩니다";
/// The line that stands where the message box would be on a friend tab.
pub const NO_SEND_LINE: &str = "친구에게 보내기는 아직 지원하지 않습니다";
/// The refusal when a 21st friend tab is asked for.
pub const FULL_LINE: &str = "친구 탭은 최대 20개까지 열 수 있습니다";

const PREFIX: &str = "FRIEND:";

/// A friend tab as `active_tab` stores it: `FRIEND:<own>:<friend>`.
pub fn tab_text(own: u64, friend: u64) -> String {
    format!("{PREFIX}{own}:{friend}")
}

/// The two IDs of a stored friend tab; anything else (`FRIEND:`, `FRIEND:10`, `FRIEND:x:20`,
/// `친구`, an ID of 0) is no friend tab.
pub fn parse_tab(text: &str) -> Option<(u64, u64)> {
    let rest = text.strip_prefix(PREFIX)?;
    let (own, friend) = rest.split_once(':')?;
    let (own, friend) = (own.parse::<u64>().ok()?, friend.parse::<u64>().ok()?);
    (own != 0 && friend != 0).then_some((own, friend))
}

/// What opening a friend tab did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opened {
    New,
    AlreadyOpen,
    Full,
}

/// Opens the tab for `own` and `friend` (at the end of the list); the same friend twice is one
/// tab, and the 21st is refused.
pub fn open(tabs: &mut Vec<FriendTab>, own: u64, friend: u64, name: &str) -> Opened {
    if tabs
        .iter()
        .any(|t| t.own_uid == own && t.friend_uid == friend)
    {
        return Opened::AlreadyOpen;
    }
    if tabs.len() >= MAX_FRIEND_TABS {
        return Opened::Full;
    }
    tabs.push(FriendTab {
        own_uid: own,
        friend_uid: friend,
        name: name.to_owned(),
    });
    Opened::New
}

/// Closes a friend tab; whether it was open.
pub fn close(tabs: &mut Vec<FriendTab>, own: u64, friend: u64) -> bool {
    let before = tabs.len();
    tabs.retain(|t| !(t.own_uid == own && t.friend_uid == friend));
    tabs.len() != before
}

/// The tab to show after `closed` leaves `bar` (the bar as it was, `closed` in it): the one on
/// its left, else the one on its right.
pub fn after_close(bar: &[Tab], closed: Tab) -> Option<Tab> {
    let at = bar.iter().position(|t| *t == closed)?;
    at.checked_sub(1)
        .and_then(|left| bar.get(left))
        .or_else(|| bar.get(at + 1))
        .copied()
}

/// What a friend tab is called: the conversation's name, else the saved one, else
/// [`UNKNOWN_NAME`].
pub fn tab_name(conversation: Option<&Conversation>, saved: &FriendTab) -> String {
    conversation
        .and_then(|c| c.name.as_deref())
        .filter(|n| !n.is_empty())
        .or(Some(saved.name.as_str()).filter(|n| !n.is_empty()))
        .unwrap_or(UNKNOWN_NAME)
        .to_owned()
}

/// An unread count as shown: `99+` above 99.
pub fn count_text(n: u64) -> String {
    if n > 99 {
        "99+".to_owned()
    } else {
        n.to_string()
    }
}

/// One row of the (+) list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub own_uid: u64,
    pub friend_uid: u64,
    pub name: String,
    pub online: Option<bool>,
    pub unread: u64,
    pub pinned: bool,
    pub last_time: u64,
}

/// One character's rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub own_uid: u64,
    /// The character's name, [`UNKNOWN_NAME`] while it is not known.
    pub heading: String,
    pub entries: Vec<Entry>,
}

/// The (+) list: [`groups`](Self::groups) after the search, and how many entries there were
/// before it (the search box shows from [`SEARCH_FROM`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AddList {
    pub groups: Vec<Group>,
    pub total: usize,
}

impl AddList {
    pub fn show_search(&self) -> bool {
        self.total >= SEARCH_FROM
    }

    /// Headings only when two or more characters have a conversation to show.
    pub fn show_headings(&self) -> bool {
        self.groups.len() >= 2
    }
}

/// The conversations the (+) list offers: those with a message, not blocked, not open already;
/// newest first (a pin is a mark, not a place); `search` keeps the names that hold it
/// (case-insensitive). One group for each character.
pub fn add_list(lists: &[ConversationList], open: &[FriendTab], search: &str) -> AddList {
    let needle = search.trim().to_lowercase();
    let mut out = AddList::default();
    for list in lists {
        let mut entries: Vec<Entry> = list
            .conversations
            .iter()
            .filter(|c| {
                c.last_id > 0
                    && !c.blocked
                    && !open
                        .iter()
                        .any(|t| t.own_uid == c.own_uid && t.friend_uid == c.friend_uid)
            })
            .map(|c| Entry {
                own_uid: c.own_uid,
                friend_uid: c.friend_uid,
                name: c
                    .name
                    .clone()
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| UNKNOWN_NAME.to_owned()),
                online: c.online,
                unread: c.unread(),
                pinned: c.pinned,
                last_time: c.last_time,
            })
            .collect();
        out.total += entries.len();
        entries.retain(|e| needle.is_empty() || e.name.to_lowercase().contains(&needle));
        entries.sort_by_key(|e| (std::cmp::Reverse(e.last_time), e.friend_uid));
        if !entries.is_empty() {
            out.groups.push(Group {
                own_uid: list.own_uid,
                heading: list
                    .own_name
                    .clone()
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| UNKNOWN_NAME.to_owned()),
                entries,
            });
        }
    }
    out
}

/// Unread messages from friends who have no open tab and are not blocked: the red number on (+).
pub fn outside_unread(lists: &[ConversationList], open: &[FriendTab]) -> u64 {
    lists
        .iter()
        .flat_map(|l| &l.conversations)
        .filter(|c| {
            !c.blocked
                && !open
                    .iter()
                    .any(|t| t.own_uid == c.own_uid && t.friend_uid == c.friend_uid)
        })
        .map(Conversation::unread)
        .sum()
}

/// The conversation of a friend tab, if the lists hold it.
pub fn find<'a>(lists: &'a [ConversationList], own: u64, friend: u64) -> Option<&'a Conversation> {
    lists
        .iter()
        .filter(|l| l.own_uid == own)
        .flat_map(|l| &l.conversations)
        .find(|c| c.friend_uid == friend)
}

/// Keeps the saved names of the open tabs up to date with the conversations; whether any
/// changed (the settings are then saved).
pub fn refresh_names(tabs: &mut [FriendTab], lists: &[ConversationList]) -> bool {
    let mut changed = false;
    for tab in tabs.iter_mut() {
        let name = find(lists, tab.own_uid, tab.friend_uid)
            .and_then(|c| c.name.as_deref())
            .filter(|n| !n.is_empty());
        if let Some(name) = name.filter(|n| *n != tab.name) {
            tab.name = name.to_owned();
            changed = true;
        }
    }
    changed
}

/// A `conversations-changed` event: that character's whole list replaces the one held (or
/// joins the others).
pub fn apply_event(held: &mut Vec<ConversationList>, list: ConversationList) {
    match held.iter_mut().find(|l| l.own_uid == list.own_uid) {
        Some(slot) => *slot = list,
        None => held.push(list),
    }
}

/// The `get_conversations` answer at start: it fills in characters the events have not brought
/// a list for, and never replaces one they have (an event is newer than the answer).
pub fn apply_start(held: &mut Vec<ConversationList>, answer: Vec<ConversationList>) {
    for list in answer {
        if !held.iter().any(|l| l.own_uid == list.own_uid) {
            held.push(list);
        }
    }
}

/// The seen number to send for the active tab, if any: `(own, friend, number)`. Only for a
/// friend tab, only once something armed it (the tab was clicked or chosen by the shortcut, a
/// message arrived in it, or the list came back to the bottom: **not** by a restored tab at
/// start), only while the list is at the bottom, and only when the newest number is above the
/// one already seen.
pub fn should_mark(
    tab: Tab,
    lists: &[ConversationList],
    armed: bool,
    at_bottom: bool,
) -> Option<(u64, u64, u64)> {
    let Tab::Friend(own, friend) = tab else {
        return None;
    };
    if !armed || !at_bottom {
        return None;
    }
    let c = find(lists, own, friend)?;
    (c.last_id > c.seen_id.unwrap_or(0)).then_some((own, friend, c.last_id))
}

/// The friend my own friend line went to; `None` for any other line, and for a line of mine
/// whose own ID or target is not known.
pub fn sent_to(m: &ChatMessage) -> Option<u64> {
    (m.channel == Channel::Friend && m.own_uid != 0 && m.uid == m.own_uid && m.target_uid != 0)
        .then_some(m.target_uid)
}

/// What a row shows as the sender: the nickname, except on 전체 and the custom tab, where my own
/// whisper says who it went to: `나 → 이름`.
pub fn row_name(m: &ChatMessage, tab: Tab, lists: &[ConversationList]) -> String {
    match (tab, sent_to(m)) {
        (Tab::All | Tab::Custom, Some(friend)) => {
            let name = find(lists, m.own_uid, friend)
                .and_then(|c| c.name.as_deref())
                .filter(|n| !n.is_empty())
                .unwrap_or(UNKNOWN_NAME);
            format!("나 → {name}")
        }
        _ => m.nickname.clone(),
    }
}

/// Whether opening `tab` by a click or the tab shortcut arms the seen number: a friend tab does.
/// A tab restored at start does not go through here, so its unread count stays.
pub fn arms_seen(tab: Tab) -> bool {
    tab.is_friend()
}

/// The tab the title bar's compact button switches to, or `None` to keep the active one: the
/// system tab and a friend tab stay; any other goes to the custom tab.
pub fn compact_switch(active: &str) -> Option<Tab> {
    match Tab::parse(active) {
        Some(Tab::System | Tab::Friend(..)) => None,
        _ => Some(Tab::Custom),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Invented IDs and names. My characters: 10 (Mina) and 11 (Rio); friends 20 to 30.
    fn conv(
        own: u64,
        friend: u64,
        name: Option<&str>,
        last_id: u64,
        last_time: u64,
    ) -> Conversation {
        Conversation {
            own_uid: own,
            friend_uid: friend,
            name: name.map(str::to_owned),
            last_id,
            last_time,
            read_id: Some(0),
            ..Default::default()
        }
    }
    fn list(
        own: u64,
        own_name: Option<&str>,
        conversations: Vec<Conversation>,
    ) -> ConversationList {
        ConversationList {
            own_uid: own,
            own_name: own_name.map(str::to_owned),
            conversations,
        }
    }
    fn tab(own: u64, friend: u64) -> FriendTab {
        FriendTab {
            own_uid: own,
            friend_uid: friend,
            name: format!("saved{friend}"),
        }
    }
    fn friends(l: &AddList) -> Vec<(u64, u64)> {
        l.groups
            .iter()
            .flat_map(|g| g.entries.iter().map(|e| (e.own_uid, e.friend_uid)))
            .collect()
    }

    #[test]
    fn a_friend_tab_reads_and_prints_the_same() {
        assert_eq!(tab_text(10, 20), "FRIEND:10:20");
        assert_eq!(parse_tab("FRIEND:10:20"), Some((10, 20)));
        assert_eq!(Tab::parse("FRIEND:10:20"), Some(Tab::Friend(10, 20)));
        assert_eq!(Tab::Friend(10, 20).stored(), "FRIEND:10:20");
    }

    #[test]
    fn these_are_no_friend_tab() {
        for text in [
            "FRIEND:",
            "FRIEND:10",
            "FRIEND:x:20",
            "친구",
            "FRIEND:10:20:30",
            "FRIEND:0:20",
            "FRIEND:10:0",
            "",
        ] {
            assert_eq!(parse_tab(text), None, "{text:?}");
            assert_eq!(Tab::parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn the_same_friend_twice_is_one_tab_and_the_21st_is_refused() {
        let mut tabs = Vec::new();
        assert_eq!(open(&mut tabs, 10, 20, "Amber"), Opened::New);
        assert_eq!(open(&mut tabs, 10, 20, "Amber"), Opened::AlreadyOpen);
        assert_eq!(tabs.len(), 1);
        // The same friend with my other character is another tab.
        assert_eq!(open(&mut tabs, 11, 20, "Amber"), Opened::New);
        for friend in 100..118 {
            assert_eq!(open(&mut tabs, 10, friend, "x"), Opened::New);
        }
        assert_eq!(tabs.len(), MAX_FRIEND_TABS);
        assert_eq!(open(&mut tabs, 10, 999, "x"), Opened::Full);
        assert_eq!(tabs.len(), MAX_FRIEND_TABS);
        // An open one is still "already open" at the limit, not "full".
        assert_eq!(open(&mut tabs, 10, 20, "Amber"), Opened::AlreadyOpen);
    }

    #[test]
    fn tabs_stay_in_the_order_they_were_opened_and_close_by_their_ids() {
        let mut tabs = Vec::new();
        open(&mut tabs, 10, 22, "c");
        open(&mut tabs, 10, 20, "a");
        open(&mut tabs, 10, 21, "b");
        assert!(close(&mut tabs, 10, 20));
        assert!(!close(&mut tabs, 10, 20));
        let ids: Vec<u64> = tabs.iter().map(|t| t.friend_uid).collect();
        assert_eq!(ids, [22, 21]);
    }

    #[test]
    fn closing_the_active_tab_goes_left_and_the_first_goes_right() {
        let bar = [
            Tab::All,
            Tab::Custom,
            Tab::Friend(10, 20),
            Tab::Friend(10, 21),
            Tab::System,
        ];
        assert_eq!(
            after_close(&bar, Tab::Friend(10, 21)),
            Some(Tab::Friend(10, 20))
        );
        assert_eq!(after_close(&bar, Tab::Friend(10, 20)), Some(Tab::Custom));
        assert_eq!(
            after_close(&[Tab::Friend(10, 20), Tab::All], Tab::Friend(10, 20)),
            Some(Tab::All)
        );
        assert_eq!(after_close(&[Tab::All], Tab::Friend(10, 20)), None);
    }

    #[test]
    fn a_tab_is_named_by_the_conversation_then_the_saved_name_then_unknown() {
        let c = conv(10, 20, Some("Amber"), 1, 1);
        let saved = tab(10, 20);
        assert_eq!(tab_name(Some(&c), &saved), "Amber");
        assert_eq!(tab_name(Some(&conv(10, 20, None, 1, 1)), &saved), "saved20");
        assert_eq!(tab_name(None, &saved), "saved20");
        let nameless = FriendTab {
            name: String::new(),
            ..saved
        };
        assert_eq!(tab_name(None, &nameless), UNKNOWN_NAME);
    }

    #[test]
    fn counts_above_99_read_99_plus() {
        assert_eq!(count_text(7), "7");
        assert_eq!(count_text(99), "99");
        assert_eq!(count_text(100), "99+");
    }

    #[test]
    fn the_list_is_newest_first_although_an_older_one_is_pinned() {
        let mut old = conv(10, 20, Some("Amber"), 3, 100);
        old.pinned = true;
        let lists = [list(
            10,
            Some("Mina"),
            vec![
                old,
                conv(10, 21, Some("Bea"), 5, 300),
                conv(10, 22, Some("Cy"), 4, 200),
            ],
        )];
        let got = add_list(&lists, &[], "");
        assert_eq!(friends(&got), [(10, 21), (10, 22), (10, 20)]);
        assert!(got.groups[0].entries[2].pinned, "the pin stays as a mark");
    }

    #[test]
    fn blocked_empty_and_open_conversations_are_left_out() {
        let mut blocked = conv(10, 20, Some("Amber"), 3, 100);
        blocked.blocked = true;
        let lists = [list(
            10,
            None,
            vec![
                blocked,
                conv(10, 21, Some("Bea"), 0, 0),
                conv(10, 22, Some("Cy"), 4, 200),
                conv(10, 23, Some("Dov"), 4, 150),
            ],
        )];
        let got = add_list(&lists, &[tab(10, 22)], "");
        assert_eq!(friends(&got), [(10, 23)]);
        // Open for my other character only: still listed for this one.
        let got = add_list(&lists, &[tab(11, 22)], "");
        assert_eq!(friends(&got), [(10, 22), (10, 23)]);
    }

    #[test]
    fn the_search_matches_a_part_of_a_name_in_any_case() {
        let lists = [list(
            10,
            None,
            vec![
                conv(10, 20, Some("Amber"), 1, 1),
                conv(10, 21, Some("Bea"), 1, 2),
                conv(10, 22, None, 1, 3),
            ],
        )];
        assert_eq!(friends(&add_list(&lists, &[], "mB")), [(10, 20)]);
        assert_eq!(friends(&add_list(&lists, &[], "zzz")), []);
        assert_eq!(friends(&add_list(&lists, &[], "미확인")), [(10, 22)]);
        // The box is decided by the list before the search.
        assert_eq!(add_list(&lists, &[], "zzz").total, 3);
        assert!(!add_list(&lists, &[], "").show_search());
    }

    #[test]
    fn the_search_box_shows_from_nine_entries() {
        let many = (0..9)
            .map(|i| conv(10, 20 + i, Some("n"), 1, 1 + i))
            .collect();
        let lists = [list(10, None, many)];
        assert!(add_list(&lists, &[], "").show_search());
        assert!(
            !add_list(&lists, &[tab(10, 20)], "").show_search(),
            "8 are left to list"
        );
    }

    #[test]
    fn two_characters_make_two_groups_and_one_makes_no_heading() {
        let lists = [
            list(10, Some("Mina"), vec![conv(10, 20, Some("Amber"), 1, 5)]),
            list(11, None, vec![conv(11, 21, Some("Bea"), 1, 6)]),
            list(12, Some("Ghost"), vec![conv(12, 22, Some("Cy"), 0, 0)]),
        ];
        let got = add_list(&lists, &[], "");
        assert!(got.show_headings());
        let headings: Vec<_> = got.groups.iter().map(|g| g.heading.as_str()).collect();
        assert_eq!(
            headings,
            ["Mina", UNKNOWN_NAME],
            "a character with nothing to list has no group"
        );
        let one = add_list(&lists[..1], &[], "");
        assert!(!one.show_headings());
    }

    #[test]
    fn the_count_on_plus_leaves_out_open_tabs_and_blocked_friends() {
        let mut a = conv(10, 20, Some("Amber"), 9, 100);
        a.read_id = Some(4); // 5 unread
        let mut b = conv(10, 21, Some("Bea"), 9, 100);
        b.read_id = Some(7); // 2 unread, but open
        let mut c = conv(10, 22, Some("Cy"), 9, 100);
        c.blocked = true; // 9 unread, blocked
        c.read_id = Some(0);
        let mut d = conv(11, 20, Some("Amber"), 9, 100);
        d.seen_id = Some(8); // 1 unread; the same friend with my other character counts
        let lists = [list(10, None, vec![a, b, c]), list(11, None, vec![d])];
        assert_eq!(outside_unread(&lists, &[tab(10, 21)]), 6);
        assert_eq!(outside_unread(&lists, &[]), 8);
    }

    #[test]
    fn find_reads_one_conversation_of_one_character() {
        let lists = [
            list(10, None, vec![conv(10, 20, Some("Amber"), 1, 1)]),
            list(11, None, vec![conv(11, 20, Some("Other"), 1, 1)]),
        ];
        assert_eq!(
            find(&lists, 11, 20).and_then(|c| c.name.as_deref()),
            Some("Other")
        );
        assert!(find(&lists, 10, 99).is_none());
    }

    #[test]
    fn an_event_before_the_start_answer_wins_for_that_character_only() {
        let mut held = Vec::new();
        // The event for character 10 arrives first, with a newer message.
        apply_event(
            &mut held,
            list(10, Some("Mina"), vec![conv(10, 20, Some("Amber"), 9, 90)]),
        );
        // The start answer, older, has both characters.
        apply_start(
            &mut held,
            vec![
                list(10, None, vec![conv(10, 20, Some("Amber"), 4, 40)]),
                list(11, Some("Rio"), vec![conv(11, 21, Some("Bea"), 2, 20)]),
            ],
        );
        assert_eq!(find(&held, 10, 20).map(|c| c.last_id), Some(9));
        assert_eq!(find(&held, 11, 21).map(|c| c.last_id), Some(2));
        // A later event replaces that character's whole list.
        apply_event(&mut held, list(10, None, vec![]));
        assert!(find(&held, 10, 20).is_none());
        assert_eq!(held.len(), 2);
    }

    #[test]
    fn the_seen_number_is_sent_only_when_armed_at_the_bottom_and_behind() {
        let mut c = conv(10, 20, Some("Amber"), 9, 90);
        c.read_id = Some(4);
        let lists = [list(10, None, vec![c.clone()])];
        let tab = Tab::Friend(10, 20);
        assert_eq!(should_mark(tab, &lists, true, true), Some((10, 20, 9)));
        // A tab restored at start is not armed: messages that came while SRchat was off stay counted.
        assert_eq!(should_mark(tab, &lists, false, true), None);
        // Scrolled up: not seen yet.
        assert_eq!(should_mark(tab, &lists, true, false), None);
        // Already seen up to the newest.
        c.seen_id = Some(9);
        assert_eq!(
            should_mark(tab, &[list(10, None, vec![c])], true, true),
            None
        );
        // Not a friend tab, or a conversation the lists do not hold.
        assert_eq!(should_mark(Tab::All, &lists, true, true), None);
        assert_eq!(should_mark(Tab::Friend(10, 99), &lists, true, true), None);
        assert_eq!(should_mark(Tab::Friend(11, 20), &lists, true, true), None);
    }

    #[test]
    fn opening_a_friend_tab_by_hand_arms_the_seen_number_and_no_other_tab_does() {
        assert!(arms_seen(Tab::Friend(10, 20)));
        assert!(!arms_seen(Tab::All));
        assert!(!arms_seen(Tab::Custom));
        assert!(!arms_seen(Tab::System));
    }

    #[test]
    fn a_saved_name_follows_the_conversation_but_never_becomes_empty() {
        let lists = [list(
            10,
            None,
            vec![conv(10, 20, Some("Amber"), 1, 1), conv(10, 21, None, 1, 1)],
        )];
        let mut tabs = vec![tab(10, 20), tab(10, 21), tab(10, 22)];
        assert!(refresh_names(&mut tabs, &lists));
        let names: Vec<_> = tabs.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["Amber", "saved21", "saved22"]);
        assert!(!refresh_names(&mut tabs, &lists), "nothing left to change");
    }

    fn my_whisper(target: u64) -> ChatMessage {
        ChatMessage {
            channel: Channel::Friend,
            uid: 10,
            own_uid: 10,
            target_uid: target,
            nickname: "Mina".into(),
            ..Default::default()
        }
    }

    #[test]
    fn my_own_line_says_who_it_went_to_on_the_all_and_custom_tabs_only() {
        let lists = [list(10, None, vec![conv(10, 20, Some("Amber"), 1, 1)])];
        let m = my_whisper(20);
        assert_eq!(sent_to(&m), Some(20));
        assert_eq!(row_name(&m, Tab::All, &lists), "나 → Amber");
        assert_eq!(row_name(&m, Tab::Custom, &lists), "나 → Amber");
        // On the friend's own tab, and on a channel tab, it is the nickname as ever.
        assert_eq!(row_name(&m, Tab::Friend(10, 20), &lists), "Mina");
        assert_eq!(row_name(&m, Tab::Channel(Channel::World), &lists), "Mina");
        // A friend not in the lists yet.
        assert_eq!(
            row_name(&my_whisper(99), Tab::All, &lists),
            format!("나 → {UNKNOWN_NAME}")
        );
    }

    #[test]
    fn only_my_own_friend_lines_with_a_target_are_sent_lines() {
        let theirs = ChatMessage {
            uid: 20,
            target_uid: 10,
            ..my_whisper(10)
        };
        assert_eq!(sent_to(&theirs), None);
        let no_own = ChatMessage {
            own_uid: 0,
            ..my_whisper(20)
        };
        assert_eq!(sent_to(&no_own), None);
        let no_target = my_whisper(0);
        assert_eq!(sent_to(&no_target), None);
        let world = ChatMessage {
            channel: Channel::World,
            ..my_whisper(20)
        };
        assert_eq!(sent_to(&world), None);
        assert_eq!(row_name(&theirs, Tab::All, &[]), theirs.nickname);
    }

    #[test]
    fn the_compact_button_keeps_a_friend_tab_and_the_system_tab() {
        assert_eq!(compact_switch("FRIEND:10:20"), None);
        assert_eq!(compact_switch("시스템"), None);
        assert_eq!(compact_switch("전체"), Some(Tab::Custom));
        assert_eq!(compact_switch("길드"), Some(Tab::Custom));
    }
}
