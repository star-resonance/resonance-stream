use lazy_static::lazy_static;
use regex::{Captures, Regex};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

pub struct ShieldData {
    pub masked_text: String,
    pub replacements: HashMap<String, String>,
}

lazy_static! {
    static ref RECRUIT_PATTERN: Regex = Regex::new(r"@[A-Za-z0-9]+").unwrap();
    static ref NUM_UNIT_PATTERN: Regex = Regex::new(r"(\d+)(種|人|周|回)").unwrap();
    static ref THINK_PATTERN: Regex = Regex::new(r"(?s)<think>.*?</think>\s*").unwrap();
    /// The text of any Hy-MT3 special token: `<｜hy_User｜>`, the BOS, the eos
    /// `<｜hy_place▁holder▁no▁2｜>` and every other `<｜hy_…｜>` of the vocabulary
    /// (a superset of the contract's four). In Hy the role is the tag itself:
    /// no role word follows it, so nothing but the tag goes.
    static ref HY_TOKEN_PATTERN: Regex = Regex::new(r"<｜hy_[^｜<>]{1,64}｜>").unwrap();
    static ref SPACE_BEFORE_PUNCT: Regex = Regex::new(r"\s+([.!?,~])").unwrap();
    static ref EXTRA_SPACES: Regex = Regex::new(r"\s+").unwrap();
    /// A placeholder as the model may hand it back: `[P3]`, but also `[P 3]`,
    /// `[p3]`, full-width `［P3］`, and a bare `[3]` / `［3］` / `[ 3 ]`: Hy-MT3
    /// r3 drops the `P` (resonance-lab#143).
    static ref PLACEHOLDER_PATTERN: Regex =
        Regex::new(r"[\[［]\s*(?:[Pp]\s*)?(\d+)\s*[\]］]").unwrap();
}

/// Japanese brackets are shielded so the model keeps them as they are.
const JP_BRACKETS: [&str; 14] = [
    "【", "】", "「", "」", "『", "』", "（", "）", "〈", "〉", "《", "》", "［", "］",
];
use resonance_types::emote::{self, EmoteKind};
/// What stickers and inline emotes are displayed as (see [`normalize_emotes`]).
pub use resonance_types::emote::{EMOTE_TOKEN, STICKER_TOKEN};

fn number_unit_ko(unit: &str) -> &'static str {
    match unit {
        "種" => "종",
        "人" => "인",
        "周" => "주",
        _ => "회", // 回
    }
}

// --- DICTIONARY ---

/// The custom JA -> KO term list, sorted once (longest term first) so each
/// message does not have to sort it again.
#[derive(Debug, Clone, Default)]
pub struct Dictionary {
    entries: Vec<(String, String)>,
}

impl Dictionary {
    /// Parses the categorised dictionary JSON: `{ "category": { "ja": "ko" } }`.
    /// Empty input is an empty dictionary; malformed JSON is an error.
    pub fn from_json_str(content: &str) -> Result<Self, String> {
        if content.trim().is_empty() {
            return Ok(Self::default());
        }
        let json: serde_json::Value =
            serde_json::from_str(content).map_err(|e| format!("JSON Syntax Error: {}", e))?;
        let root = json
            .as_object()
            .ok_or_else(|| "Root JSON is not an object.".to_string())?;

        let ignored_brackets = "【】「」『』（）〈〉《》";
        let mut map = HashMap::new();
        for (category, inner_value) in root {
            let Some(inner_obj) = inner_value.as_object() else {
                log::warn!(
                    "[Dictionary] Category '{}' is not a valid object.",
                    category
                );
                continue;
            };
            for (k, v) in inner_obj {
                // Brackets are shielded separately; an empty key would match everywhere.
                if k.is_empty() || ignored_brackets.contains(k.as_str()) {
                    continue;
                }
                if let Some(val_str) = v.as_str() {
                    map.insert(k.clone(), val_str.to_string());
                }
            }
        }
        Ok(Self::from(map))
    }

