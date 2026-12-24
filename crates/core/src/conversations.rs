//! The book of whisper conversations: who each of my characters talks with, the newest message's
//! number and time, the last read number, pinned. Pure: the app feeds it what the pipeline read
//! and writes it to `friends.json`.
//!
//! **It holds no message text and logs nothing**: IDs, names, numbers and times only. A message
//! reaches it as numbers ([`Line`]); the file is [`Book::to_json`].
//!
//! Unread is the newest number minus the last read number (`Conversation::unread`). Numbers
//! never go down, except when a new list replaces them.

use crate::protocol::conversations::{Change, Entry, ReadMark};
use crate::protocol::world::Social;
use resonance_types::{Conversation, ConversationList};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// Most conversations kept for one character (a placeholder, not Kade's number).
pub const MAX_PER_CHARACTER: usize = 500;
/// How long a name that arrives before its conversation waits for it to join (a placeholder: 60 s).
pub const SOCIAL_WAIT: Duration = Duration::from_secs(60);
/// Most names waiting for a conversation (a placeholder).
pub const MAX_WAITING: usize = 64;
/// The shortest time between two writes of the file (a placeholder).
pub const SAVE_EVERY: Duration = Duration::from_secs(5);
const FILE_VERSION: u64 = 1;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Stored {
    name: Option<String>,
    last_id: u64,
    last_time: u64,
    read_id: Option<u64>,
    /// SRchat's own seen number: never goes down, survives a new list.
    seen_id: Option<u64>,
    pinned: bool,
    /// From the world connection; kept in memory only, never written to the file.
    level: Option<u32>,
    online: Option<bool>,
}

type Character = BTreeMap<u64, Stored>;

/// A message as numbers: what a live friend line tells the book.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Line<'a> {
    pub own: u64,
    pub friend: u64,
    pub number: u64,
    pub time: u64,
    /// The sender's name when the friend sent it.
    pub friend_name: Option<&'a str>,
    /// I sent it: that reads the conversation up to its number.
    pub from_me: bool,
}

