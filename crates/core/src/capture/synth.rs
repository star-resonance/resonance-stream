//! The inverse of the parser: builds the bytes the game server would send for a chat line, so
//! a test can put a chat through the real socket path (frame -> TCP -> sniffer -> parser ->
//! dedup -> `packet-event`) with no game. The layout is the one `protocol::parser` reads:
//! root `{1: channel code, 2: chat}`, chat `{1: sequence, 2: sender, 3: time, 4: message}`,
//! sender `{1: uid, 2: nickname, 5: level}`, message `{3: text}`; framing as in
//! `protocol::framing` (type `0x0002`, a 16-byte inner header).

use resonance_types::{Channel, ChatMessage};
use ruzstd::encoding::{compress_to_vec, CompressionLevel};

/// What a channel is called on the wire (the inverse of `Channel::known_code`).
fn channel_code(channel: Channel) -> u64 {
    match channel {
        Channel::World => 1,
        Channel::Local => 2,
        Channel::Party => 3,
        Channel::Guild => 4,
        Channel::Friend => 5,
        Channel::Beginner => 9,
    }
}

fn varint(mut value: u64, out: &mut Vec<u8>) {
    while value >= 0x80 {
        out.push((value as u8 & 0x7F) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// A varint field: `tag` is the full tag byte (`field << 3`).
fn varint_field(tag: u8, value: u64, out: &mut Vec<u8>) {
    out.push(tag);
    varint(value, out);
}

/// A length-delimited field.
fn bytes_field(tag: u8, body: &[u8], out: &mut Vec<u8>) {
    out.push(tag);
    varint(body.len() as u64, out);
    out.extend_from_slice(body);
}

/// One chat line as the wire carries it: `{1: sequence, 2: sender, 3: time, 4: message}`.
fn chat_block(chat: &ChatMessage) -> Vec<u8> {
    let mut sender = Vec::new();
    varint_field(0x08, chat.uid, &mut sender);
    bytes_field(0x12, chat.nickname.as_bytes(), &mut sender);
    varint_field(0x28, chat.level, &mut sender);

    let mut message = Vec::new();
    // A friend line names its receiver (message field 2); no other line has a target.
    if chat.target_uid != 0 {
        varint_field(0x10, chat.target_uid, &mut message);
    }
    match chat
        .message
        .strip_prefix("emojiPic=")
        .and_then(resonance_types::emote::parse_id)
    {
        // A sticker as the game sends it: `{1: 3, 3: <30 bytes of text>, 5: {1: id}}`.
        Some(id) => {
            varint_field(0x08, 3, &mut message);
            bytes_field(0x1A, &[b'x'; 30], &mut message);
            let mut sticker = Vec::new();
            varint_field(0x08, u64::from(id), &mut sticker);
            bytes_field(0x2A, &sticker, &mut message);
        }
        None => bytes_field(0x1A, chat.message.as_bytes(), &mut message),
    }

    let mut payload = Vec::new();
    varint_field(0x08, chat.sequence_id, &mut payload);
    bytes_field(0x12, &sender, &mut payload);
    varint_field(0x18, chat.timestamp, &mut payload);
    bytes_field(0x22, &message, &mut payload);
    payload
}

/// A root (`0x0A`, its length, then `fields`).
fn root_of(fields: &[u8]) -> Vec<u8> {
    let mut root = vec![0x0A];
    varint(fields.len() as u64, &mut root);
    root.extend_from_slice(fields);
    root
}

/// `[len][ty][header_len bytes of 0xEE][body]`.
fn frame_of(ty: u16, header_len: usize, body: &[u8]) -> Vec<u8> {
    let mut frame = vec![0u8; 4];
    frame.extend(ty.to_be_bytes());
    frame.extend(std::iter::repeat_n(0xEE, header_len));
    frame.extend_from_slice(body);
    let len = frame.len() as u32;
    frame[..4].copy_from_slice(&len.to_be_bytes());
    frame
}

/// The chat line as one live frame (`[len][0x0002][16-byte header][root]`).
pub fn live_chat_frame(chat: &ChatMessage) -> Vec<u8> {
    let mut fields = Vec::new();
    varint_field(0x08, channel_code(chat.channel), &mut fields);
    bytes_field(0x12, &chat_block(chat), &mut fields);
    frame_of(0x0002, 16, &root_of(&fields))
}

/// A channel's recent lines as one history frame (`[len][0x8003][12-byte header][zstd(root)]`,
/// root `{3: channel code, 5: chat, 5: chat, ...}`), `newest_first` as the server sends them.
pub fn history_frame(channel: Channel, newest_first: &[ChatMessage]) -> Vec<u8> {
    let mut fields = Vec::new();
    varint_field(0x18, channel_code(channel), &mut fields);
    for chat in newest_first {
        bytes_field(0x2A, &chat_block(chat), &mut fields);
    }
    let packed = compress_to_vec(&root_of(&fields)[..], CompressionLevel::Fastest);
    frame_of(0x8003, 12, &packed)
}

/// One message of a conversation as the server states it, text included (so a test can look for
/// it where it must not appear).
#[derive(Debug, Clone, Copy)]
pub struct SynthMessage<'a> {
    pub number: u64,
    pub sender: u64,
    pub name: &'a str,
    pub time: u64,
    pub receiver: u64,
    pub text: &'a str,
}

/// One conversation: `{1: friend, 2: last read, 3: pinned, 4: latest message}`.
#[derive(Debug, Clone, Copy)]
pub struct SynthEntry<'a> {
    pub friend: u64,
    pub read: Option<u64>,
    pub pinned: bool,
    pub latest: Option<SynthMessage<'a>>,
}

fn message_block(m: &SynthMessage) -> Vec<u8> {
    chat_block(&ChatMessage {
        sequence_id: m.number,
        uid: m.sender,
        nickname: m.name.into(),
        timestamp: m.time,
        target_uid: m.receiver,
        message: m.text.into(),
        ..Default::default()
    })
}

fn entry_block(e: &SynthEntry) -> Vec<u8> {
    let mut out = Vec::new();
    varint_field(0x08, e.friend, &mut out);
    if let Some(read) = e.read {
        varint_field(0x10, read, &mut out);
    }
    if e.pinned {
        varint_field(0x18, 1, &mut out);
    }
    if let Some(m) = &e.latest {
        bytes_field(0x22, &message_block(m), &mut out);
    }
    out
}

/// The server's conversation list, once after entering the world: `{3: entry, ..}` as a `0x8003`
/// frame (`compressed`) or a plain `0x0003` one.
pub fn conversation_list_frame(entries: &[SynthEntry], compressed: bool) -> Vec<u8> {
    let mut fields = Vec::new();
    for e in entries {
        bytes_field(0x1A, &entry_block(e), &mut fields);
    }
    let root = root_of(&fields);
    if compressed {
        frame_of(
            0x8003,
            12,
            &compress_to_vec(&root[..], CompressionLevel::Fastest),
        )
    } else {
        frame_of(0x0003, 12, &root)
    }
}

/// `[len][0x0002][service][stub][method][root]`: the chat service's method 3.
fn conversation_changed(fields: &[u8]) -> Vec<u8> {
    let mut frame = vec![0u8; 4];
    frame.extend(0x0002u16.to_be_bytes());
    frame.extend(164_931_432u64.to_be_bytes());
    frame.extend(1u32.to_be_bytes());
    frame.extend(3u32.to_be_bytes());
    frame.extend(root_of(fields));
    let len = frame.len() as u32;
    frame[..4].copy_from_slice(&len.to_be_bytes());
    frame
}

/// A conversation added or updated: `{2: entry}`.
pub fn conversation_changed_frame(entry: &SynthEntry) -> Vec<u8> {
    let mut fields = Vec::new();
    bytes_field(0x12, &entry_block(entry), &mut fields);
    conversation_changed(&fields)
}

/// A conversation removed: `{3: friend}`.
pub fn conversation_removed_frame(friend: u64) -> Vec<u8> {
    let mut fields = Vec::new();
    varint_field(0x18, friend, &mut fields);
    conversation_changed(&fields)
}

/// The game marked a conversation read: a `0x0003` Return `{1: friend, 2: last read}`.
pub fn read_mark_frame(friend: u64, read: u64) -> Vec<u8> {
    let mut fields = Vec::new();
    varint_field(0x08, friend, &mut fields);
    varint_field(0x10, read, &mut fields);
    frame_of(0x0003, 12, &root_of(&fields))
}

/// The answer to an accepted send: a `0x0003` Return `{3: the message, 4: cooldown end}`.
pub fn send_answer_frame(sent: &SynthMessage, cooldown_end: u64) -> Vec<u8> {
    let mut fields = Vec::new();
    bytes_field(0x1A, &message_block(sent), &mut fields);
    varint_field(0x20, cooldown_end, &mut fields);
    frame_of(0x0003, 12, &root_of(&fields))
}

/// What a world-connection reply names about one person (invented data in tests).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SynthSocial {
    pub id: u64,
    pub name: String,
    pub level: u64,
    /// Field 9: the offline time in ms; `None` leaves the field out (online).
    pub offline_ms: Option<u64>,
}