    /// Loads the dictionary file. Any problem is logged and yields an empty
    /// dictionary, so translation keeps working without it.
    pub fn load(path: &Path) -> Self {
        let content = match fs::read_to_string(path) {
            Ok(c) => c,
            Err(e) => {
                log::warn!("[Dictionary] Failed to read dict file: {}", e);
                return Self::default();
            }
        };
        match Self::from_json_str(&content) {
            Ok(dict) => {
                log::info!("[Dictionary] Loaded {} terms.", dict.len());
                dict
            }
            Err(e) => {
                log::warn!("[Dictionary] {}", e);
                Self::default()
            }
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Looks a term up (linear; for diagnostics and tests, not the hot path).
    pub fn get(&self, ja: &str) -> Option<&String> {
        self.entries.iter().find(|(k, _)| k == ja).map(|(_, v)| v)
    }

    pub fn contains_key(&self, ja: &str) -> bool {
        self.get(ja).is_some()
    }

    fn entries(&self) -> &[(String, String)] {
        &self.entries
    }
}

impl From<HashMap<String, String>> for Dictionary {
    fn from(map: HashMap<String, String>) -> Self {
        let mut entries: Vec<_> = map.into_iter().filter(|(k, _)| !k.is_empty()).collect();
        // Longest first, so "AliceBob" is shielded before "Alice"; then by key
        // for a deterministic order.
        entries.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
        Self { entries }
    }
}

// --- MASKING ---

/// Text being shielded: plain text interleaved with placeholders. Terms are
/// only ever searched for in the plain text, so a term can never match
/// inside a placeholder that is already there (e.g. "P0" inside "[P0]").
enum Piece {
    Text(String),
    Placeholder(String),
}

/// Adds plain text to `pieces`; nothing for an empty stretch.
fn push_text(pieces: &mut Vec<Piece>, text: &str) {
    if !text.is_empty() {
        pieces.push(Piece::Text(text.to_string()));
    }
}

struct Masker {
    pieces: Vec<Piece>,
    replacements: HashMap<String, String>,
    next: usize,
}

impl Masker {
    fn new(input: &str) -> Self {
        Self {
            pieces: vec![Piece::Text(input.to_string())],
            replacements: HashMap::new(),
            next: 0,
        }
    }

    fn contains(&self, target: &str) -> bool {
        self.pieces
            .iter()
            .any(|p| matches!(p, Piece::Text(t) if t.contains(target)))
    }

    fn new_placeholder(&mut self, replacement: String) -> String {
        let placeholder = format!("[P{}]", self.next);
        self.next += 1;
        self.replacements.insert(placeholder.clone(), replacement);
        placeholder
    }

    /// Shields every occurrence of `target` behind one placeholder.
    fn mask_literal(&mut self, target: &str, replacement: &str) {
        if target.is_empty() || !self.contains(target) {
            return;
        }
        let placeholder = self.new_placeholder(replacement.to_string());
        let mut pieces = Vec::with_capacity(self.pieces.len() + 2);
        for piece in std::mem::take(&mut self.pieces) {
            match piece {
                Piece::Text(text) => {
                    let mut parts = text.split(target).peekable();
                    while let Some(part) = parts.next() {
                        push_text(&mut pieces, part);
                        if parts.peek().is_some() {
                            pieces.push(Piece::Placeholder(placeholder.clone()));
                        }
                    }
                }
                other => pieces.push(other),
            }
        }
        self.pieces = pieces;
    }

    /// Shields each regex match behind its own placeholder.
    fn mask_regex(&mut self, re: &Regex, replacement: impl Fn(&Captures) -> String) {
        let mut pieces = Vec::with_capacity(self.pieces.len());
        for piece in std::mem::take(&mut self.pieces) {
            let Piece::Text(text) = piece else {
                pieces.push(piece);
                continue;
            };
            let mut last = 0;
            for caps in re.captures_iter(&text) {
                let m = caps.get(0).expect("group 0 always matches");
                push_text(&mut pieces, &text[last..m.start()]);
                let placeholder = self.new_placeholder(replacement(&caps));
                pieces.push(Piece::Placeholder(placeholder));
                last = m.end();
            }
            push_text(&mut pieces, &text[last..]);
        }
        self.pieces = pieces;
    }

    fn finish(self) -> ShieldData {
        let masked_text = self
            .pieces
            .iter()
            .map(|p| match p {
                Piece::Text(t) | Piece::Placeholder(t) => t.as_str(),
            })
            .collect();
        ShieldData {
            masked_text,
            replacements: self.replacements,
        }
    }
}

// --- PREPROCESSOR ---

/// The cached nicknames that occur in `message`, longest first (then by name). The cache grows all
/// session, so this is the only step of the preprocessing that has to see all of it: a caller that
/// shares the cache behind a lock picks the names here, releases the lock, and shields with
/// [`preprocess_with_nicknames`].
pub fn nicknames_in(
    message: &str,
    nickname_cache: &HashMap<String, String>,
) -> Vec<(String, String)> {
    let mut names: Vec<(String, String)> = nickname_cache
        .iter()
        .filter(|(ja_name, _)| message.contains(ja_name.as_str()))
        .map(|(ja_name, romaji)| (ja_name.clone(), romaji.clone()))
        .collect();
    names.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
    names
}

pub fn preprocess_text(
    input: &str,
    custom_dict: &Dictionary,
    nickname_cache: Option<&HashMap<String, String>>,
) -> ShieldData {
    let nicknames = nickname_cache.map_or_else(Vec::new, |cache| nicknames_in(input, cache));
    preprocess_with_nicknames(input, custom_dict, &nicknames)
}

/// [`preprocess_text`] with the nicknames already picked ([`nicknames_in`]).
pub fn preprocess_with_nicknames(
    input: &str,
    custom_dict: &Dictionary,
    nicknames: &[(String, String)],
) -> ShieldData {
    let mut masker = Masker::new(input);

    // A placeholder the player typed is shielded first, as itself and under a
    // number of its own: the restore below reads `[P0]` (and `[ p0 ]`, `［P0］`,
    // a bare `[0]`) as the shield's, so left alone it would be swapped for a real term.
    masker.mask_regex(&PLACEHOLDER_PATTERN, |caps| caps[0].to_string());

    // 0. Emote tokens (display text, not Japanese): stickers first, then emoji, each distinct
    // token (with its ID) behind one placeholder, in order of appearance.
    let found = emote::find_tokens(input);
    for kind in [EmoteKind::Sticker, EmoteKind::Emoji] {
        let mut seen: Vec<&str> = Vec::new();
        for f in found.iter().filter(|f| f.kind == kind) {
            let token = &input[f.start..f.end];
            if !seen.contains(&token) {
                seen.push(token);
                masker.mask_literal(token, token);
            }
        }
    }

    // 1. Mask Japanese Brackets
    for bracket in JP_BRACKETS {
        masker.mask_literal(bracket, bracket);
    }

    // 2. Replace Nicknames from Cache (the ones present in this message, longest first)
    for (ja_name, romaji) in nicknames {
        masker.mask_literal(ja_name, romaji);
    }

    // 3. Recruitment & @-Tag
    let mut recruit_tags: Vec<&str> = RECRUIT_PATTERN
        .find_iter(input)
        .map(|m| m.as_str())
        .collect();
    recruit_tags.dedup();
    for tag in recruit_tags {
        masker.mask_literal(tag, tag);
    }

    // 4. Custom Dictionary Terms (pre-sorted, longest first)
    for (ja, ko) in custom_dict.entries() {
        masker.mask_literal(ja, ko);
    }

    // 5. Numeric Units, one pass for all of them
    masker.mask_regex(&NUM_UNIT_PATTERN, |caps| {
        format!("{}{}", &caps[1], number_unit_ko(&caps[2]))
    });

    masker.finish()
}

// --- POSTPROCESSOR ---
pub fn postprocess_text(translated: &str, shield: &ShieldData) -> String {
    // 1. Strip <think> tags
    let mut final_text = THINK_PATTERN.replace_all(translated, "").to_string();

    // 2. Strip leaked Hy special tokens (`<｜hy_Assistant｜>`, the eos text, ...)
    final_text = HY_TOKEN_PATTERN.replace_all(&final_text, "").to_string();

    // Restore shielded words in one pass. Matching the whole `[P<n>]` (or bare
    // `[<n>]`) token
    // means [P1] can never eat part of [P10]; a number we never issued is
    // left as the model wrote it.
    final_text = PLACEHOLDER_PATTERN
        .replace_all(&final_text, |caps: &Captures| {
            shield
                .replacements
                .get(&format!("[P{}]", &caps[1]))
                .cloned()
                .unwrap_or_else(|| caps[0].to_string())
        })
        .into_owned();

    // Clean up weird LLM spacing around punctuation
    final_text = SPACE_BEFORE_PUNCT
        .replace_all(&final_text, "$1")
        .to_string();

    // Collapse extra spaces
    EXTRA_SPACES
        .replace_all(&final_text, " ")
        .trim()
        .to_string()
}

/// Most `ㅋ` a laughter reply holds (a placeholder value, tasks#55).
pub const LAUGHTER_REPLY_CAP: usize = 12;

/// The weight of a laughter character in `ㅋ`s: the `w` family 1, `草`/`笑` 3
/// (placeholder values, tasks#55; the S3 finals give `草` as `ㅋㅋㅋ`).
fn laughter_weight(c: char) -> Option<usize> {
    match c {
        'w' | 'W' | 'ｗ' | 'Ｗ' => Some(1),
        '草' | '笑' => Some(3),
        _ => None,
    }
}

/// The app's own reply to a laughter-only line (D-36): `ㅋ` by the weight of
/// its laughter characters, at least 1 and at most [`LAUGHTER_REPLY_CAP`].
/// Laughter-only means at least one laughter character and nothing else but
/// non-alphanumeric characters (spaces, punctuation, brackets, emoji), judged
/// after `sanitize_input` on the line the model would get (the masked line:
/// shielded brackets such as `（笑）` are placeholders there, so they go to the model). A digit, a kana,
/// another kanji, a Hangul syllable or a letter (so a `[P0]` placeholder too)
/// sends the line to the model. Hy-MT3 r2 runs to the output limit on such
/// lines (MT3-3b, tasks#76); lines with words were not seen to.
pub fn laughter_reply(text: &str) -> Option<String> {
    let mut weight = 0;
    for c in sanitize_input(text).chars() {
        match laughter_weight(c) {
            Some(w) => weight += w,
            None if c.is_alphanumeric() => return None,
            None => {}
        }
    }
    (weight > 0).then(|| "ㅋ".repeat(weight.min(LAUGHTER_REPLY_CAP)))
}

/// Translates one preprocessed line: a laughter-only line gets the app's own
/// reply ([`laughter_reply`]) before the cache and the model; otherwise the
/// cache answers a line seen before, or `backend` (the model) gets the masked
/// text. A reply is cached and restored with this line's own terms; a failure
/// is not cached.
pub fn translate_masked(
    shield: &ShieldData,
    cache: &mut TranslationCache,
    backend: impl FnOnce(&str) -> Result<String, String>,
) -> Result<String, String> {
    if let Some(reply) = laughter_reply(&shield.masked_text) {
        return Ok(reply);
    }
    let raw = match cache.get(&shield.masked_text) {
        Some(raw) => raw,
        None => backend(&shield.masked_text)?,
    };
    cache.put(&shield.masked_text, &raw);
    Ok(postprocess_text(&raw, shield))
}

// --- The model request ---

/// Hy-MT3's special tokens as text (resonance-lab contract, section 0).
const HY_BOS: &str = "<｜hy_begin▁of▁sentence｜>";
const HY_USER: &str = "<｜hy_User｜>";
const HY_ASSISTANT: &str = "<｜hy_Assistant｜>";
/// The eos (id 120020): the server's end of generation.
const HY_EOS: &str = "<｜hy_place▁holder▁no▁2｜>";
/// The two instruction sentences of the plain prompt (the first is the
/// hinted prompt's too).
const HY_TASK: &str = "Translate the following text into Korean.";
const HY_ONLY: &str =
    "Note that you should only output the translated result without any additional explanation:";

/// The hinted prompt's head and its instruction (lab's `_HY_TERM_HEAD` and
/// `_HY_TERM_TAIL`; each hint is a `{ja} translates to {ko}` line, lab's
/// `_HY_TERM_LINE`): "must ONLY", not the plain prompt's "should only".
const HY_REFERENCE_HEAD: &str = "Reference the following translations:\n";
const HY_ONLY_HINTED: &str =
    "Note that you must ONLY output the translated result without any additional explanation:";

/// The prompt for one chat line, as the contract's section 0
/// (`.memory/active-issues/stream-contract.md` in resonance-lab) says: the
/// line is sanitized, then matched against the glossary hint table
/// ([`crate::hints`]); no hint gives Hy-MT3's plain prompt
/// (`prompts.build_prompt("hy", ...)`), 1 to 5 hints its hinted prompt
/// (`"hy-term"`), always (no 25 % rule). Pinned by
/// `translation_prompt_is_pinned` and `the_hinted_prompt_is_pinned` to cases
/// `plain` and `two` of `data/s4.cases.json`. BOS is the literal text at the
/// start and nothing else adds one (the GGUF has no `add_bos_token` key). No
/// `[P0]` rule and no example line: the model gets what training saw.
pub fn translation_prompt(jp_text: &str) -> String {
    let line = sanitize_input(jp_text);
    let hints = crate::hints::match_hints(&line, crate::hints::shipped_table());
    assemble(&line, &hints)
}

/// The contract's string for a sanitized `line` and its `hints`; the line
/// goes in as it is (NFKC was for matching only).
fn assemble(line: &str, hints: &[&crate::hints::HintEntry]) -> String {
    if hints.is_empty() {
        return format!("{HY_BOS}{HY_USER}{HY_TASK} {HY_ONLY}\n\n{line}{HY_ASSISTANT}");
    }
    let listed: String = hints
        .iter()
        .map(|h| format!("{} translates to {}\n", h.ja, h.ko))
        .collect();
    format!(
        "{HY_BOS}{HY_USER}{HY_REFERENCE_HEAD}{listed}\n{HY_TASK} {HY_ONLY_HINTED}\n\n{line}{HY_ASSISTANT}"
    )
}

/// Output tokens a translation may use, whatever its input.
pub const MIN_OUTPUT_TOKENS: usize = 64;
pub const MAX_OUTPUT_TOKENS: usize = 512;

/// Output budget for one line: generous for a translation (3 tokens per
/// input character, plus slack), but a model stuck repeating itself on a
/// short line stops early instead of holding the queue for 512 tokens.
pub fn output_token_limit(jp_text: &str) -> usize {
    (jp_text.chars().count() * 3 + 32).clamp(MIN_OUTPUT_TOKENS, MAX_OUTPUT_TOKENS)
}

/// Body of a llama.cpp native `/completion` request for one chat line.
pub fn completion_request(jp_text: &str) -> serde_json::Value {
    serde_json::json!({
        "prompt": translation_prompt(jp_text),
        "stream": false,
        "temperature": 0.1,
        "n_predict": output_token_limit(jp_text),
        "max_tokens": output_token_limit(jp_text),
        // The server's own EOG (the eos) is the real stop; this string is a
        // belt. NOT VERIFIED that llama-server matches a stop string against
        // a special token's text: nothing depends on it.
        "stop": [HY_EOS]
    })
}

/// Chat text must not carry a Hy special token (it could open or close a
/// turn of the prompt). Removed until nothing changes: one pass can join the
/// halves of a token (`<｜hy_Us<｜hy_User｜>er｜>`).
fn sanitize_input(text: &str) -> String {
    let mut text = text.to_string();
    while let std::borrow::Cow::Owned(next) = HY_TOKEN_PATTERN.replace_all(&text, "") {
        text = next;
    }
    text
}

/// Lines the translator remembers (`TranslationCache`).
pub const TRANSLATION_CACHE_SIZE: usize = 512;

/// Model output by masked input, for the most recently used lines. WORLD
/// chat repeats itself (recruiting, trade calls), and a hit skips a whole
/// model round trip. The raw output is kept, not the final text: the
/// masked input holds placeholders, and `postprocess_text` restores each
/// line's own terms.
pub struct TranslationCache {
    capacity: usize,
    tick: u64,
    entries: HashMap<String, (String, u64)>,
}

impl TranslationCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            tick: 0,
            entries: HashMap::new(),
        }
    }

    pub fn get(&mut self, masked: &str) -> Option<String> {
        self.tick += 1;
        let tick = self.tick;
        self.entries.get_mut(masked).map(|(raw, used)| {
            *used = tick;
            raw.clone()
        })
    }

    pub fn put(&mut self, masked: &str, raw: &str) {
        self.tick += 1;
        if !self.entries.contains_key(masked) && self.entries.len() >= self.capacity {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                self.entries.remove(&oldest);
            }
        }
        self.entries
            .insert(masked.to_string(), (raw.to_string(), self.tick));
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

