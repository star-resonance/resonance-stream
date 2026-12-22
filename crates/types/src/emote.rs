//! Emoji and sticker tokens: what they are displayed as in the app's text.

/// What a sticker without a usable ID is displayed as (see `normalize_emotes` in core).
pub const STICKER_TOKEN: &str = "[스티커]";
/// What an inline emoji without a usable ID is displayed as.
pub const EMOTE_TOKEN: &str = "[이모지]";