/// The reply to `GetSocialData`, as a root: `{1: mask, 2: {1: ID, 3: {1: ID, 3: name, 6: level,
/// 9: offline time}}}`. `outer_id` is the `2.1` ID (a test makes it differ from `social.id`).
pub fn social_reply_root(social: &SynthSocial, outer_id: u64) -> Vec<u8> {
    let mut data = Vec::new();
    varint_field(0x08, social.id, &mut data);
    bytes_field(0x1A, social.name.as_bytes(), &mut data);
    varint_field(0x30, social.level, &mut data);
    if let Some(ms) = social.offline_ms {
        varint_field(0x48, ms, &mut data);
    }
    let mut person = Vec::new();
    varint_field(0x08, outer_id, &mut person);
    bytes_field(0x1A, &data, &mut person);
    let mut message = Vec::new();
    varint_field(0x08, 1, &mut message);
    bytes_field(0x12, &person, &mut message);
    root_of(&message)
}

/// A Return (`0x0003`, or `0x8003` when `compressed`) with this root, as nested in a world frame.
pub fn world_return_frame(root: &[u8], compressed: bool) -> Vec<u8> {
    if compressed {
        frame_of(
            0x8003,
            12,
            &compress_to_vec(root, CompressionLevel::Fastest),
        )
    } else {
        frame_of(0x0003, 12, root)
    }
}