pub use resonance_types::contains_japanese;

/// Display form of stickers and inline emotes: a standalone sticker (`emojiPic=<id>`) becomes
/// `[스티커:<id>]`, each `<sprite=<id>>` tag becomes `[이모지:<id>]`. With no usable ID the token
/// is the plain [`STICKER_TOKEN`] / [`EMOTE_TOKEN`]. A tag without its closing `>` is left as is.
pub fn normalize_emotes(message: &str) -> String {
    if let Some(id) = message.strip_prefix("emojiPic=") {
        return emote::token(EmoteKind::Sticker, emote::parse_id(id));
    }
    if !message.contains("<sprite=") {
        return message.to_string();
    }
    let mut output = String::with_capacity(message.len());
    let mut current = message;
    while let Some(start) = current.find("<sprite=") {
        output.push_str(&current[..start]);
        let tag = &current[start + "<sprite=".len()..];
        match tag.find('>') {
            Some(end) => {
                output.push_str(&emote::token(
                    EmoteKind::Emoji,
                    emote::parse_id(&tag[..end]),
                ));
                current = &tag[end + 1..];
            }
            None => {
                // Malformed tag: keep the rest verbatim.
                output.push_str(&current[start..]);
                return output;
            }
        }
    }
    output.push_str(current);
    output
}