/// What the capture learned about one character's conversations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    pub own: u64,
    pub input: Input,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    List(Vec<Entry>),
    Change(Change),
    Read(ReadMark),
    /// A live friend line, as numbers: `friend_name` is the sender's name when the friend sent it.
    Line {
        friend: u64,
        number: u64,
        time: u64,
        friend_name: Option<String>,
        from_me: bool,
        /// My character's own name, when I sent the line.
        own_name: Option<String>,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Book {
    characters: BTreeMap<u64, Character>,
    /// My characters' names, from their own chat lines (kept when a character has no
    /// conversation).
    own_names: BTreeMap<u64, String>,
    /// Names of people not in any conversation yet, and when they came.
    waiting: Vec<(Social, Instant)>,
}

/// The order of a character's conversations: pinned, newest message, ID.
fn order(character: &Character) -> Vec<u64> {
    let mut ids: Vec<u64> = character.keys().copied().collect();
    ids.sort_by_key(|id| {
        let c = &character[id];
        (
            std::cmp::Reverse(c.pinned),
            std::cmp::Reverse(c.last_time),
            *id,
        )
    });
    ids
}

fn trim(character: &mut Character) {
    if character.len() > MAX_PER_CHARACTER {
        for id in order(character).into_iter().skip(MAX_PER_CHARACTER) {
            character.remove(&id);
        }
    }
}

fn name_of(entry: &Entry) -> Option<String> {
    let latest = entry.latest.as_ref()?;
    (latest.sender == entry.friend)
        .then(|| latest.sender_name.clone())
        .flatten()
}

impl Book {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.characters.is_empty() && self.own_names.is_empty()
    }

    pub fn clear(&mut self) {
        self.characters.clear();
        self.own_names.clear();
    }

    /// Runs `f` on a character (made if absent); whether it changed.
    fn change(&mut self, own: u64, f: impl FnOnce(&mut Character)) -> bool {
        if own == 0 {
            return false;
        }
        let before = self.characters.get(&own).cloned();
        let character = self.characters.entry(own).or_default();
        f(character);
        trim(character);
        if character.is_empty() {
            // A character with nothing in it is not kept (nor written to the file).
            self.characters.remove(&own);
            return before.is_some();
        }
        before.as_ref() != Some(character)
    }

    /// A new list replaces the character's conversations, read marks and order; a conversation
    /// it does not hold is removed. A name it does not give stays.
    pub fn apply_list(&mut self, own: u64, entries: &[Entry]) -> bool {
        self.change(own, |character| {
            let old = std::mem::take(character);
            for entry in entries {
                let latest = entry.latest.as_ref();
                character.insert(
                    entry.friend,
                    Stored {
                        name: name_of(entry)
                            .or_else(|| old.get(&entry.friend).and_then(|o| o.name.clone())),
                        last_id: latest.map_or(0, |l| l.id),
                        last_time: latest.map_or(0, |l| l.time),
                        read_id: entry.read_id,
                        seen_id: old.get(&entry.friend).and_then(|o| o.seen_id),
                        pinned: entry.pinned,
                        level: old.get(&entry.friend).and_then(|o| o.level),
                        online: old.get(&entry.friend).and_then(|o| o.online),
                    },
                );
            }
        })
    }

    /// A conversation added, updated or removed. Numbers do not go down.
    pub fn apply_change(&mut self, own: u64, change: &Change) -> bool {
        match change {
            Change::Removed(friend) => {
                if !self
                    .characters
                    .get(&own)
                    .is_some_and(|c| c.contains_key(friend))
                {
                    return false;
                }
                self.change(own, |character| {
                    character.remove(friend);
                })
            }
            Change::Upsert(entry) => self.change(own, |character| {
                let stored = character.entry(entry.friend).or_default();
                if let Some(latest) = &entry.latest {
                    if latest.id >= stored.last_id {
                        stored.last_id = latest.id;
                        stored.last_time = latest.time;
                    }
                }
                if let Some(name) = name_of(entry) {
                    stored.name = Some(name);
                }
                if let Some(read) = entry.read_id {
                    stored.read_id = Some(stored.read_id.map_or(read, |r| r.max(read)));
                }
                stored.pinned = entry.pinned;
            }),
        }
    }

    /// A read mark: accepted only for a conversation this character has and a number not above
    /// its newest; an older one changes nothing.
    pub fn apply_read(&mut self, own: u64, mark: ReadMark) -> bool {
        let known = self
            .characters
            .get(&own)
            .and_then(|c| c.get(&mark.friend))
            .is_some_and(|s| mark.read_id <= s.last_id);
        known
            && self.change(own, |character| {
                if let Some(stored) = character.get_mut(&mark.friend) {
                    stored.read_id =
                        Some(stored.read_id.map_or(mark.read_id, |r| r.max(mark.read_id)));
                }
            })
    }

    /// My character's name, from a line it sent. Whether the book changed.
    pub fn apply_own_name(&mut self, own: u64, name: &str) -> bool {
        if own == 0 || name.is_empty() || self.own_names.get(&own).is_some_and(|n| n == name) {
            return false;
        }
        self.own_names.insert(own, name.to_owned());
        true
    }

    /// SRchat's own seen number for a conversation: it never goes down. Nothing for a
    /// conversation the book does not have. Whether the book changed.
    pub fn apply_seen(&mut self, own: u64, friend: u64, number: u64) -> bool {
        let known = self
            .characters
            .get(&own)
            .is_some_and(|c| c.contains_key(&friend));
        known
            && self.change(own, |character| {
                if let Some(stored) = character.get_mut(&friend) {
                    stored.seen_id = Some(stored.seen_id.map_or(number, |s| s.max(number)));
                }
            })
    }

    /// A live friend line. My own line reads the conversation up to its number.
    pub fn apply_line(&mut self, line: Line) -> bool {
        if line.friend == 0 || line.number == 0 {
            return false;
        }
        self.change(line.own, |character| {
            let stored = character.entry(line.friend).or_default();
            if line.number >= stored.last_id {
                stored.last_id = line.number;
                stored.last_time = line.time;
            }
            if let Some(name) = line.friend_name.filter(|n| !n.is_empty()) {
                stored.name = Some(name.to_owned());
            }
            if line.from_me {
                stored.read_id = Some(stored.read_id.map_or(line.number, |r| r.max(line.number)));
            }
        })
    }

    /// What the world connection says about one person: the name, level and online state go to
    /// every character that has them in its conversations. Someone in none of them is kept
    /// for [`SOCIAL_WAIT`] in case a conversation with them joins (see [`settle`](Self::settle)),
    /// then forgotten. Whether the book changed.
    pub fn apply_social(&mut self, social: &Social, now: Instant) -> bool {
        let owners: Vec<u64> = self
            .characters
            .iter()
            .filter(|(_, c)| c.contains_key(&social.id))
            .map(|(own, _)| *own)
            .collect();
        if owners.is_empty() {
            self.waiting.retain(|(s, at)| {
                s.id != social.id && now.saturating_duration_since(*at) < SOCIAL_WAIT
            });
            if self.waiting.len() >= MAX_WAITING {
                self.waiting.remove(0);
            }
            self.waiting.push((social.clone(), now));
            return false;
        }
        let mut changed = false;
        for own in owners {
            changed |= self.change(own, |character| {
                if let Some(stored) = character.get_mut(&social.id) {
                    stored.name = Some(social.name.clone());
                    stored.level = social.level.or(stored.level);
                    stored.online = Some(social.online);
                }
            });
        }
        changed
    }

    /// Hands the waiting names to conversations that have joined since, and forgets the ones
    /// that waited too long. Whether the book changed.
    pub fn settle(&mut self, now: Instant) -> bool {
        self.waiting
            .retain(|(_, at)| now.saturating_duration_since(*at) < SOCIAL_WAIT);
        let mut changed = false;
        for (social, at) in std::mem::take(&mut self.waiting) {
            if self.characters.values().any(|c| c.contains_key(&social.id)) {
                changed |= self.apply_social(&social, at);
            } else {
                self.waiting.push((social, at));
            }
        }
        changed
    }

    /// Applies what the capture learned; whether the book changed.
    pub fn apply(&mut self, update: &Update) -> bool {
        let own = update.own;
        match &update.input {
            Input::List(entries) => self.apply_list(own, entries),
            Input::Change(change) => self.apply_change(own, change),
            Input::Read(mark) => self.apply_read(own, *mark),
            Input::Line {
                friend,
                number,
                time,
                friend_name,
                from_me,
                own_name,
            } => {
                let named = own_name
                    .as_deref()
                    .is_some_and(|name| self.apply_own_name(own, name));
                let lined = self.apply_line(Line {
                    own,
                    friend: *friend,
                    number: *number,
                    time: *time,
                    friend_name: friend_name.as_deref(),
                    from_me: *from_me,
                });
                named || lined
            }
        }
    }

    /// One character's conversations in order; `is_blocked` flags the friends on the block list.
    pub fn list(&self, own: u64, is_blocked: impl Fn(u64) -> bool) -> ConversationList {
        let conversations = self
            .characters
            .get(&own)
            .map_or_else(Vec::new, |character| {
                order(character)
                    .into_iter()
                    .map(|friend| {
                        let s = &character[&friend];
                        Conversation {
                            own_uid: own,
                            friend_uid: friend,
                            name: s.name.clone(),
                            last_id: s.last_id,
                            last_time: s.last_time,
                            read_id: s.read_id,
                            seen_id: s.seen_id,
                            pinned: s.pinned,
                            online: s.online,
                            level: s.level,
                            blocked: is_blocked(friend),
                        }
                    })
                    .collect()
            });
        ConversationList {
            own_uid: own,
            own_name: self.own_names.get(&own).cloned(),
            conversations,
        }
    }

    /// Every character's list.
    pub fn lists(&self, is_blocked: impl Fn(u64) -> bool + Copy) -> Vec<ConversationList> {
        self.characters
            .keys()
            .map(|own| self.list(*own, is_blocked))
            .collect()
    }

    /// The `friends.json` text: IDs, names, numbers, times, pinned. Never a message text.
    pub fn to_json(&self) -> String {
        let characters: serde_json::Map<String, Value> = self
            .characters
            .iter()
            .map(|(own, character)| {
                let rows: Vec<Value> = order(character)
                    .into_iter()
                    .map(|friend| {
                        let s = &character[&friend];
                        json!({
                            "friendUid": friend, "name": s.name, "lastId": s.last_id,
                            "lastTime": s.last_time, "readId": s.read_id, "seenId": s.seen_id,
                            "pinned": s.pinned,
                        })
                    })
                    .collect();
                (own.to_string(), Value::Array(rows))
            })
            .collect();
        let names: serde_json::Map<String, Value> = self
            .own_names
            .iter()
            .map(|(own, name)| (own.to_string(), json!(name)))
            .collect();
        json!({ "version": FILE_VERSION, "characters": characters, "names": names }).to_string()
    }

    /// Reads `friends.json`; any other shape is an error (the caller sets the file aside).
    pub fn from_json(text: &str) -> Result<Self, String> {
        let root: Value = serde_json::from_str(text).map_err(|_| "not JSON".to_string())?;
        if root["version"].as_u64() != Some(FILE_VERSION) {
            return Err("unknown version".into());
        }
        let characters = root["characters"].as_object().ok_or("no characters")?;
        let mut book = Self::new();
        for (own, rows) in characters {
            let own: u64 = own.parse().map_err(|_| "bad character ID")?;
            let mut character = Character::new();
            for row in rows.as_array().ok_or("no rows")? {
                let friend = row["friendUid"].as_u64().ok_or("no friend ID")?;
                character.insert(
                    friend,
                    Stored {
                        name: row["name"].as_str().map(str::to_owned),
                        last_id: row["lastId"].as_u64().ok_or("no number")?,
                        last_time: row["lastTime"].as_u64().ok_or("no time")?,
                        read_id: row["readId"].as_u64(),
                        seen_id: row["seenId"].as_u64(),
                        pinned: row["pinned"].as_bool().ok_or("no pinned")?,
                        ..Stored::default()
                    },
                );
            }
            trim(&mut character);
            if own != 0 && !character.is_empty() {
                book.characters.insert(own, character);
            }
        }
        // Optional: a file written before has none.
        if let Some(names) = root["names"].as_object() {
            for (own, name) in names {
                if let (Ok(own), Some(name)) = (own.parse::<u64>(), name.as_str()) {
                    if own != 0 && !name.is_empty() {
                        book.own_names.insert(own, name.to_owned());
                    }
                }
            }
        }
        Ok(book)
    }
}