/// A server frame of the world connection: `0x0006` (or `0x8006`, one zstd block) holding a
/// `u32` sequence number and whole nested frames.
pub fn world_nest_frame(nested: &[Vec<u8>], compressed: bool, sequence: u32) -> Vec<u8> {
    let mut body = Vec::new();
    for frame in nested {
        body.extend_from_slice(frame);
    }
    let mut out = vec![0u8; 4];
    out.extend(if compressed { 0x8006u16 } else { 0x0006u16 }.to_be_bytes());
    out.extend(sequence.to_be_bytes());
    if compressed {
        out.extend(compress_to_vec(&body[..], CompressionLevel::Fastest));
    } else {
        out.extend(body);
    }
    let len = out.len() as u32;
    out[..4].copy_from_slice(&len.to_be_bytes());
    out
}

/// A nested frame of a type the reader must drop (a position update, a fight ...): `0x0002`.
pub fn world_other_frame(body: &[u8]) -> Vec<u8> {
    frame_of(0x0002, 16, body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::{ChatPipeline, PipelineAction};
    use etherparse::PacketBuilder;

    fn chat(channel: Channel, nickname: &str, level: u64, text: &str, seq: u64) -> ChatMessage {
        ChatMessage {
            channel,
            nickname: nickname.into(),
            uid: 1_234_567_890_123,
            level,
            sequence_id: seq,
            timestamp: 1_700_000_000,
            message: text.into(),
            ..Default::default()
        }
    }

    /// The frame in a TCP segment from port 5003, as the sniffer would see it.
    fn packet(payload: &[u8], seq: u32) -> Vec<u8> {
        let mut out = Vec::new();
        PacketBuilder::ipv4([172, 65, 0, 1], [10, 0, 0, 2], 64)
            .tcp(5003, 40000, seq, 0)
            .write(&mut out, payload)
            .unwrap();
        out
    }

    fn through_the_pipeline(frames: &[Vec<u8>]) -> Vec<ChatMessage> {
        let mut pipeline = ChatPipeline::new();
        let mut pid = 0;
        let mut seq = 1000u32;
        let mut out = Vec::new();
        for frame in frames {
            let actions = pipeline.feed_network_packet(
                &packet(frame, seq),
                |_| false,
                || {
                    pid += 1;
                    pid
                },
                || {},
            );
            seq = seq.wrapping_add(frame.len() as u32);
            for action in actions {
                if let PipelineAction::EmitNewMessage(m, _, _) = action {
                    out.push(m);
                }
            }
        }
        out
    }

    #[test]
    fn a_built_frame_comes_out_of_the_real_pipeline_as_the_same_chat() {
        for channel in Channel::ALL {
            let sent = chat(
                channel,
                "ミナト",
                60,
                "こんにちは、よろしくお願いします！",
                7,
            );
            let got = through_the_pipeline(&[live_chat_frame(&sent)]);
            assert_eq!(got.len(), 1, "{channel:?}");
            let got = &got[0];
            assert_eq!(got.channel, channel);
            assert_eq!(got.nickname, sent.nickname);
            assert_eq!(got.uid, sent.uid);
            assert_eq!(got.level, sent.level);
            assert_eq!(got.sequence_id, sent.sequence_id);
            assert_eq!(got.timestamp, sent.timestamp);
            assert_eq!(got.message, sent.message);
        }
    }

    #[test]
    fn long_lines_and_big_numbers_need_real_varints() {
        let text = "あ".repeat(300); // 900 bytes: the lengths are two-byte varints
        let mut sent = chat(Channel::Guild, "Kenji", 1, &text, 300);
        sent.uid = u64::from(u32::MAX) + 5;
        let got = through_the_pipeline(&[live_chat_frame(&sent)]);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].message, text);
        assert_eq!(got[0].uid, sent.uid);
        assert_eq!(got[0].sequence_id, 300);
    }

    #[test]
    fn a_built_history_frame_comes_out_oldest_first() {
        let newest = chat(Channel::Guild, "ミナト", 60, "二番目", 8);
        let older = chat(Channel::Guild, "Kenji", 12, "一番目", 7);
        let got = through_the_pipeline(&[history_frame(
            Channel::Guild,
            &[newest.clone(), older.clone()],
        )]);
        let got: Vec<(Channel, &str, u64, &str)> = got
            .iter()
            .map(|m| {
                (
                    m.channel,
                    m.nickname.as_str(),
                    m.sequence_id,
                    m.message.as_str(),
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                (Channel::Guild, "Kenji", 7, "一番目"),
                (Channel::Guild, "ミナト", 8, "二番目"),
            ]
        );
    }

    #[test]
    fn frames_sent_back_to_back_all_arrive() {
        let frames: Vec<Vec<u8>> = (1..=5u64)
            .map(|n| live_chat_frame(&chat(Channel::World, "a", 60, &format!("line {n}"), n)))
            .collect();
        let texts: Vec<String> = through_the_pipeline(&frames)
            .into_iter()
            .map(|m| m.message)
            .collect();
        assert_eq!(texts, ["line 1", "line 2", "line 3", "line 4", "line 5"]);
    }
}