pub fn convert_to_romaji(ja_name: &str) -> String {
    // 1. kakasi를 이용해 한 번에 Romaji로 변환합니다. (예: "azururu")
    let romaji_str = kakasi::convert(ja_name).romaji;

    // 2. 띄어쓰기가 있다면 단어별로 쪼개서 앞글자만 대문자로 포맷팅합니다.
    romaji_str
        .split_whitespace()
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                None => String::new(),
                Some(f) => f.to_uppercase().collect::<String>() + chars.as_str(),
            }
        })
        .collect::<Vec<String>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn empty_shield() -> ShieldData {
        ShieldData {
            masked_text: String::new(),
            replacements: HashMap::new(),
        }
    }

    #[test]
    fn test_shielding_pipeline() {
        let mut custom_dict = HashMap::new();
        custom_dict.insert("火力".to_string(), "딜러".to_string());
        custom_dict.insert("完凸".to_string(), "풀돌".to_string());

        let mut nicknames = HashMap::new();
        nicknames.insert("アズルル".to_string(), "Azururu".to_string());

        let original_text = "【火力】@アズルル 完凸 3周 <think>LLM is thinking...</think>";

        // 1. Test Preprocessor
        let custom_dict = Dictionary::from(custom_dict);
        let shield = preprocess_text(original_text, &custom_dict, Some(&nicknames));

        // Ensure the original terms are no longer in the masked text
        assert!(!shield.masked_text.contains("火力"));
        assert!(!shield.masked_text.contains("【"));
        assert!(!shield.masked_text.contains("3周"));

        // Ensure the dictionary captured the correct replacements
        let vals: Vec<&String> = shield.replacements.values().collect();
        assert!(vals.contains(&&"【".to_string()));
        assert!(vals.contains(&&"딜러".to_string()));
        assert!(vals.contains(&&"풀돌".to_string()));
        assert!(vals.contains(&&"3주".to_string())); // 3周 -> 3주

        // 2. Test Postprocessor (Simulating LLM output)
        // We pretend the LLM translated the text but left the [P0] tags intact
        let simulated_llm_output = shield.masked_text.clone();
        let final_result = postprocess_text(&simulated_llm_output, &shield);

        // The <think> tag should be stripped, and placeholders restored
        assert_eq!(final_result, "【딜러】@Azururu 풀돌 3주");
    }

    #[test]
    fn test_processor_edge_cases() {
        let dict = Dictionary::default();
        let nicknames = HashMap::new();

        // Edge Case 1: Completely empty input
        let shield1 = preprocess_text("", &dict, Some(&nicknames));
        assert_eq!(shield1.masked_text, "");
        assert!(shield1.replacements.is_empty());

        // Edge Case 2: Unmatched / Broken <think> tags from LLM
        // If the AI starts a think tag but never finishes it, the regex won't match.
        // It should gracefully ignore it rather than crashing.
        let broken_llm_output = "안녕하세요 <think>this is a broken thought...";
        let final_text = postprocess_text(broken_llm_output, &shield1);
        assert_eq!(final_text, "안녕하세요 <think>this is a broken thought...");

        // Edge Case 3: Only brackets, no text
        let shield2 = preprocess_text("【】", &dict, Some(&nicknames));
        // It should mask the brackets themselves to protect them
        assert!(shield2.masked_text.contains("[P0]"));
        assert!(shield2.masked_text.contains("[P1]"));
    }

    #[test]
    fn test_nickname_replacement() {
        let dict = Dictionary::default();
        let mut nicknames = HashMap::new();
        nicknames.insert("あずるる".to_string(), "Azururu".to_string());

        // Standard Case: The player's Japanese name is in the chat
        let original_text = "あずるるさん、こんにちは！";
        let shield = preprocess_text(original_text, &dict, Some(&nicknames));

        // It should be shielded so the AI doesn't translate it
        assert!(shield.masked_text.contains("[P0]"));
        assert!(!shield.masked_text.contains("あずるる"));

        let final_text = postprocess_text(&shield.masked_text, &shield);
        assert_eq!(final_text, "Azururuさん、こんにちは！");
    }

    #[test]
    fn test_nickname_edge_cases() {
        let dict = Dictionary::default();
        let mut nicknames = HashMap::new();
        nicknames.insert("あずる".to_string(), "Azuru".to_string());
        nicknames.insert("アズルル".to_string(), "Azururu".to_string());

        // Edge Case 1: Nickname in cache, but does not exist in the chat message
        let shield1 = preprocess_text("パーティー 구합니다", &dict, Some(&nicknames));
        assert_eq!(shield1.masked_text, "パーティー 구합니다");

        // Edge Case 2: Multiple occurrences of the nickname in one message
        let shield2 = preprocess_text("あずる! アズルル?", &dict, Some(&nicknames));
        assert!(shield2.masked_text.contains("[P1]! [P0]?"));

        let final_text = postprocess_text(&shield2.masked_text, &shield2);
        assert_eq!(final_text, "Azuru! Azururu?");

        // Edge Case 3: No cache provided
        let shield3 = preprocess_text("あずるるさん", &dict, None);
        assert_eq!(shield3.masked_text, "あずるるさん");
    }

    #[test]
    fn test_load_dictionary_success() {
        use std::env;
        use std::fs;

        let temp_dir = env::temp_dir();
        let file_path = temp_dir.join("test_custom_dict.json");

        // 1. Create a mock categorized JSON file
        let valid_json = r#"{
            "chat": {
                "disco": "디코",
                "hello": "안녕",
                "【ignored】": "should not load"
            },
            "game": {
                "PT": "파티"
            },
            "invalid_category": "this is a string, not an object",
            "mixed": {
                "number": 123,
                "nested": { "a": "b" },
                "valid": "정상"
            }
        }"#;

        fs::write(&file_path, valid_json).unwrap();

        // 2. Load the dictionary
        let dict = Dictionary::load(&file_path);

        // 3. Assert Standard Success Cases
        assert_eq!(dict.get("disco").map(|s| s.as_str()), Some("디코"));
        assert_eq!(dict.get("hello").map(|s| s.as_str()), Some("안녕"));
        assert_eq!(dict.get("PT").map(|s| s.as_str()), Some("파티"));
        assert_eq!(dict.get("valid").map(|s| s.as_str()), Some("정상"));

        // 4. Assert Edge Case: Ignored Brackets

        // 5. Assert Edge Case: Non-String Values & Invalid Categories
        assert!(
            !dict.contains_key("number"),
            "Numeric values should be skipped"
        );
        assert!(
            !dict.contains_key("nested"),
            "Nested objects should be skipped"
        );
        assert!(
            !dict.contains_key("invalid_category"),
            "Invalid categories should be skipped"
        );

        // 6. Clean up the temp file
        let _ = fs::remove_file(&file_path);
    }

    #[test]
    fn test_load_dictionary_edge_cases() {
        use std::env;
        use std::fs;

        let temp_dir = env::temp_dir();
        let file_path = temp_dir.join("test_dict_edge_cases.json");

        // Edge Case 1: Empty File
        fs::write(&file_path, "   ").unwrap();
        let dict_empty = Dictionary::load(&file_path);
        assert!(
            dict_empty.is_empty(),
            "Empty file should return empty HashMap"
        );

        // Edge Case 2: Invalid JSON Syntax
        fs::write(&file_path, "{ broken json...").unwrap();
        let dict_broken = Dictionary::load(&file_path);
        assert!(
            dict_broken.is_empty(),
            "Broken JSON should return empty HashMap"
        );

        // Edge Case 3: Missing File Path
        let missing_path = temp_dir.join("does_not_exist_12345.json");
        let dict_missing = Dictionary::load(&missing_path);
        assert!(
            dict_missing.is_empty(),
            "Missing file should return empty HashMap"
        );

        // Clean up
        let _ = fs::remove_file(&file_path);
    }

    #[test]
    fn test_clean_output_unchanged() {
        // No tags — output must pass through unmodified
        assert_eq!(
            postprocess_text("오늘 날씨가 좋네요.", &empty_shield()),
            "오늘 날씨가 좋네요."
        );
    }

    #[test]
    fn dictionary_term_never_matches_inside_a_placeholder() {
        // Regression: brackets become "[P0]"/"[P1]"; the key "P0" then matched
        // inside "[P0]" and corrupted it, losing the opening bracket.
        let mut dict = HashMap::new();
        dict.insert("P0".to_string(), "피제로".to_string());
        let shield = preprocess_text("【test】", &dict.into(), None);
        assert_eq!(postprocess_text(&shield.masked_text, &shield), "【test】");
    }

    #[test]
    fn all_number_units_are_shielded() {
        let shield = preprocess_text("3種 2人 5周 1回", &HashMap::new().into(), None);
        assert!(!shield.masked_text.contains(['種', '人', '周', '回']));
        assert_eq!(
            postprocess_text(&shield.masked_text, &shield),
            "3종 2인 5주 1회"
        );
    }

    #[test]
    fn emote_tokens_survive_translation() {
        let shield = preprocess_text("こんにちは[이모지][스티커]", &HashMap::new().into(), None);
        assert!(!shield.masked_text.contains("[이모지]"));
        assert!(!shield.masked_text.contains("[스티커]"));
        // The model copies placeholders through; they come back as the tokens.
        let translated = shield.masked_text.replace("こんにちは", "안녕하세요");
        assert_eq!(
            postprocess_text(&translated, &shield),
            "안녕하세요[이모지][스티커]"
        );
    }

    #[test]
    fn dictionary_prefers_the_longest_term() {
        let mut map = HashMap::new();
        map.insert("火".to_string(), "불".to_string());
        map.insert("火力".to_string(), "딜러".to_string());
        let dict = Dictionary::from(map);
        let shield = preprocess_text("火力と火", &dict, None);
        let restored = postprocess_text(&shield.masked_text, &shield);
        assert_eq!(restored, "딜러と불");
    }

    #[test]
    fn dictionary_from_json_str() {
        let dict = Dictionary::from_json_str(
            r#"{"chat": {"disco": "디코", "【": "x", "": "empty"}, "bad": 1}"#,
        )
        .unwrap();
        assert_eq!(dict.len(), 1);
        assert_eq!(dict.get("disco").map(|s| s.as_str()), Some("디코"));
        assert!(Dictionary::from_json_str("{ broken").is_err());
        assert!(Dictionary::from_json_str("  ").unwrap().is_empty());
    }

    #[test]
    fn normalize_emotes_rewrites_stickers_and_sprites() {
        assert_eq!(normalize_emotes("emojiPic=9"), "[스티커:9]");
        for bare in ["emojiPic=123_45", "emojiPic=", "emojiPic=0"] {
            assert_eq!(normalize_emotes(bare), "[스티커]", "{bare}");
        }
        assert_eq!(
            normalize_emotes("やった<sprite=12>ね<sprite=\"a\">"),
            "やった[이모지:12]ね[이모지]"
        );
        for bare in ["<sprite=0>", "<sprite=99999999999>"] {
            assert_eq!(normalize_emotes(bare), "[이모지]", "{bare}");
        }
        assert_eq!(normalize_emotes("broken <sprite=1"), "broken <sprite=1");
        assert_eq!(normalize_emotes("plain"), "plain");
        // Idempotent: normalized text stays as it is.
        assert_eq!(normalize_emotes("[스티커]"), "[스티커]");
        assert_eq!(normalize_emotes("[이모지:12]"), "[이모지:12]");
    }

    #[test]
    fn emote_tokens_with_ids_are_shielded_one_placeholder_each() {
        let shield = preprocess_text(
            "やった[이모지:12]草[스티커:3001][이모지:12]",
            &HashMap::new().into(),
            None,
        );
        assert_eq!(shield.masked_text, "やった[P1]草[P0][P1]");
        assert_eq!(
            postprocess_text("[P0]와[P1]", &shield),
            "[스티커:3001]와[이모지:12]"
        );
    }

    #[test]
    fn placeholders_the_model_respaced_or_recased_are_still_restored() {
        // W5: a small model writes "[P 0]", "[p0]" or full-width "［P0］"; the
        // literal match missed it, the term vanished and junk showed instead.
        let dict = Dictionary::from(HashMap::from([("火力".to_string(), "딜러".to_string())]));
        let shield = preprocess_text("火力", &dict, None);
        assert_eq!(shield.masked_text, "[P0]");
        for mangled in ["[P0]", "[P 0]", "[ p0 ]", "[p0]", "［P0］", "［ P 0 ］"] {
            let out = postprocess_text(&format!("{mangled} 구합니다"), &shield);
            assert_eq!(out, "딜러 구합니다", "model wrote {mangled:?}");
        }
    }

    #[test]
    fn a_placeholder_number_we_never_issued_is_left_alone() {
        let shield = empty_shield();
        assert_eq!(postprocess_text("안녕 [P9]", &shield), "안녕 [P9]");
    }

    #[test]
    fn test_placeholder_high_index_not_clobbered_by_low() {
        // [P1] must not partially replace [P10] before [P10] is restored
        let mut replacements = HashMap::new();
        replacements.insert("[P1]".to_string(), "A".to_string());
        replacements.insert("[P10]".to_string(), "B".to_string());
        let shield = ShieldData {
            masked_text: String::new(),
            replacements,
        };
        let result = postprocess_text("[P10] [P1]", &shield);
        assert_eq!(result, "B A");
    }

    fn kade_dict() -> Dictionary {
        Dictionary::from_json_str(r#"{"x": {"＠": "＠", "周回": "주회", "たくさん": "많이"}}"#)
            .unwrap()
    }

    #[test]
    fn kades_first_line_gets_its_terms_back_when_r3_drops_the_p() {
        let shield = preprocess_text(
            "ハード流月５周　＠４～H1D2私まで申請よろしくお願いします。",
            &kade_dict(),
            None,
        );
        assert_eq!(
            shield.masked_text,
            "ハード流月[P1]　[P0]４～H1D2私まで申請よろしくお願いします。"
        );
        assert_eq!(
            postprocess_text(
                "하드 유월 [1] [0] 4～ H1 D2 저까지 신청 부탁드립니다。",
                &shield
            ),
            "하드 유월 ５주 ＠ 4～ H1 D2 저까지 신청 부탁드립니다。"
        );
    }

    #[test]
    fn kades_second_line_gets_its_terms_back_when_r3_drops_the_p() {
        let shield = preprocess_text(
            "3分チェイス周回　＠たくさん　50分に1回目出発",
            &kade_dict(),
            None,
        );
        assert_eq!(
            shield.masked_text,
            "3分チェイス[P1]　[P2][P0]　50分に[P3]目出発"
        );
        assert_eq!(
            postprocess_text("3분 체이스 [1] [2] [0] 50분에 [3] 출발", &shield),
            "3분 체이스 주회 ＠ 많이 50분에 1회 출발"
        );
    }

    #[test]
    fn a_bare_number_is_restored_in_every_spacing_and_width() {
        let dict = Dictionary::from(HashMap::from([("火力".to_string(), "딜러".to_string())]));
        let shield = preprocess_text("火力", &dict, None);
        for m in ["[0]", "［0］", "[ 0 ]", "［ 0 ］"] {
            assert_eq!(
                postprocess_text(&format!("{m} 구합니다"), &shield),
                "딜러 구합니다",
                "model wrote {m:?}"
            );
        }
    }

    #[test]
    fn a_bare_number_this_line_never_issued_is_left_as_written() {
        let dict = Dictionary::from(HashMap::from([("火力".to_string(), "딜러".to_string())]));
        let shield = preprocess_text("火力", &dict, None);
        assert_eq!(
            postprocess_text("안녕 [1] ［9］ [ 7 ]", &shield),
            "안녕 [1] ［9］ [ 7 ]"
        );
        assert_eq!(postprocess_text("[0]", &empty_shield()), "[0]");
    }

    #[test]
    fn a_bare_number_the_player_typed_survives_unchanged() {
        let dict = Dictionary::from(HashMap::from([("火力".to_string(), "딜러".to_string())]));
        let shield = preprocess_text("[1]火力", &dict, None);
        assert_eq!(shield.masked_text, "[P0][P1]");
        assert_eq!(postprocess_text("[P0][P1]", &shield), "[1]딜러");
        assert_eq!(postprocess_text("[0][1]", &shield), "[1]딜러");
        for (typed, back) in [
            ("［1］火力", "［1］딜러"),
            ("[ 1 ]火力", "[ 1 ]딜러"),
            ("火力[1]", "딜러[1]"),
        ] {
            let s = preprocess_text(typed, &dict, None);
            assert_eq!(
                postprocess_text(&s.masked_text, &s),
                back,
                "typed {typed:?}"
            );
        }
    }

    #[test]
    fn a_bare_number_never_eats_a_longer_one() {
        let replacements: HashMap<String, String> = (0..=10)
            .map(|n| (format!("[P{n}]"), format!("<{n}>")))
            .collect();
        let shield = ShieldData {
            masked_text: String::new(),
            replacements,
        };
        assert_eq!(postprocess_text("[1] and [10]", &shield), "<1> and <10>");
        assert_eq!(postprocess_text("[10] [1]", &shield), "<10> <1>");
        assert_eq!(
            postprocess_text("[P10] [1] [P1] [10]", &shield),
            "<10> <1> <1> <10>"
        );
        let only_one = ShieldData {
            masked_text: String::new(),
            replacements: HashMap::from([("[P1]".to_string(), "A".to_string())]),
        };
        assert_eq!(postprocess_text("[10]", &only_one), "[10]");
    }

    #[test]
    fn a_restored_term_that_reads_like_a_placeholder_is_not_restored_again() {
        let dict = Dictionary::from(HashMap::from([
            ("火力".to_string(), "[0]".to_string()),
            ("盾".to_string(), "탱커".to_string()),
        ]));
        let shield = preprocess_text("火力盾", &dict, None);
        assert_eq!(postprocess_text("[P0] [P1]", &shield), "[0] 탱커");
    }

    #[test]
    fn a_typed_bare_number_is_not_laughter_and_a_bare_reply_is_restored() {
        let typed = preprocess_text("[1]草", &Dictionary::default(), None);
        assert_eq!(laughter_reply(&typed.masked_text), None);

        let shield = shield_for("（笑）", &HashMap::new());
        let mut calls = 0;
        let got = translate_masked(&shield, &mut TranslationCache::new(8), |_| {
            calls += 1;
            Ok("[0]ㅋㅋ[1]".to_string())
        });
        assert_eq!(got.as_deref(), Ok("（ㅋㅋ）"));
        assert_eq!(calls, 1);

        let pure = shield_for("草", &HashMap::new());
        let got = translate_masked(&pure, &mut TranslationCache::new(8), |_| {
            panic!("a laughter-only line never reaches the model")
        });
        assert_eq!(got.as_deref(), Ok("ㅋㅋㅋ"));
    }

    #[test]
    fn a_reply_cached_without_the_p_is_restored_for_the_next_line() {
        let names = HashMap::from([
            ("たろう".to_string(), "Taro".to_string()),
            ("はなこ".to_string(), "Hanako".to_string()),
        ]);
        let first = shield_for("たろうさん", &names);
        let second = shield_for("はなこさん", &names);
        let mut cache = TranslationCache::new(8);
        let got = translate_masked(&first, &mut cache, |_| Ok("[0]님".to_string()));
        assert_eq!(got.as_deref(), Ok("Taro님"));
        let got = translate_masked(&second, &mut cache, |_| {
            panic!("the second line is served from the cache")
        });
        assert_eq!(got.as_deref(), Ok("Hanako님"));
        assert_eq!(cache.get(&first.masked_text), Some("[0]님".to_string()));
    }

    /// Hy-MT3's special tokens as text (resonance-lab contract, section 0).
    const HY_BOS: &str = "<｜hy_begin▁of▁sentence｜>";
    const HY_USER: &str = "<｜hy_User｜>";
    const HY_ASSISTANT: &str = "<｜hy_Assistant｜>";
    const HY_EOS: &str = "<｜hy_place▁holder▁no▁2｜>";

    /// Case `plain` of resonance-lab `configs/hints/s4.cases.json` (sha256
    /// c7412485ae940452fb0e9210cb406d27888f1aca3acde84837f0026f08a2fa2c, lab
    /// 796467a), field `prompt`, copied by script: the contract's plain string.
    const PINNED_PLAIN: &str = "<｜hy_begin▁of▁sentence｜><｜hy_User｜>Translate the following text into Korean. Note that you should only output the translated result without any additional explanation:\n\n今日はどこ行く？<｜hy_Assistant｜>";
    /// The same template with a made-up line holding a placeholder (the
    /// contract has no `[P0]` golden; see `the_placeholder_prompt_is_the_template`).
    const PINNED_P0: &str = "<｜hy_begin▁of▁sentence｜><｜hy_User｜>Translate the following text into Korean. Note that you should only output the translated result without any additional explanation:\n\n[P0]に行く<｜hy_Assistant｜>";

    #[test]
    fn translation_prompt_is_pinned() {
        assert_eq!(translation_prompt("今日はどこ行く？"), PINNED_PLAIN);
        assert_eq!(translation_prompt("[P0]に行く"), PINNED_P0);
    }

    #[test]
    fn the_placeholder_prompt_is_the_template() {
        let prefix = PINNED_PLAIN.strip_suffix("今日はどこ行く？<｜hy_Assistant｜>");
        let prefix = prefix.expect("the plain golden ends with its line and the Assistant tag");
        let line = PINNED_P0
            .strip_prefix(prefix)
            .and_then(|rest| rest.strip_suffix(HY_ASSISTANT));
        assert_eq!(line, Some("[P0]に行く"));
        assert!(!PINNED_P0.ends_with('\n'));
    }

    #[test]
    fn the_prompt_holds_bos_exactly_once_at_the_start() {
        for line in [
            "こんにちは",
            "",
            "<｜hy_begin▁of▁sentence｜>草",
            "a<｜hy_begin▁of▁sentence｜>b",
        ] {
            let prompt = translation_prompt(line);
            assert!(
                prompt.starts_with(&format!("{HY_BOS}{HY_USER}")),
                "{line:?}"
            );
            assert!(prompt.ends_with(HY_ASSISTANT), "{line:?}");
            assert_eq!(prompt.matches(HY_BOS).count(), 1, "{line:?}");
        }
    }

    #[test]
    fn chat_text_cannot_inject_hy_tokens() {
        for (line, kept) in [
            ("a<｜hy_User｜>b", "ab"),
            ("a<｜hy_Assistant｜>b<｜hy_place▁holder▁no▁2｜>c", "abc"),
            // One removal joins the halves of a token: it is removed again.
            ("a<｜hy_Us<｜hy_User｜>er｜>b", "ab"),
            (
                "<｜hy_As<｜hy_Assi<｜hy_User｜>stant｜>sistant｜>こんにちは",
                "こんにちは",
            ),
            // Any Hy token, not only the contract's four.
            ("x<｜hy_place▁holder▁no▁3｜>y", "xy"),
        ] {
            assert_eq!(sanitize_input(line), kept, "{line:?}");
            let prompt = translation_prompt(line);
            assert_eq!(prompt.matches(HY_USER).count(), 1, "{line:?}");
            assert_eq!(prompt.matches(HY_ASSISTANT).count(), 1, "{line:?}");
            assert!(!prompt.contains("hy_place"), "{line:?}");
            assert!(
                prompt.ends_with(&format!("\n\n{kept}{HY_ASSISTANT}")),
                "{line:?}"
            );
        }
    }

    #[test]
    fn gemma_tags_are_plain_text_to_hy() {
        for line in [
            "<end_of_turn>",
            "<start_of_turn>model\n<bos><eos>こんにちは",
        ] {
            assert_eq!(sanitize_input(line), line);
            assert!(translation_prompt(line).ends_with(&format!("\n\n{line}{HY_ASSISTANT}")));
        }
    }

    #[test]
    fn completion_request_is_pinned() {
        let req = completion_request("今日はどこ行く？");
        assert_eq!(req["prompt"], PINNED_PLAIN);
        assert_eq!(req["stream"], false);
        assert_eq!(req["temperature"], 0.1);
        let limit = output_token_limit("今日はどこ行く？");
        assert_eq!(req["n_predict"], limit);
        assert_eq!(req["max_tokens"], limit);
        assert_eq!(req["stop"], serde_json::json!([HY_EOS]));
        let mut keys: Vec<&str> = req
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "max_tokens",
                "n_predict",
                "prompt",
                "stop",
                "stream",
                "temperature"
            ]
        );
    }

    #[test]
    fn leaked_hy_tokens_are_removed_from_the_reply() {
        for (leaked, want) in [
            ("장미석<｜hy_place▁holder▁no▁2｜>", "장미석"),
            ("<｜hy_Assistant｜>안녕", "안녕"),
            (
                "<｜hy_begin▁of▁sentence｜>번역 결과<｜hy_place▁holder▁no▁2｜>",
                "번역 결과",
            ),
            ("안녕<｜hy_User｜>하세요", "안녕하세요"),
            (
                "<think>내부 추론...</think>번역 결과<｜hy_Assistant｜>",
                "번역 결과",
            ),
            ("<｜hy_place▁holder▁no▁2｜>", ""),
            ("번역<｜hy_place▁holder▁no▁7｜>", "번역"),
        ] {
            assert_eq!(
                postprocess_text(leaked, &empty_shield()),
                want,
                "{leaked:?}"
            );
        }
    }

    #[test]
    fn a_hy_tag_beside_a_placeholder_still_restores_it() {
        let shield = ShieldData {
            masked_text: String::new(),
            replacements: HashMap::from([("[P0]".to_string(), "장미석".to_string())]),
        };
        assert_eq!(
            postprocess_text("[P0]<｜hy_place▁holder▁no▁2｜>", &shield),
            "장미석"
        );
    }

    #[test]
    fn hy_has_no_role_word_so_a_word_after_the_tag_stays() {
        assert_eq!(
            postprocess_text("<｜hy_Assistant｜>model 번역", &empty_shield()),
            "model 번역"
        );
        assert_eq!(
            postprocess_text("<｜hy_User｜>user 안녕", &empty_shield()),
            "user 안녕"
        );
    }

    #[test]
    fn gemma_tags_in_a_reply_are_left_to_the_text() {
        // Hy never writes them: they are text, not tokens.
        assert_eq!(
            postprocess_text("번역<end_of_turn>", &empty_shield()),
            "번역<end_of_turn>"
        );
    }

    #[test]
    fn japanese_is_detected_by_kana_or_kanji() {
        assert!(contains_japanese("こんにちは"));
        assert!(contains_japanese("カタカナ"));
        assert!(contains_japanese("漢字"));
        assert!(!contains_japanese("hello 123"));
        assert!(!contains_japanese("안녕하세요"));
    }

    #[test]
    fn output_limit_follows_the_input_length() {
        // Regression (A8): every line could generate 512 tokens; a model
        // stuck in a loop on a short line blocked the queue for that long.
        let short = output_token_limit("おk");
        let long = output_token_limit(&"あ".repeat(100));
        assert_eq!(short, MIN_OUTPUT_TOKENS);
        assert!(short < long && long < MAX_OUTPUT_TOKENS);
        assert_eq!(output_token_limit(&"あ".repeat(1000)), MAX_OUTPUT_TOKENS);
    }

    #[test]
    fn the_limit_is_sent_under_both_names() {
        // llama.cpp's native endpoint reads `n_predict`; newer builds also
        // accept the OpenAI name.
        let req = completion_request(&"あ".repeat(40));
        assert_eq!(req["n_predict"], output_token_limit(&"あ".repeat(40)));
        assert_eq!(req["max_tokens"], req["n_predict"]);
    }

    #[test]
    fn a_repeated_line_is_served_from_the_cache() {
        let mut cache = TranslationCache::new(8);
        assert_eq!(cache.get("[P0]募集"), None);
        cache.put("[P0]募集", "[P0] 모집");
        assert_eq!(cache.get("[P0]募集").as_deref(), Some("[P0] 모집"));
    }

    #[test]
    fn the_least_recently_used_line_leaves_first() {
        let mut cache = TranslationCache::new(2);
        cache.put("a", "A");
        cache.put("b", "B");
        cache.get("a"); // a is now newer than b
        cache.put("c", "C");
        assert_eq!(cache.get("b"), None);
        assert!(cache.get("a").is_some() && cache.get("c").is_some());
        assert_eq!(cache.len(), 2);
    }

    fn round_trip(line: &str, dict: &Dictionary) -> (ShieldData, String) {
        let shield = preprocess_text(line, dict, None);
        let restored = postprocess_text(&shield.masked_text, &shield);
        (shield, restored)
    }

    #[test]
    fn a_placeholder_typed_in_chat_comes_back_as_typed() {
        let dict = Dictionary::from_json_str(r#"{"role": {"火力": "딜러"}}"#).unwrap();
        for (line, want) in [
            ("[P0]火力", "[P0]딜러"),
            ("火力[P0]", "딜러[P0]"),
            ("[P1]火力", "[P1]딜러"),
            ("[P0][P0]火力", "[P0][P0]딜러"),
        ] {
            let (_, restored) = round_trip(line, &dict);
            assert_eq!(restored, want, "line {line:?}");
        }
    }

    #[test]
    fn every_spelling_the_restore_accepts_is_shielded_when_typed() {
        // The restore reads `[ P 3 ]`, `[p3]` and full-width brackets as a
        // placeholder, so a player's text in any of those spellings is shielded.
        let dict = Dictionary::from_json_str(r#"{"role": {"火力": "딜러"}}"#).unwrap();
        let (_, restored) = round_trip("火力 [ P 0 ] [p1] ［P2］ [P 3]", &dict);
        assert_eq!(restored, "딜러 [ P 0 ] [p1] ［P2］ [P 3]");
    }

    #[test]
    fn a_typed_placeholder_gets_a_number_of_its_own() {
        let dict = Dictionary::from_json_str(r#"{"role": {"火力": "딜러"}}"#).unwrap();
        let (shield, _) = round_trip("[P0]火力", &dict);
        assert_eq!(shield.masked_text, "[P0][P1]");
        assert_eq!(
            shield.replacements.get("[P0]").map(String::as_str),
            Some("[P0]")
        );
        assert_eq!(
            shield.replacements.get("[P1]").map(String::as_str),
            Some("딜러")
        );
    }

    fn restored(output: &str) -> String {
        let shield = preprocess_text("", &Dictionary::default(), None);
        postprocess_text(output, &shield)
    }

    #[test]
    fn ordinary_words_like_model_or_user_stay() {
        assert_eq!(
            restored("a model city, the user's"),
            "a model city, the user's"
        );
    }

    #[test]
    fn only_the_cached_names_that_are_in_the_message_are_picked_longest_first() {
        let cache = HashMap::from([
            ("たろう".to_string(), "Taro".to_string()),
            ("たろうさん".to_string(), "Tarosan".to_string()),
            ("はなこ".to_string(), "Hanako".to_string()),
            ("じろう".to_string(), "Jiro".to_string()),
        ]);
        let picked = nicknames_in("たろうさんとはなこ", &cache);
        assert_eq!(
            picked,
            [
                ("たろうさん".to_string(), "Tarosan".to_string()),
                ("たろう".to_string(), "Taro".to_string()),
                ("はなこ".to_string(), "Hanako".to_string()),
            ],
            "two names of the same length are ordered by name"
        );
        assert!(nicknames_in("こんにちは", &cache).is_empty());
        assert!(nicknames_in("たろう", &HashMap::new()).is_empty());
    }

    #[test]
    fn shielding_with_names_picked_beforehand_gives_what_shielding_with_the_cache_gives() {
        // The translator picks the names under the cache's lock and shields after
        // releasing it; the result must be the one the cache itself would give.
        let dict = Dictionary::from_json_str(r#"{"role": {"火力": "딜러"}}"#).unwrap();
        let cache = HashMap::from([
            ("たろう".to_string(), "Taro".to_string()),
            ("はなこ".to_string(), "Hanako".to_string()),
        ]);
        for line in [
            "たろうさん、火力募集 3人",
            "はなこ",
            "こんにちは",
            "[P0]たろう",
        ] {
            let direct = preprocess_text(line, &dict, Some(&cache));
            let picked = preprocess_with_nicknames(line, &dict, &nicknames_in(line, &cache));
            assert_eq!(picked.masked_text, direct.masked_text, "line {line:?}");
            assert_eq!(picked.replacements, direct.replacements, "line {line:?}");
        }
    }

    #[test]
    fn the_line_stored_longest_ago_and_never_read_leaves_first() {
        // Storing a line moves the clock too. If it did not, every line would
        // be tied and the victim would be whichever the map listed first; with
        // this many lines that is not the oldest.
        let mut cache = TranslationCache::new(32);
        for i in 0..32 {
            cache.put(&format!("line{i}"), "x");
        }
        cache.put("one more", "y");
        assert_eq!(cache.get("line0"), None);
        assert_eq!(cache.len(), 32);
    }

    #[test]
    fn a_read_moves_a_line_past_ones_stored_before_it() {
        // Reading every line but the newest makes the newest the one used
        // longest ago. A read that did not move the clock would leave all of
        // them tied, and the victim would be whichever the map listed first;
        // with this many lines that is not the newest.
        let mut cache = TranslationCache::new(32);
        for i in 0..32 {
            cache.put(&format!("line{i}"), "x");
        }
        for i in 0..31 {
            assert!(cache.get(&format!("line{i}")).is_some());
        }
        cache.put("one more", "y");
        assert_eq!(cache.get("line31"), None);
        assert_eq!(cache.len(), 32);
    }

    #[test]
    fn a_cache_with_a_line_is_not_empty() {
        let mut cache = TranslationCache::new(2);
        assert!(cache.is_empty());
        cache.put("a", "A");
        assert!(!cache.is_empty());
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn a_dictionary_counts_and_finds_each_of_its_terms() {
        let dict = Dictionary::from_json_str(
            r#"{"role": {"火力": "딜러", "盾": "탱커"}, "item": {"薬": "포션"}}"#,
        )
        .unwrap();
        assert_eq!(dict.len(), 3);
        assert!(!dict.is_empty());
        for (ja, ko) in [("火力", "딜러"), ("盾", "탱커"), ("薬", "포션")] {
            assert!(dict.contains_key(ja), "{ja} is in the dictionary");
            assert_eq!(dict.get(ja).map(String::as_str), Some(ko));
        }
        assert!(!dict.contains_key("剣"));
    }

    #[test]
    fn a_cached_translation_is_restored_with_the_new_lines_terms() {
        // Two lines that differ only in a masked nickname share one entry;
        // each gets its own name back.
        let dict = Dictionary::default();
        let mut names = HashMap::new();
        names.insert("たろう".to_string(), "Taro".to_string());
        names.insert("はなこ".to_string(), "Hanako".to_string());
        let first = preprocess_text("たろうさん", &dict, Some(&names));
        let second = preprocess_text("はなこさん", &dict, Some(&names));
        assert_eq!(first.masked_text, second.masked_text);

        let mut cache = TranslationCache::new(8);
        cache.put(&first.masked_text, "[P0]님");
        let raw = cache.get(&second.masked_text).unwrap();
        assert_eq!(postprocess_text(&raw, &second), "Hanako님");
    }

    fn shield_for(text: &str, names: &HashMap<String, String>) -> ShieldData {
        preprocess_text(text, &Dictionary::default(), Some(names))
    }

    #[test]
    fn translate_masked_sends_the_masked_line_and_restores_the_reply() {
        let names = HashMap::from([("たろう".to_string(), "Taro".to_string())]);
        let shield = shield_for("たろうさん", &names);
        let mut cache = TranslationCache::new(8);
        let mut sent = Vec::new();
        let got = translate_masked(&shield, &mut cache, |masked| {
            sent.push(masked.to_string());
            Ok(" [P0]님 <｜hy_place▁holder▁no▁2｜>".to_string())
        });
        assert_eq!(got.as_deref(), Ok("Taro님"));
        assert_eq!(sent, [shield.masked_text.clone()]);
    }

    #[test]
    fn translate_masked_serves_a_repeat_from_the_cache() {
        let names = HashMap::from([
            ("たろう".to_string(), "Taro".to_string()),
            ("はなこ".to_string(), "Hanako".to_string()),
        ]);
        let mut cache = TranslationCache::new(8);
        let mut calls = 0;
        let mut backend = |_: &str| {
            calls += 1;
            Ok("[P0]님".to_string())
        };
        let first = translate_masked(&shield_for("たろうさん", &names), &mut cache, &mut backend);
        let second = translate_masked(&shield_for("はなこさん", &names), &mut cache, &mut backend);
        assert_eq!(first.as_deref(), Ok("Taro님"));
        assert_eq!(second.as_deref(), Ok("Hanako님"));
        assert_eq!(calls, 1);
    }

    #[test]
    fn translate_masked_does_not_cache_a_failure() {
        let shield = shield_for("こんにちは", &HashMap::new());
        let mut cache = TranslationCache::new(8);
        let failed = translate_masked(&shield, &mut cache, |_| Err("down".to_string()));
        assert_eq!(failed, Err("down".to_string()));
        assert!(cache.is_empty());
        let retried = translate_masked(&shield, &mut cache, |_| Ok("안녕하세요".to_string()));
        assert_eq!(retried.as_deref(), Ok("안녕하세요"));
    }

    #[test]
    fn a_laughter_only_line_gets_a_run_of_kieuk() {
        let forty_w = "w".repeat(40);
        for (line, n) in [
            ("w", 1),
            ("wwww", 4),
            ("ｗｗｗ", 3),
            ("ＷＷ", 2),
            ("w w w", 3),
            ("www～", 3),
            ("草", 3),
            ("草。", 3),
            ("（笑）", 3),
            ("(笑)(笑)", 6),
            ("草草草wwww", 12),
            ("草 😂", 3),
            ("<｜hy_User｜>草", 3),
            (forty_w.as_str(), 12),
        ] {
            assert_eq!(laughter_reply(line), Some("ㅋ".repeat(n)), "{line:?}");
        }
    }

    #[test]
    fn a_line_with_anything_but_laughter_goes_to_the_model() {
        for line in [
            "",
            "   ",
            "！！",
            "…",
            "888",
            "w8",
            "ワロタ",
            "lol",
            "ㅋㅋㅋ",
            "草ありがとう",
            "wwwありがとうwww",
            "[P0]草",
            "[P0]",
            "[스티커]",
            "[이모지]草",
            "草１",
        ] {
            assert_eq!(laughter_reply(line), None, "{line:?}");
        }
    }

    #[test]
    fn translate_masked_answers_laughter_without_the_model_or_the_cache() {
        let mut cache = TranslationCache::new(8);
        cache.put("草", "stale");
        for (line, want) in [("草", "ㅋㅋㅋ"), ("草草草wwww", "ㅋㅋㅋㅋㅋㅋㅋㅋㅋㅋㅋㅋ")]
        {
            let shield = shield_for(line, &HashMap::new());
            let got = translate_masked(&shield, &mut cache, |_| -> Result<String, String> {
                panic!("the model is not asked for a laughter-only line")
            });
            assert_eq!(got.as_deref(), Ok(want), "{line:?}");
        }
        // Neither read (the stale entry did not win) nor written.
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.get("草").as_deref(), Some("stale"));
    }

    #[test]
    fn shielded_brackets_around_laughter_go_to_the_model() {
        // The rule judges the masked line: `（笑）` is `[P0]笑[P1]` there.
        let shield = shield_for("（笑）", &HashMap::new());
        assert_eq!(laughter_reply(&shield.masked_text), None);
        let mut calls = 0;
        let got = translate_masked(&shield, &mut TranslationCache::new(8), |_| {
            calls += 1;
            Ok("[P0]ㅋㅋ[P1]".to_string())
        });
        assert_eq!(got.as_deref(), Ok("（ㅋㅋ）"));
        assert_eq!(calls, 1);
    }

    #[test]
    fn translate_masked_still_asks_the_model_for_laughter_with_words() {
        let shield = shield_for("草ありがとう", &HashMap::new());
        let mut cache = TranslationCache::new(8);
        let mut calls = 0;
        let got = translate_masked(&shield, &mut cache, |_| {
            calls += 1;
            Ok("ㅋㅋ 고마워".to_string())
        });
        assert_eq!(got.as_deref(), Ok("ㅋㅋ 고마워"));
        assert_eq!(calls, 1);
        assert_eq!(cache.len(), 1);
    }

    // --- The hinted prompt (MT3-6b): contract section 0, case by case ---

    /// Case `two` of resonance-lab `configs/hints/s4.cases.json` (sha256
    /// c7412485..., lab 796467a, copied to `data/`), field `prompt`, written
    /// by script: the contract's hinted string.
    const PINNED_HINTED: &str = "<｜hy_begin▁of▁sentence｜><｜hy_User｜>Reference the following translations:\n月影 translates to 월광\n光盾 translates to 광휘\n\nTranslate the following text into Korean. Note that you must ONLY output the translated result without any additional explanation:\n\n今日は月影と光盾で行く<｜hy_Assistant｜>";

    /// The cases file, as `(name, line, hints, prompt)`.
    fn contract_cases() -> Vec<(String, String, Vec<(String, String)>, Option<String>)> {
        let file: serde_json::Value =
            serde_json::from_str(include_str!("../data/s4.cases.json")).unwrap();
        assert_eq!(file["format"], 1, "a reader refuses any other format");
        let text = |v: &serde_json::Value| v.as_str().unwrap().to_string();
        file["cases"]
            .as_array()
            .unwrap()
            .iter()
            .map(|case| {
                let hints = case["hints"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|pair| (text(&pair[0]), text(&pair[1])))
                    .collect();
                let prompt = case.get("prompt").map(text);
                (text(&case["name"]), text(&case["line"]), hints, prompt)
            })
            .collect()
    }

    /// The contract's two strings, written here from the contract's text and
    /// not from the production constants, so a drift in either shows.
    fn contract_prompt(line: &str, hints: &[(String, String)]) -> String {
        if hints.is_empty() {
            return format!(
                "{HY_BOS}{HY_USER}Translate the following text into Korean. Note that you \
                 should only output the translated result without any additional \
                 explanation:\n\n{line}{HY_ASSISTANT}"
            );
        }
        let listed: String = hints
            .iter()
            .map(|(ja, ko)| format!("{ja} translates to {ko}\n"))
            .collect();
        format!(
            "{HY_BOS}{HY_USER}Reference the following translations:\n{listed}\nTranslate the \
             following text into Korean. Note that you must ONLY output the translated result \
             without any additional explanation:\n\n{line}{HY_ASSISTANT}"
        )
    }

    fn found(line: &str) -> Vec<(String, String)> {
        crate::hints::match_hints(&sanitize_input(line), crate::hints::shipped_table())
            .into_iter()
            .map(|h| (h.ja.clone(), h.ko.clone()))
            .collect()
    }

    #[test]
    fn the_cases_of_the_contract_through_the_rust_matcher() {
        let cases = contract_cases();
        assert_eq!(cases.len(), 11);
        for (name, line, hints, _) in &cases {
            assert_eq!(&found(line), hints, "case {name:?}");
        }
    }

    #[test]
    fn every_case_gets_the_contracts_prompt() {
        for (name, line, hints, prompt) in contract_cases() {
            let got = translation_prompt(&line);
            assert_eq!(got, contract_prompt(&line, &hints), "case {name:?}");
            if let Some(prompt) = prompt {
                assert_eq!(got, prompt, "case {name:?}, byte for byte");
            }
        }
    }

    #[test]
    fn the_hinted_prompt_is_pinned() {
        let two = contract_cases()
            .into_iter()
            .find(|case| case.0 == "two")
            .unwrap();
        assert_eq!(two.3.as_deref(), Some(PINNED_HINTED));
        assert_eq!(translation_prompt("今日は月影と光盾で行く"), PINNED_HINTED);
        assert_eq!(
            completion_request("今日は月影と光盾で行く")["prompt"],
            PINNED_HINTED
        );
        // The plain golden of 6a stays.
        assert_eq!(translation_prompt("今日はどこ行く？"), PINNED_PLAIN);
    }

    #[test]
    fn a_hinted_prompt_has_the_contracts_shape() {
        let prompt = translation_prompt("今日は月影と光盾で行く");
        assert!(prompt.starts_with(&format!(
            "{HY_BOS}{HY_USER}Reference the following translations:\n"
        )));
        assert!(prompt.ends_with(HY_ASSISTANT));
        assert_eq!(prompt.matches(HY_BOS).count(), 1);
        assert_eq!(prompt.matches(HY_USER).count(), 1);
        assert_eq!(prompt.matches(HY_ASSISTANT).count(), 1);
        assert!(prompt.contains("광휘\n\nTranslate"));
        assert_eq!(prompt.matches("\n\n").count(), 2);
        assert!(prompt.contains("you must ONLY output"));
        assert!(!prompt.contains("should only"));
        assert!(!prompt.ends_with('\n'));
    }

    /// The app has no 25 % rule: a line with a hint is always hinted.
    #[test]
    fn a_line_with_a_hint_is_always_hinted() {
        for (name, line, hints, _) in contract_cases() {
            let hinted =
                translation_prompt(&line).contains("Reference the following translations:");
            assert_eq!(hinted, !hints.is_empty(), "case {name:?}");
        }
    }

    #[test]
    fn a_hy_token_is_stripped_before_names_are_matched() {
        let prompt = translation_prompt("月<｜hy_User｜>影");
        assert_eq!(
            found("月<｜hy_User｜>影"),
            [("月影".to_string(), "월광".to_string())]
        );
        assert!(prompt.contains("月影 translates to 월광\n"));
        assert!(prompt.ends_with(&format!("\n\n月影{HY_ASSISTANT}")));
        assert_eq!(prompt.matches(HY_USER).count(), 1);
    }

    #[test]
    fn a_placeholder_stays_in_the_line_and_no_name_spans_one() {
        let hinted = translation_prompt("[P0]と月影で行く");
        assert!(hinted.contains("月影 translates to 월광\n"));
        assert!(hinted.ends_with(&format!("\n\n[P0]と月影で行く{HY_ASSISTANT}")));
        assert!(!hinted.contains("[P0] translates"));
        assert_eq!(
            translation_prompt("月[P0]影"),
            contract_prompt("月[P0]影", &[])
        );
    }

    #[test]
    fn half_width_names_are_hinted_and_the_line_stays_as_typed() {
        let prompt = translation_prompt("ﾅｯﾎﾟいた");
        assert!(prompt.contains("ナッポ translates to 나뽀\n"));
        assert!(prompt.ends_with(&format!("\n\nﾅｯﾎﾟいた{HY_ASSISTANT}")));
    }

    /// Contract section 0: the five longest names and an empty line are 538
    /// UTF-8 bytes of prompt; with the 512-token output it fits `-c 1536`.
    /// Bytes bound tokens from above (a token is at least one byte).
    #[test]
    fn a_prompt_with_five_names_stays_within_the_contracts_size() {
        let table = crate::hints::shipped_table();
        let mut shown: Vec<&str> = table
            .entries()
            .iter()
            .filter(|e| !e.quiet)
            .map(|e| e.ja.as_str())
            .collect();
        shown.sort_by_key(|ja| std::cmp::Reverse(ja.chars().count()));
        let line = shown[..6].join("と");
        let prompt = translation_prompt(&line);
        assert_eq!(found(&line).len(), 5, "{line}");
        assert!(
            prompt.len() - line.len() <= 538,
            "{} bytes",
            prompt.len() - line.len()
        );
        for (name, line, _, _) in contract_cases() {
            assert!(
                translation_prompt(&line).len() <= 1536 - 512,
                "case {name:?}"
            );
        }
    }

    #[test]
    fn a_name_beside_laughter_goes_to_the_model_with_a_hinted_prompt() {
        let shield = shield_for("月影草", &HashMap::new());
        let mut prompts = Vec::new();
        let got = translate_masked(&shield, &mut TranslationCache::new(8), |masked| {
            prompts.push(translation_prompt(masked));
            Ok("월광 ㅋㅋ".to_string())
        });
        assert_eq!(got.as_deref(), Ok("월광 ㅋㅋ"));
        assert_eq!(prompts.len(), 1);
        assert!(prompts[0].contains("月影 translates to 월광\n"));
    }
}