/// What the app keeps: the book and when its file is due.
#[derive(Debug, Default)]
pub struct Store {
    pub book: Book,
    pub gate: SaveGate,
}

/// When to write the file: at most every [`SAVE_EVERY`], and a change made inside that window
/// still gets written once it has passed (the caller asks again on its next turn).
#[derive(Debug, Default)]
pub struct SaveGate {
    dirty: bool,
    last: Option<Instant>,
}

impl SaveGate {
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    /// `true` when the file should be written now (and counts it as written).
    pub fn due(&mut self, now: Instant) -> bool {
        let ready = self
            .last
            .is_none_or(|last| now.saturating_duration_since(last) >= SAVE_EVERY);
        if self.dirty && ready {
            self.dirty = false;
            self.last = Some(now);
            return true;
        }
        false
    }

    /// At exit: write whatever is waiting, whatever the window.
    pub fn flush(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::conversations::Latest;

    // Invented IDs. My characters are 10 and 11; friends are 20, 21, 22.
    fn latest(id: u64, time: u64, sender: u64, receiver: u64) -> Latest {
        Latest {
            id,
            time,
            sender,
            sender_name: Some(format!("name{sender}")),
            receiver,
        }
    }
    fn entry(friend: u64, read: Option<u64>, pinned: bool, last: Option<Latest>) -> Entry {
        Entry {
            friend,
            read_id: read,
            pinned,
            latest: last,
        }
    }
    fn none(_: u64) -> bool {
        false
    }
    fn conv(book: &Book, own: u64, friend: u64) -> Conversation {
        book.list(own, none)
            .conversations
            .into_iter()
            .find(|c| c.friend_uid == friend)
            .unwrap()
    }
    fn friends(book: &Book, own: u64) -> Vec<u64> {
        book.list(own, none)
            .conversations
            .iter()
            .map(|c| c.friend_uid)
            .collect()
    }

    fn sample() -> Book {
        let mut book = Book::new();
        book.apply_list(
            10,
            &[
                entry(20, Some(3), false, Some(latest(4, 100, 20, 10))),
                entry(21, Some(7), true, Some(latest(7, 50, 10, 21))),
                entry(22, None, false, None),
            ],
        );
        book
    }

    #[test]
    fn the_seen_number_never_goes_down_and_survives_a_new_list() {
        let mut book = sample(); // 20: last 4, read 3
        assert!(book.apply_seen(10, 20, 4));
        assert_eq!(conv(&book, 10, 20).unread(), 0);
        assert!(
            !book.apply_seen(10, 20, 2),
            "an older number changes nothing"
        );
        assert_eq!(conv(&book, 10, 20).seen_id, Some(4));
        // A new list with the read number 3 keeps the seen number.
        book.apply_list(
            10,
            &[entry(20, Some(3), false, Some(latest(9, 200, 20, 10)))],
        );
        let c = conv(&book, 10, 20);
        assert_eq!((c.seen_id, c.unread()), (Some(4), 5));
        assert!(
            !book.apply_seen(10, 99, 5),
            "an unknown conversation is ignored"
        );
        assert!(
            !book.apply_seen(11, 20, 5),
            "another character's is another book"
        );
    }

    #[test]
    fn a_file_without_seen_ids_loads_and_one_with_them_keeps_them_without_a_text() {
        let old = r#"{"version":1,"characters":{"10":[{"friendUid":20,"name":null,"lastId":4,"lastTime":9,"readId":3,"pinned":false}]}}"#;
        let mut book = Book::from_json(old).unwrap();
        assert_eq!(conv(&book, 10, 20).seen_id, None);
        book.apply_seen(10, 20, 4);
        let text = book.to_json();
        assert!(text.contains(r#""seenId":4"#), "{text}");
        let back = Book::from_json(&text).unwrap();
        assert_eq!(conv(&back, 10, 20).seen_id, Some(4));
    }

    #[test]
    fn my_own_line_names_my_character_and_the_name_is_in_the_file() {
        let mut book = sample();
        let line = |own_name: Option<&str>| Update {
            own: 10,
            input: Input::Line {
                friend: 20,
                number: 5,
                time: 300,
                friend_name: None,
                from_me: true,
                own_name: own_name.map(str::to_owned),
            },
        };
        assert_eq!(book.list(10, none).own_name, None);
        assert!(book.apply(&line(Some("Mina"))));
        assert_eq!(book.list(10, none).own_name.as_deref(), Some("Mina"));
        // The same name again changes nothing about the name (the line itself is old news).
        assert!(!book.apply(&line(Some("Mina"))));
        let back = Book::from_json(&book.to_json()).unwrap();
        assert_eq!(back.list(10, none).own_name.as_deref(), Some("Mina"));
        // A file written before has no names.
        let old = r#"{"version":1,"characters":{}}"#;
        assert!(Book::from_json(old).unwrap().is_empty());
    }

    fn social(id: u64, name: &str, level: u32, online: bool) -> Social {
        Social {
            id,
            name: name.into(),
            level: Some(level),
            online,
        }
    }

    #[test]
    fn a_name_level_and_online_state_reach_the_conversation() {
        let mut book = sample();
        let t = Instant::now();
        assert!(book.apply_social(&social(22, "Amber", 60, true), t));
        let c = conv(&book, 10, 22);
        assert_eq!(c.name.as_deref(), Some("Amber"));
        assert_eq!((c.level, c.online), (Some(60), Some(true)));
        // Nothing else of the conversation moved.
        assert_eq!((c.last_id, c.pinned), (0, false));
        assert_eq!(conv(&book, 10, 20).online, None);
    }

    #[test]
    fn a_friend_going_from_offline_to_online_is_a_change_and_the_same_state_is_not() {
        let mut book = sample();
        let t = Instant::now();
        assert!(book.apply_social(&social(20, "Amber", 60, false), t));
        assert_eq!(conv(&book, 10, 20).online, Some(false));
        assert!(!book.apply_social(&social(20, "Amber", 60, false), t));
        assert!(book.apply_social(&social(20, "Amber", 60, true), t));
        assert_eq!(conv(&book, 10, 20).online, Some(true));
    }

    #[test]
    fn the_world_name_replaces_a_name_read_from_a_message() {
        let mut book = sample();
        assert_eq!(conv(&book, 10, 20).name.as_deref(), Some("name20"));
        book.apply_social(&social(20, "Amber", 60, true), Instant::now());
        assert_eq!(conv(&book, 10, 20).name.as_deref(), Some("Amber"));
    }

    #[test]
    fn a_person_in_every_character_s_list_is_updated_in_each() {
        let mut book = sample();
        book.apply_list(11, &[entry(20, None, false, None)]);
        assert!(book.apply_social(&social(20, "Amber", 60, true), Instant::now()));
        assert_eq!(conv(&book, 10, 20).online, Some(true));
        assert_eq!(conv(&book, 11, 20).online, Some(true));
    }

    #[test]
    fn a_person_not_in_the_list_is_not_kept() {
        let mut book = sample();
        let t = Instant::now();
        assert!(!book.apply_social(&social(99, "Stranger", 5, true), t));
        assert_eq!(friends(&book, 10), vec![21, 20, 22]);
        assert!(!book.to_json().contains("Stranger"));
        // Too late: the conversation joins after the wait.
        book.apply_line(Line {
            own: 10,
            friend: 99,
            number: 1,
            time: 5,
            friend_name: None,
            from_me: true,
        });
        book.settle(t + SOCIAL_WAIT + Duration::from_secs(1));
        assert_eq!(conv(&book, 10, 99).name, None);
        assert_eq!(conv(&book, 10, 99).online, None);
    }

    #[test]
    fn a_person_who_joins_within_the_wait_gets_the_name() {
        let mut book = sample();
        let t = Instant::now();
        assert!(!book.apply_social(&social(99, "Birch", 5, true), t));
        book.apply_line(Line {
            own: 10,
            friend: 99,
            number: 1,
            time: 5,
            friend_name: None,
            from_me: true,
        });
        assert!(book.settle(t + Duration::from_secs(59)));
        let c = conv(&book, 10, 99);
        assert_eq!(c.name.as_deref(), Some("Birch"));
        assert_eq!((c.level, c.online), (Some(5), Some(true)));
        // Used once: a second settle changes nothing.
        assert!(!book.settle(t + Duration::from_secs(59)));
    }

    #[test]
    fn the_waiting_names_are_few() {
        let mut book = Book::new();
        let t = Instant::now();
        for id in 100..100 + (MAX_WAITING as u64) * 3 {
            book.apply_social(&social(id, "x", 1, true), t);
        }
        assert_eq!(book.waiting.len(), MAX_WAITING);
    }

    #[test]
    fn a_new_list_keeps_the_level_and_the_online_state() {
        let mut book = sample();
        book.apply_social(&social(20, "Amber", 60, true), Instant::now());
        book.apply_list(10, &[entry(20, Some(4), false, None)]);
        let c = conv(&book, 10, 20);
        assert_eq!(
            (c.name.as_deref(), c.level, c.online),
            (Some("Amber"), Some(60), Some(true))
        );
    }

    #[test]
    fn online_and_level_are_never_written_to_the_file() {
        let mut book = sample();
        book.apply_social(&social(20, "Amber", 60, true), Instant::now());
        let json = book.to_json();
        assert!(json.contains("Amber"));
        assert!(!json.contains("online") && !json.contains("level"));
        let again = Book::from_json(&json).unwrap();
        assert_eq!(conv(&again, 10, 20).online, None);
    }

    #[test]
    fn a_list_gives_unread_pinned_and_names() {
        let book = sample();
        assert_eq!(conv(&book, 10, 20).unread(), 1);
        assert_eq!(conv(&book, 10, 20).name.as_deref(), Some("name20"));
        assert_eq!(conv(&book, 10, 21).unread(), 0);
        // My own message names me, not the friend.
        assert_eq!(conv(&book, 10, 21).name, None);
        assert!(conv(&book, 10, 21).pinned);
        // An entry with no message and no read number.
        let empty = conv(&book, 10, 22);
        assert_eq!((empty.last_id, empty.unread()), (0, 0));
    }

    #[test]
    fn the_order_is_pinned_then_newest_then_id() {
        let mut book = sample();
        assert_eq!(friends(&book, 10), vec![21, 20, 22]);
        book.apply_line(Line {
            own: 10,
            friend: 22,
            number: 1,
            time: 900,
            friend_name: None,
            from_me: false,
        });
        assert_eq!(friends(&book, 10), vec![21, 22, 20]);
    }

    #[test]
    fn a_change_updates_adds_and_removes() {
        let mut book = sample();
        assert!(book.apply_change(
            10,
            &Change::Upsert(entry(20, Some(3), false, Some(latest(5, 200, 20, 10))))
        ));
        assert_eq!(conv(&book, 10, 20).unread(), 2);
        assert!(book.apply_change(10, &Change::Upsert(entry(23, None, false, None))));
        assert_eq!(friends(&book, 10).len(), 4);
        assert!(book.apply_change(10, &Change::Removed(23)));
        assert!(!book.apply_change(10, &Change::Removed(23)));
        assert_eq!(friends(&book, 10).len(), 3);
    }

    #[test]
    fn a_new_list_replaces_marks_and_order_and_drops_what_it_lacks() {
        let mut book = sample();
        book.apply_list(
            10,
            &[entry(20, Some(1), false, Some(latest(2, 10, 20, 10)))],
        );
        assert_eq!(friends(&book, 10), vec![20]);
        // Numbers may go down here, and only here.
        assert_eq!(
            (conv(&book, 10, 20).last_id, conv(&book, 10, 20).unread()),
            (2, 1)
        );
        // The name it does not repeat stays.
        book.apply_list(
            10,
            &[entry(20, Some(2), false, Some(latest(2, 10, 10, 20)))],
        );
        assert_eq!(conv(&book, 10, 20).name.as_deref(), Some("name20"));
    }

    #[test]
    fn a_read_mark_clears_the_count_and_an_old_or_strange_one_changes_nothing() {
        let mut book = sample();
        assert!(book.apply_read(
            10,
            ReadMark {
                friend: 20,
                read_id: 4
            }
        ));
        assert_eq!(conv(&book, 10, 20).unread(), 0);
        let before = book.clone();
        // Older than what is known.
        assert!(!book.apply_read(
            10,
            ReadMark {
                friend: 20,
                read_id: 2
            }
        ));
        // Not a conversation of this character; another character's friend; above the newest.
        assert!(!book.apply_read(
            10,
            ReadMark {
                friend: 6,
                read_id: 1
            }
        ));
        assert!(!book.apply_read(
            11,
            ReadMark {
                friend: 20,
                read_id: 1
            }
        ));
        assert!(!book.apply_read(
            10,
            ReadMark {
                friend: 20,
                read_id: 99
            }
        ));
        assert_eq!(book, before);
    }

    #[test]
    fn an_unknown_read_number_counts_zero_and_a_mark_then_sets_it() {
        let mut book = Book::new();
        book.apply_line(Line {
            own: 10,
            friend: 20,
            number: 5,
            time: 9,
            friend_name: Some("Amber"),
            from_me: false,
        });
        assert_eq!(conv(&book, 10, 20).unread(), 0);
        assert!(book.apply_read(
            10,
            ReadMark {
                friend: 20,
                read_id: 3
            }
        ));
        assert_eq!(conv(&book, 10, 20).unread(), 2);
    }

    #[test]
    fn a_live_line_counts_and_my_own_line_reads_up_to_its_number() {
        let mut book = sample();
        let line = |number: u64, from_me: bool| Line {
            own: 10,
            friend: 20,
            number,
            time: 300 + number,
            friend_name: (!from_me).then_some("Amber"),
            from_me,
        };
        book.apply_line(line(5, false));
        book.apply_line(line(6, false));
        assert_eq!(conv(&book, 10, 20).unread(), 3);
        assert_eq!(conv(&book, 10, 20).name.as_deref(), Some("Amber"));
        book.apply_line(line(7, true));
        assert_eq!(conv(&book, 10, 20).unread(), 0);
        // An older line does not take the numbers back.
        book.apply_line(line(5, false));
        assert_eq!(conv(&book, 10, 20).last_id, 7);
    }

    #[test]
    fn two_characters_on_one_pc_are_kept_apart() {
        let mut book = sample();
        book.apply_list(11, &[entry(20, Some(0), false, Some(latest(9, 5, 20, 11)))]);
        assert_eq!(conv(&book, 11, 20).unread(), 9);
        assert_eq!(conv(&book, 10, 20).unread(), 1);
        book.apply_change(11, &Change::Removed(20));
        assert_eq!(friends(&book, 11), Vec::<u64>::new());
        assert_eq!(friends(&book, 10).len(), 3);
        assert_eq!(book.lists(none).len(), 1);
    }

    #[test]
    fn at_most_500_per_character_and_the_oldest_unpinned_go() {
        let mut book = Book::new();
        for friend in 1..=(MAX_PER_CHARACTER as u64 + 20) {
            book.apply_line(Line {
                own: 10,
                friend,
                number: 1,
                time: friend,
                friend_name: None,
                from_me: false,
            });
        }
        let ids = friends(&book, 10);
        assert_eq!(ids.len(), MAX_PER_CHARACTER);
        assert_eq!(ids[0], MAX_PER_CHARACTER as u64 + 20); // the newest
        assert!(!ids.contains(&1));
    }

    #[test]
    fn a_blocked_friend_stays_and_is_flagged_when_read() {
        let book = sample();
        let list = book.list(10, |uid| uid == 20);
        assert_eq!(list.conversations.len(), 3);
        let flags: Vec<_> = list
            .conversations
            .iter()
            .map(|c| (c.friend_uid, c.blocked))
            .collect();
        assert_eq!(flags, vec![(21, false), (20, true), (22, false)]);
    }

    #[test]
    fn the_file_round_trips_and_a_damaged_one_is_an_error() {
        let book = sample();
        let text = book.to_json();
        assert_eq!(Book::from_json(&text).unwrap(), book);
        assert!(Book::from_json("").is_err());
        assert!(Book::from_json("{").is_err());
        assert!(Book::from_json(r#"{"version":2,"characters":{}}"#).is_err());
        assert!(Book::from_json(r#"{"version":1,"characters":{"x":[]}}"#).is_err());
        assert!(Book::from_json(r#"{"version":1,"characters":{"10":[{"friendUid":1}]}}"#).is_err());
        assert_eq!(
            Book::from_json(&Book::new().to_json()).unwrap(),
            Book::new()
        );
    }

    #[test]
    fn the_file_holds_ids_names_numbers_and_no_more() {
        let value: Value = serde_json::from_str(&sample().to_json()).unwrap();
        let mut keys: Vec<_> = value["characters"]["10"][0]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        keys.sort();
        assert_eq!(
            keys,
            [
                "friendUid",
                "lastId",
                "lastTime",
                "name",
                "pinned",
                "readId",
                "seenId"
            ]
        );
    }

    #[test]
    fn nothing_is_logged_here() {
        // IDs, names and texts must not reach the log: the book and the parser never log.
        for source in [
            include_str!("conversations.rs"),
            include_str!("protocol/conversations.rs"),
        ] {
            let code = source.split("#[cfg(test)]").next().unwrap();
            assert!(!code.contains("log::") && !code.contains("println!"));
        }
    }

    #[test]
    fn the_file_is_written_at_most_every_five_seconds_and_at_exit() {
        let mut gate = SaveGate::default();
        let t0 = Instant::now();
        assert!(!gate.due(t0)); // nothing changed
        gate.mark_dirty();
        assert!(gate.due(t0));
        gate.mark_dirty();
        assert!(!gate.due(t0 + Duration::from_secs(4)));
        assert!(gate.due(t0 + Duration::from_secs(5)));
        gate.mark_dirty();
        assert!(gate.flush());
        assert!(!gate.flush());
    }
}
