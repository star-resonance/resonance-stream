//! The conversation list, its changes and the read marks, read off port 5003 by layout.
//!
//! A root is `0A <len> <message>`; the layouts below are the message (read off a capture, see
//! `docs/security_model.md` for what is kept). A chat message is `{1: number, 2: sender { 1: ID,
//! 2: name }, 3: time, 4: { 2: receiver ID, 3: text }}`; **the text is never read here**.
//!
//! | what | frame | message |
//! |------|-------|---------|
//! | the list | `0x8003` or `0x0003` | `{3: entry, 3: entry, ..}`, entry `{1: friend ID, 2: last read number, 3: pinned, 4: latest message}` |
//! | a change | `0x0002`, chat service, method 3 | `{2: entry}` (added or updated) or `{3: ID}` (removed) |
//! | a read mark | `0x0003` | `{1: friend ID, 2: last read number}` |
//! | the answer to a send | `0x0003` | `{3: the sent message, 4: cooldown end}` |
//!
//! Other replies look alike (`{3: {1: 405}}` is a list with one empty entry, `{1: 6, 2: 1}` a read
//! mark), so a reader accepts a shape only when it can tell it from them: a list needs a latest
//! message that names its entry's ID. A read mark is checked against the book by the caller.

use crate::protocol::decoder::{field_end, read_varint, Fields, Value};

const ROOT_TAG: u8 = 0x0A;

/// A conversation's newest message: no text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Latest {
    pub id: u64,
    /// Unix seconds.
    pub time: u64,
    pub sender: u64,
    pub sender_name: Option<String>,
    pub receiver: u64,
}

/// One conversation as the server states it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub friend: u64,
    pub read_id: Option<u64>,
    pub pinned: bool,
    pub latest: Option<Latest>,
}

/// What a conversation-changed frame says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// Added or updated.
    Upsert(Entry),
    Removed(u64),
}

/// `{1: friend ID, 2: last read number}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadMark {
    pub friend: u64,
    pub read_id: u64,
}

/// The message inside a root: `0A <len> <message>`, the length clamped to the bytes there.
fn message(root: &[u8]) -> Option<&[u8]> {
    if root.first() != Some(&ROOT_TAG) {
        return None;
    }
    let (len, read) = read_varint(&root[1..]);
    if read == 0 {
        return None;
    }
    let start = 1 + read;
    Some(&root[start..field_end(start, len, root.len())])
}

/// A chat message's number, sender, time and receiver. `None` unless it has a sender with an ID.
fn latest(block: &[u8]) -> Option<Latest> {
    let mut out = Latest {
        id: 0,
        time: 0,
        sender: 0,
        sender_name: None,
        receiver: 0,
    };
    for field in Fields::new(block) {
        match (field.number(), field.value) {
            (1, Value::Varint(n)) => out.id = n,
            (2, Value::Bytes(sender)) => {
                for f in Fields::new(sender) {
                    match (f.number(), f.value) {
                        (1, Value::Varint(n)) => out.sender = n,
                        (2, Value::Bytes(name)) => {
                            out.sender_name = std::str::from_utf8(name)
                                .ok()
                                .filter(|n| !n.is_empty())
                                .map(str::to_owned);
                        }
                        _ => {}
                    }
                }
            }
            (3, Value::Varint(n)) => out.time = n,
            (4, Value::Bytes(body)) => {
                for f in Fields::new(body) {
                    if let (2, Value::Varint(n)) = (f.number(), f.value) {
                        out.receiver = n;
                    }
                }
            }
            _ => {}
        }
    }
    (out.sender != 0).then_some(out)
}

/// An entry: `{1: friend ID, 2: last read number, 3: pinned, 4: latest message}`; `None` without a
/// varint ID.
fn entry(block: &[u8]) -> Option<Entry> {
    let mut out = Entry {
        friend: 0,
        read_id: None,
        pinned: false,
        latest: None,
    };
    for field in Fields::new(block) {
        match (field.number(), field.value) {
            (1, Value::Varint(n)) => out.friend = n,
            (2, Value::Varint(n)) => out.read_id = Some(n),
            (3, Value::Varint(n)) => out.pinned = n != 0,
            (4, Value::Bytes(l)) => out.latest = latest(l),
            _ => {}
        }
    }
    (out.friend != 0).then_some(out)
}

/// The list, when the root is one: every field 3 is an entry with an ID, and at least one entry
/// has a latest message whose sender or receiver is that entry's ID.
pub fn parse_list(root: &[u8]) -> Option<Vec<Entry>> {
    let mut entries = Vec::new();
    for field in Fields::new(message(root)?) {
        if field.number() != 3 {
            continue;
        }
        let Value::Bytes(block) = field.value else {
            return None;
        };
        entries.push(entry(block)?);
    }
    let proven = entries.iter().any(|e| {
        e.latest
            .as_ref()
            .is_some_and(|l| l.sender == e.friend || l.receiver == e.friend)
    });
    proven.then_some(entries)
}

