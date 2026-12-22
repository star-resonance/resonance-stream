//! Emoji and sticker tokens: what they are displayed as in the app's text.

/// What a sticker without a usable ID is displayed as (see `normalize_emotes` in core).
pub const STICKER_TOKEN: &str = "[스티커]";
/// What an inline emoji without a usable ID is displayed as.
pub const EMOTE_TOKEN: &str = "[이모지]";

use std::borrow::Cow;

/// An emoji or a sticker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmoteKind {
    Emoji,
    Sticker,
}

/// A token found in a text: its byte range, kind and ID (`None` for the ID-less form).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub start: usize,
    pub end: usize,
    pub kind: EmoteKind,
    pub id: Option<u32>,
}

/// An ID: ASCII digits only, 1 to 4294967295, no leading zeros.
pub fn parse_id(_text: &str) -> Option<u32> {
    todo!()
}

/// The token of a kind, with its ID when there is one.
pub fn token(_kind: EmoteKind, _id: Option<u32>) -> String {
    todo!()
}

/// Every token in `text`, in order.
pub fn find_tokens(_text: &str) -> Vec<Found> {
    todo!()
}

/// `text` with every ID removed from its tokens; borrowed when nothing changes.
pub fn without_ids(_text: &str) -> Cow<'_, str> {
    todo!()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_ids_drops_every_id() {
        assert_eq!(
            without_ids("a[이모지:12][이모지][스티커:3001]"),
            "a[이모지][이모지][스티커]"
        );
    }

    #[test]
    fn without_ids_leaves_what_is_not_a_token() {
        for text in ["[스티커:x]", "[이모지:]", "[이모지:0]", "[이모지:12", "[이모지:012]", "[이모지:4294967296]"] {
            assert_eq!(without_ids(text), text);
        }
        assert!(matches!(without_ids("plain"), Cow::Borrowed(_)));
    }

    #[test]
    fn parse_id_takes_plain_digits_in_range() {
        assert_eq!(parse_id("12"), Some(12));
        assert_eq!(parse_id("4294967295"), Some(u32::MAX));
        for bad in ["", "0", "012", "-1", "+1", "1_2", "４", "4294967296", "99999999999"] {
            assert_eq!(parse_id(bad), None, "{bad}");
        }
    }

    #[test]
    fn token_writes_the_id_when_there_is_one() {
        assert_eq!(token(EmoteKind::Emoji, Some(12)), "[이모지:12]");
        assert_eq!(token(EmoteKind::Sticker, Some(3001)), "[스티커:3001]");
        assert_eq!(token(EmoteKind::Emoji, None), EMOTE_TOKEN);
        assert_eq!(token(EmoteKind::Sticker, None), STICKER_TOKEN);
    }

    #[test]
    fn find_tokens_ranges_slice_back_to_each_token() {
        let text = "やった[이모지:12]草[스티커:3001][이모지]";
        let found = find_tokens(text);
        let kinds: Vec<_> = found.iter().map(|f| (f.kind, f.id)).collect();
        assert_eq!(
            kinds,
            [
                (EmoteKind::Emoji, Some(12)),
                (EmoteKind::Sticker, Some(3001)),
                (EmoteKind::Emoji, None)
            ]
        );
        let slices: Vec<_> = found.iter().map(|f| &text[f.start..f.end]).collect();
        assert_eq!(slices, ["[이모지:12]", "[스티커:3001]", "[이모지]"]);
    }
}
