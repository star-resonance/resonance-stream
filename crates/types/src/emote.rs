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
pub fn parse_id(text: &str) -> Option<u32> {
    if text.starts_with('0') || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// The token of a kind, with its ID when there is one.
pub fn token(kind: EmoteKind, id: Option<u32>) -> String {
    let word = match kind {
        EmoteKind::Emoji => EMOTE_TOKEN,
        EmoteKind::Sticker => STICKER_TOKEN,
    };
    match id {
        Some(id) => format!("{}:{id}]", &word[..word.len() - 1]),
        None => word.to_string(),
    }
}

/// Every token in `text`, in order. A bracket that is not a whole token (`[스티커:x]`,
/// `[이모지:0]`, an unclosed one) is not reported.
pub fn find_tokens(text: &str) -> Vec<Found> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(offset) = text[at..].find('[') {
        let start = at + offset;
        let rest = &text[start..];
        let kind_and_word = [
            (EmoteKind::Emoji, EMOTE_TOKEN),
            (EmoteKind::Sticker, STICKER_TOKEN),
        ]
        .into_iter()
        .find_map(|(kind, word)| {
            // The word without its closing bracket.
            let open = &word[..word.len() - 1];
            rest.strip_prefix(open)
                .map(|after| (kind, open.len(), after))
        });
        let Some((kind, open_len, after)) = kind_and_word else {
            at = start + 1;
            continue;
        };
        if after.starts_with(']') {
            let end = start + open_len + 1;
            found.push(Found {
                start,
                end,
                kind,
                id: None,
            });
            at = end;
        } else if let Some(digits) = after.strip_prefix(':') {
            let digits_len = digits.find(']').unwrap_or(0);
            match (digits_len, parse_id(&digits[..digits_len])) {
                (n, Some(id)) if n > 0 => {
                    let end = start + open_len + 1 + n + 1;
                    found.push(Found {
                        start,
                        end,
                        kind,
                        id: Some(id),
                    });
                    at = end;
                }
                _ => at = start + 1,
            }
        } else {
            at = start + 1;
        }
    }
    found
}

/// `text` with every ID removed from its tokens; borrowed when nothing changes.
pub fn without_ids(text: &str) -> Cow<'_, str> {
    let found: Vec<Found> = find_tokens(text)
        .into_iter()
        .filter(|f| f.id.is_some())
        .collect();
    if found.is_empty() {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for f in found {
        out.push_str(&text[at..f.start]);
        out.push_str(&token(f.kind, None));
        at = f.end;
    }
    out.push_str(&text[at..]);
    Cow::Owned(out)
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
        for text in [
            "[스티커:x]",
            "[이모지:]",
            "[이모지:0]",
            "[이모지:12",
            "[이모지:012]",
            "[이모지:4294967296]",
        ] {
            assert_eq!(without_ids(text), text);
        }
        assert!(matches!(without_ids("plain"), Cow::Borrowed(_)));
    }

    #[test]
    fn parse_id_takes_plain_digits_in_range() {
        assert_eq!(parse_id("12"), Some(12));
        assert_eq!(parse_id("4294967295"), Some(u32::MAX));
        for bad in [
            "",
            "0",
            "012",
            "-1",
            "+1",
            "1_2",
            "４",
            "4294967296",
            "99999999999",
        ] {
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