/// A conversation-changed frame's root. Only for that frame: in a Return, `{3: n}` is something else.
pub fn parse_change(root: &[u8]) -> Option<Change> {
    for field in Fields::new(message(root)?) {
        match (field.number(), field.value) {
            (2, Value::Bytes(block)) => return entry(block).map(Change::Upsert),
            (3, Value::Varint(id)) if id != 0 => return Some(Change::Removed(id)),
            _ => {}
        }
    }
    None
}

/// A read mark's root. Whether the friend is known, and the number not above its last, is the
/// book's to check.
pub fn parse_read_mark(root: &[u8]) -> Option<ReadMark> {
    let (mut friend, mut read_id) = (None, None);
    for field in Fields::new(message(root)?) {
        match (field.number(), field.value) {
            (1, Value::Varint(n)) if n != 0 => friend = Some(n),
            (2, Value::Varint(n)) => read_id = Some(n),
            _ => {}
        }
    }
    Some(ReadMark {
        friend: friend?,
        read_id: read_id?,
    })
}

/// The sender's ID of the message an accepted send's answer carries: my own ID. The message must
/// have the whole chat shape (a sender, a time, a body), so that `{3: {1: 405}}` is not one.
pub fn parse_sent_sender(root: &[u8]) -> Option<u64> {
    for field in Fields::new(message(root)?) {
        if let (3, Value::Bytes(block)) = (field.number(), field.value) {
            let shaped =
                Fields::new(block).any(|f| f.number() == 4 && matches!(f.value, Value::Bytes(_)));
            return latest(block)
                .filter(|l| shaped && l.time != 0)
                .map(|l| l.sender);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    // Invented IDs: mine is 10; friends are 20, 21, 22.
    fn varint(mut n: u64) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let byte = (n & 0x7F) as u8;
            n >>= 7;
            if n == 0 {
                out.push(byte);
                return out;
            }
            out.push(byte | 0x80);
        }
    }
    fn int(field: u8, n: u64) -> Vec<u8> {
        let mut out = vec![field << 3];
        out.extend(varint(n));
        out
    }
    fn msg(field: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![(field << 3) | 2];
        out.extend(varint(body.len() as u64));
        out.extend_from_slice(body);
        out
    }
    fn root(message: &[u8]) -> Vec<u8> {
        let mut out = vec![ROOT_TAG];
        out.extend(varint(message.len() as u64));
        out.extend_from_slice(message);
        out
    }
    /// A chat message: number, sender (ID, name), time, receiver, text.
    fn chat(number: u64, sender: u64, name: &str, time: u64, receiver: u64) -> Vec<u8> {
        let mut who = int(1, sender);
        who.extend(msg(2, name.as_bytes()));
        who.extend(int(5, 60));
        let mut body = int(2, receiver);
        body.extend(msg(3, "an invented line".as_bytes()));
        let mut out = int(1, number);
        out.extend(msg(2, &who));
        out.extend(int(3, time));
        out.extend(msg(4, &body));
        out
    }
    fn entry(friend: u64, read: Option<u64>, pinned: bool, latest: Option<Vec<u8>>) -> Vec<u8> {
        let mut out = int(1, friend);
        if let Some(r) = read {
            out.extend(int(2, r));
        }
        if pinned {
            out.extend(int(3, 1));
        }
        if let Some(l) = latest {
            out.extend(msg(4, &l));
        }
        out
    }
    fn list_of(entries: &[Vec<u8>]) -> Vec<u8> {
        root(&entries.iter().flat_map(|e| msg(3, e)).collect::<Vec<_>>())
    }
    /// Two full entries (one pinned, one incoming, one of mine) and two empty ones.
    fn sample() -> Vec<u8> {
        list_of(&[
            entry(
                20,
                Some(3),
                true,
                Some(chat(4, 20, "Amber", 1_790_000_100, 10)),
            ),
            entry(
                21,
                Some(7),
                false,
                Some(chat(7, 10, "Me", 1_790_000_050, 21)),
            ),
            entry(22, None, false, None),
            entry(23, None, false, None),
        ])
    }

    #[test]
    fn a_list_has_full_and_empty_entries() {
        let got = parse_list(&sample()).unwrap();
        assert_eq!(got.len(), 4);
        assert_eq!(
            got[0],
            Entry {
                friend: 20,
                read_id: Some(3),
                pinned: true,
                latest: Some(Latest {
                    id: 4,
                    time: 1_790_000_100,
                    sender: 20,
                    sender_name: Some("Amber".into()),
                    receiver: 10
                }),
            }
        );
        assert_eq!(got[1].latest.as_ref().unwrap().sender, 10);
        assert_eq!(
            got[2],
            Entry {
                friend: 22,
                read_id: None,
                pinned: false,
                latest: None
            }
        );
    }

    #[test]
    fn an_unknown_extra_field_in_the_list_or_an_entry_is_ignored() {
        let mut e = entry(20, Some(3), false, Some(chat(4, 20, "Amber", 5, 10)));
        e.extend(int(9, 1));
        let mut message = msg(3, &e);
        message.extend(int(4, 5));
        message.extend(msg(7, b"zz"));
        let got = parse_list(&root(&message)).unwrap();
        assert_eq!(got.len(), 1);
    }

    #[test]
    fn a_list_cut_short_never_reads_wrong_entries() {
        let full = sample();
        for cut in 0..full.len() {
            if let Some(entries) = parse_list(&full[..cut]) {
                for e in entries {
                    assert!([20, 21, 22, 23].contains(&e.friend), "cut at {cut}");
                }
            }
        }
    }

    #[test]
    fn replies_that_look_like_a_list_or_a_read_mark_are_not_one() {
        // `{ 3: { 1: 405 } }`: a list with one empty entry, which has no message to prove it.
        let lookalike = root(&msg(3, &int(1, 405)));
        assert_eq!(parse_list(&lookalike), None);
        assert_eq!(parse_change(&lookalike), None);
        assert_eq!(parse_read_mark(&lookalike), None);
        // `{ 1: 6, 2: 1 }`: a read mark by shape; never a list or a change.
        let mark = root(&[int(1, 6), int(2, 1)].concat());
        assert_eq!(parse_list(&mark), None);
        assert_eq!(parse_change(&mark), None);
        // A list whose message names neither the entry's ID: not proven.
        let stranger = list_of(&[entry(20, Some(1), false, Some(chat(2, 30, "X", 5, 31)))]);
        assert_eq!(parse_list(&stranger), None);
        // A field 3 that is not an entry.
        let mut bad = msg(3, &entry(20, Some(3), false, Some(chat(4, 20, "A", 5, 10))));
        bad.extend(int(3, 9));
        assert_eq!(parse_list(&root(&bad)), None);
        // Nothing at all.
        assert_eq!(parse_list(&root(&[])), None);
        assert_eq!(parse_list(b""), None);
    }

    #[test]
    fn an_answer_to_a_send_and_a_history_reply_change_nothing() {
        let answer = root(
            &[
                msg(3, &chat(9, 10, "Me", 1_790_000_200, 21)),
                int(4, 1_790_000_201),
            ]
            .concat(),
        );
        assert_eq!(parse_list(&answer), None);
        assert_eq!(parse_change(&answer), None);
        assert_eq!(parse_read_mark(&answer), None);
        // A history reply: `{ 3: is_end, 4: max_read, 5: line }`.
        let history = root(&[int(3, 1), int(4, 3), msg(5, &chat(2, 20, "A", 5, 10))].concat());
        assert_eq!(parse_list(&history), None);
        // (`parse_change` is for a conversation-changed frame only: there `{3: ID}` is a removal,
        // here field 3 is `is_end`, so the pipeline never gives it a history reply.)
        assert_eq!(parse_read_mark(&history), None);
        assert_eq!(parse_sent_sender(&history), None);
    }

    #[test]
    fn a_change_adds_updates_or_removes() {
        let upsert = root(&msg(
            2,
            &entry(20, Some(4), false, Some(chat(5, 20, "Amber", 9, 10))),
        ));
        match parse_change(&upsert) {
            Some(Change::Upsert(e)) => {
                assert_eq!((e.friend, e.read_id), (20, Some(4)));
                assert_eq!(e.latest.unwrap().receiver, 10);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(parse_change(&root(&int(3, 22))), Some(Change::Removed(22)));
        assert_eq!(parse_change(&root(&msg(2, &int(2, 4)))), None); // no ID
    }

    #[test]
    fn a_read_mark_is_two_numbers() {
        assert_eq!(
            parse_read_mark(&root(&[int(1, 20), int(2, 4)].concat())),
            Some(ReadMark {
                friend: 20,
                read_id: 4
            })
        );
        assert_eq!(parse_read_mark(&root(&int(1, 20))), None);
        assert_eq!(parse_read_mark(&root(&msg(1, b"x"))), None);
    }

    #[test]
    fn an_accepted_sends_answer_names_me() {
        let answer = root(
            &[
                msg(3, &chat(9, 10, "Me", 1_790_000_200, 21)),
                int(4, 1_790_000_201),
            ]
            .concat(),
        );
        assert_eq!(parse_sent_sender(&answer), Some(10));
        // `{ 3: { 1: 405 } }` is no message: no sender.
        assert_eq!(parse_sent_sender(&root(&msg(3, &int(1, 405)))), None);
    }

    #[test]
    fn the_text_is_never_read() {
        let got = parse_list(&sample()).unwrap();
        assert!(!format!("{got:?}").contains("invented"));
    }
}
