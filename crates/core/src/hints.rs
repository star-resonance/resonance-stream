//! Glossary hints for Hy-MT3's prompt: the hint table compiled in from
//! resonance-lab's `configs/hints/s4.json` (copied byte for byte to
//! `crates/core/data/`) and the matcher that finds its names in a line, a port
//! of lab's `glossary.match_hints` (resonance-lab
//! `.memory/active-issues/stream-contract.md`, section 0).

use std::cmp::Reverse;

use unicode_normalization::UnicodeNormalization;

/// sha256 of `data/s4.json`, as the contract pins it.
pub const HINT_TABLE_SHA256: &str =
    "25c94116170d9314be3c9c90117f47330adc17facdc5a052aba2b2e4990be8c2";
/// sha256 of `data/s4.cases.json`, as the contract pins it.
pub const HINT_CASES_SHA256: &str =
    "c7412485ae940452fb0e9210cb406d27888f1aca3acde84837f0026f08a2fa2c";

/// The only hint table format this app reads; any other is refused.
pub const HINT_TABLE_FORMAT: u64 = 1;
/// The most hints one line gets (the contract's cap).
pub const HINT_CAP: usize = 5;

/// The hint table as shipped (resonance-lab `configs/hints/s4.json`).
pub const HINT_TABLE_JSON: &str = include_str!("../data/s4.json");

/// One name of the table: its Japanese (NFKC), the Korean the prompt gives
/// for it, and whether it is `quiet` (it covers its span in a line but is
/// never shown as a hint). The file's `kind` is checked and not kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HintEntry {
    pub ja: String,
    pub ko: String,
    pub quiet: bool,
}

/// The hint table: entries in file order (sorted by `ja` code point), which
/// is the matcher's last tie-break, and the most hints one line gets.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HintTable {
    entries: Vec<HintEntry>,
    cap: usize,
}

impl HintTable {
    pub fn from_entries(entries: Vec<HintEntry>, cap: usize) -> Self {
        Self { entries, cap }
    }

    pub fn entries(&self) -> &[HintEntry] {
        &self.entries
    }

    pub fn cap(&self) -> usize {
        self.cap
    }

    /// Reads a hint table file (format 1), or says why it cannot.
    pub fn parse(json: &str) -> Result<Self, String> {
        let file: serde_json::Value =
            serde_json::from_str(json).map_err(|e| format!("not JSON: {e}"))?;
        let format = file.get("format").and_then(|v| v.as_u64());
        if format != Some(HINT_TABLE_FORMAT) {
            return Err(format!(
                "format {format:?}, this app reads {HINT_TABLE_FORMAT}"
            ));
        }
        let cap = file.get("cap").and_then(|v| v.as_u64());
        if cap != Some(HINT_CAP as u64) {
            return Err(format!("cap {cap:?}, the contract says {HINT_CAP}"));
        }
        let list = file
            .get("entries")
            .and_then(|v| v.as_array())
            .ok_or("no entries")?;
        let mut entries: Vec<HintEntry> = Vec::with_capacity(list.len());
        for (n, item) in list.iter().enumerate() {
            let text = |field: &str| {
                item.get(field)
                    .and_then(|v| v.as_str())
                    .ok_or(format!("entry {n}: no {field}"))
            };
            let (ja, ko, kind) = (text("ja")?, text("ko")?, text("kind")?);
            let quiet = item
                .get("quiet")
                .and_then(|v| v.as_bool())
                .ok_or(format!("entry {n}: no quiet"))?;
            if !["official", "chat", "required"].contains(&kind) {
                return Err(format!("entry {n} ({ja}): kind {kind:?}"));
            }
            if ja.chars().count() < 2 {
                return Err(format!("entry {n} ({ja}): shorter than 2 characters"));
            }
            if ja.nfkc().collect::<String>() != ja {
                return Err(format!("entry {n} ({ja}): not NFKC"));
            }
            // Both go into the prompt as they are: no turn tag, no line break.
            if [ja, ko]
                .iter()
                .any(|t| t.contains("<｜") || t.contains('\n'))
            {
                return Err(format!("entry {n} ({ja}): a Hy token or a newline"));
            }
            if entries.iter().any(|e| e.ja == ja) {
                return Err(format!("entry {n} ({ja}): listed twice"));
            }
            entries.push(HintEntry {
                ja: ja.to_string(),
                ko: ko.to_string(),
                quiet,
            });
        }
        Ok(Self::from_entries(entries, HINT_CAP))
    }
}

/// `json`'s table, or the empty table (no hints: every prompt is plain, the
/// contract's fallback) with a warning that says why.
pub fn load_or_empty(json: &str) -> HintTable {
    HintTable::parse(json).unwrap_or_else(|why| {
        log::warn!("glossary hint table refused ({why}): every prompt is plain");
        HintTable::default()
    })
}

lazy_static::lazy_static! {
    static ref SHIPPED: HintTable = load_or_empty(HINT_TABLE_JSON);
}

/// The compiled-in table, read once (empty if it fails its checks).
pub fn shipped_table() -> &'static HintTable {
    &SHIPPED
}

/// The names of `table` found in `line`, as the hints of its prompt, in order
/// of first appearance: lab's `glossary.match_hints`.
///
/// The line is NFKC-normalised for matching only. Every occurrence of every
/// name (overlapping ones too) is a candidate; candidates are taken longest
/// first (in code points), then leftmost, then in table order, each only if
/// none of its characters is taken yet. A name counts once, at its first
/// taken occurrence; quiet names are dropped; past `cap`, the longest (ties:
/// leftmost) stay. The result is in order of first appearance.
pub fn match_hints<'a>(line: &str, table: &'a HintTable) -> Vec<&'a HintEntry> {
    match_hint_spans(line, table)
        .into_iter()
        .map(|(_, entry)| entry)
        .collect()
}

/// [`match_hints`] with the start of each hint's first taken occurrence,
/// in `char`s of the NFKC-normalised line.
pub fn match_hint_spans<'a>(line: &str, table: &'a HintTable) -> Vec<(usize, &'a HintEntry)> {
    let text: Vec<char> = line.nfkc().collect();
    let mut found: Vec<(Reverse<usize>, usize, usize)> = Vec::new();
    for (n, entry) in table.entries.iter().enumerate() {
        let key: Vec<char> = entry.ja.chars().collect();
        if key.is_empty() || key.len() > text.len() {
            continue;
        }
        for start in 0..=text.len() - key.len() {
            if text[start..start + key.len()] == key[..] {
                found.push((Reverse(key.len()), start, n));
            }
        }
    }
    found.sort();
    let mut taken = vec![false; text.len()];
    let mut first: Vec<Option<usize>> = vec![None; table.entries.len()];
    for (Reverse(len), start, n) in found {
        let span = start..start + len;
        if taken[span.clone()].iter().any(|&t| t) {
            continue;
        }
        taken[span].iter_mut().for_each(|t| *t = true);
        first[n] = Some(first[n].map_or(start, |s| s.min(start)));
    }
    let mut shown: Vec<(usize, usize)> = first
        .iter()
        .enumerate()
        .filter_map(|(n, start)| start.map(|s| (s, n)))
        .filter(|&(_, n)| !table.entries[n].quiet)
        .collect();
    if shown.len() > table.cap {
        shown.sort_by_key(|&(s, n)| (Reverse(table.entries[n].ja.chars().count()), s));
        shown.truncate(table.cap);
    }
    shown.sort();
    shown
        .into_iter()
        .map(|(s, n)| (s, &table.entries[n]))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    fn sha256_hex(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// The two files are the contract's. To update them: copy both files
    /// unchanged from resonance-lab `configs/hints/`, set both constants to
    /// the hashes the contract names (this test prints the actual ones),
    /// rerun the cases and regenerate the goldens; amend the decision row.
    #[test]
    fn the_hint_files_are_the_contracts() {
        let files = [
            (
                "data/s4.json",
                &include_bytes!("../data/s4.json")[..],
                HINT_TABLE_SHA256,
            ),
            (
                "data/s4.cases.json",
                &include_bytes!("../data/s4.cases.json")[..],
                HINT_CASES_SHA256,
            ),
        ];
        for (name, bytes, pinned) in files {
            let actual = sha256_hex(bytes);
            assert_eq!(
                actual, pinned,
                "{name}: sha256 {actual}, the contract pins {pinned}. Copy both files from \
                 resonance-lab configs/hints/ unchanged and update both constants together."
            );
        }
    }

    // --- The matcher: lab's tests/test_glossary.py, ported ---

    /// Made-up names in the shapes of the shipped glossary, the Korean made
    /// up too (lab's HINT_TERMS / HINT_REQUIRED, expanded as lab expands them:
    /// an unconfirmed name is quiet).
    fn made_up_table() -> HintTable {
        let e = |ja: &str, ko: &str, quiet: bool| HintEntry {
            ja: ja.to_string(),
            ko: ko.to_string(),
            quiet,
        };
        HintTable::from_entries(
            vec![
                e("星詠型", "별읽기 계열", false),
                e("星詠", "별읽기", false),
                e("ホシヨミ", "별읽기", false),
                e("ほしよみ", "별읽기", false),
                e("蝕・月塔の遺跡", "침식・달탑 유적", false),
                e("月塔", "달탑", false),
                e("月塔の遺跡", "달탑 유적", false),
                e("蝕・ルナの夢領域", "침식・루나의 꿈", true),
                e("ルナの夢領域", "침식・루나의 꿈", true),
                e("カニグモ", "게거미", false),
                e("ルナ", "루나", false),
                e("金ポコ", "포코・금빛", false),
                e("ポコ", "포코", false),
            ],
            5,
        )
    }

    fn hints(line: &str, table: &HintTable) -> Vec<(String, String)> {
        match_hints(line, table)
            .into_iter()
            .map(|h| (h.ja.clone(), h.ko.clone()))
            .collect()
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(ja, ko)| (ja.to_string(), ko.to_string()))
            .collect()
    }

    #[test]
    fn each_japanese_form_hints_the_korean_of_its_own_register() {
        let t = made_up_table();
        assert_eq!(hints("星詠型どこ", &t), pairs(&[("星詠型", "별읽기 계열")]));
        assert_eq!(hints("星詠どこ", &t), pairs(&[("星詠", "별읽기")]));
        assert_eq!(hints("カニグモ行く", &t), pairs(&[("カニグモ", "게거미")]));
        assert_eq!(hints("ポコいる", &t), pairs(&[("ポコ", "포코")]));
    }

    #[test]
    fn the_longest_name_wins_over_the_shorter_one_inside_it() {
        let t = made_up_table();
        assert_eq!(
            hints("蝕・月塔の遺跡いく", &t),
            pairs(&[("蝕・月塔の遺跡", "침식・달탑 유적")])
        );
        assert_eq!(
            hints("月塔の遺跡いく", &t),
            pairs(&[("月塔の遺跡", "달탑 유적")])
        );
        assert_eq!(
            hints("金ポコとポコ", &t),
            pairs(&[("金ポコ", "포코・금빛"), ("ポコ", "포코")])
        );
    }

    #[test]
    fn a_name_twice_in_a_line_is_one_hint() {
        assert_eq!(
            hints("星詠と星詠", &made_up_table()),
            pairs(&[("星詠", "별읽기")])
        );
    }

    #[test]
    fn on_equal_length_the_leftmost_name_wins_and_names_never_overlap() {
        let e = |ja: &str, ko: &str| HintEntry {
            ja: ja.to_string(),
            ko: ko.to_string(),
            quiet: false,
        };
        // Table order puts イウ first: position, not table order, decides.
        let t = HintTable::from_entries(vec![e("イウ", "나"), e("アイ", "가")], 5);
        assert_eq!(hints("アイウ", &t), pairs(&[("アイ", "가")]));
        assert_eq!(
            hints("イウアイ", &t),
            pairs(&[("イウ", "나"), ("アイ", "가")])
        );
    }

    #[test]
    fn overlapping_occurrences_of_one_name_count_once() {
        let t = HintTable::from_entries(
            vec![HintEntry {
                ja: "ポッポ".to_string(),
                ko: "뽀뽀".to_string(),
                quiet: false,
            }],
            5,
        );
        assert_eq!(hints("ポッポッポ", &t), pairs(&[("ポッポ", "뽀뽀")]));
    }

    #[test]
    fn a_quiet_name_covers_its_span_and_is_never_shown() {
        let t = made_up_table();
        // Unconfirmed: no hint, and its ルナ is not hinted either.
        assert_eq!(hints("ルナの夢領域いく", &t), pairs(&[]));
        assert_eq!(hints("ルナいる", &t), pairs(&[("ルナ", "루나")]));
        assert_eq!(hints("ルナの夢領域とポコ", &t), pairs(&[("ポコ", "포코")]));
    }

    #[test]
    fn halfwidth_katakana_matches_and_the_hint_shows_the_normalised_form() {
        assert_eq!(
            hints("ﾎｼﾖﾐ募集", &made_up_table()),
            pairs(&[("ホシヨミ", "별읽기")])
        );
    }

    #[test]
    fn a_line_without_a_name_has_no_hints() {
        assert!(match_hints("こんばんは", &made_up_table()).is_empty());
        assert!(match_hints("", &made_up_table()).is_empty());
    }

    #[test]
    fn the_cap_keeps_the_longest_names_and_lists_them_in_line_order() {
        let names = [
            ("アカ", "가"),
            ("イイイ", "나"),
            ("ウウウウ", "다"),
            ("エエエエエ", "라"),
            ("オオオオオオ", "마"),
            ("カカカカカカカ", "바"),
        ];
        let entries: Vec<HintEntry> = names
            .iter()
            .map(|(ja, ko)| HintEntry {
                ja: ja.to_string(),
                ko: ko.to_string(),
                quiet: false,
            })
            .collect();
        let line = "カカカカカカカ アカ オオオオオオ イイイ エエエエエ ウウウウ";
        let five = HintTable::from_entries(entries.clone(), 5);
        assert_eq!(
            hints(line, &five),
            pairs(&[
                ("カカカカカカカ", "바"),
                ("オオオオオオ", "마"),
                ("イイイ", "나"),
                ("エエエエエ", "라"),
                ("ウウウウ", "다"),
            ])
        );
        let two = HintTable::from_entries(entries, 2);
        assert_eq!(
            hints(line, &two),
            pairs(&[("カカカカカカカ", "바"), ("オオオオオオ", "마")])
        );
        // A pure function of the line and the table.
        assert_eq!(hints(line, &five), hints(line, &five));
    }

    // --- The loader ---

    fn shipped() -> HintTable {
        HintTable::parse(HINT_TABLE_JSON).expect("the shipped table parses")
    }

    #[test]
    fn the_shipped_table_is_103_names_89_shown_14_quiet_with_cap_5() {
        let t = shipped();
        assert_eq!(t.entries().len(), 103);
        assert_eq!(t.entries().iter().filter(|e| !e.quiet).count(), 89);
        assert_eq!(t.entries().iter().filter(|e| e.quiet).count(), 14);
        assert_eq!(t.cap(), 5);
        // What the translator uses is this table, not the empty fallback.
        assert_eq!(shipped_table(), &t);
    }

    #[test]
    fn the_shipped_table_is_glossary_2_5_1() {
        let v: serde_json::Value = serde_json::from_str(HINT_TABLE_JSON).unwrap();
        assert_eq!(v["glossary_doc_version"], "2.5.1");
        assert_eq!(v["glossary_season"], "S4");
    }

    #[test]
    fn the_2_5_1_names_are_hinted() {
        let t = shipped();
        // Expected pairs are the output of lab's `glossary.match_hints` (796467a).
        for (line, want) in [
            ("今日は金銀ナッポ行く", &[("金銀ナッポ", "금은나뽀")][..]),
            ("金ナッポ出た", &[("金ナッポ", "금나뽀")]),
            (
                "金ナポと銀なっぽ",
                &[("金ナポ", "금나뽀"), ("銀なっぽ", "은나뽀")],
            ),
            ("ナイトメア強い", &[("ナイトメア", "나이트메어")]),
            ("メアだけ", &[("メア", "나이트메어")]),
            (
                "周回と重し買った",
                &[("周回", "주회"), ("重し買った", "재미있었어요")],
            ),
            ("ナイトメアが[P0]に来た", &[("ナイトメア", "나이트메어")]),
        ] {
            assert_eq!(hints(line, &t), pairs(want), "{line}");
        }
    }

    #[test]
    fn the_shipped_keys_are_sorted_unique_nfkc_and_two_characters_or_more() {
        use unicode_normalization::UnicodeNormalization;
        let t = shipped();
        let keys: Vec<&str> = t.entries().iter().map(|e| e.ja.as_str()).collect();
        let mut sorted = keys.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(keys, sorted, "sorted by code point, each once");
        for key in keys {
            assert!(key.chars().count() >= 2, "{key}");
            assert_eq!(key.nfkc().collect::<String>(), key, "{key}");
        }
    }

    /// A placeholder `[Pn]` is ASCII in the masked line: a key holding none of
    /// its characters cannot match across one. No key or Korean holds a Hy
    /// token either, so a hint cannot bring one into the prompt.
    #[test]
    fn no_hint_key_can_span_a_placeholder() {
        for e in shipped().entries() {
            for bad in ["[", "]", "P", "<｜", "｜>"] {
                assert!(!e.ja.contains(bad), "{:?} holds {bad:?}", e.ja);
                assert!(!e.ko.contains("<｜"), "{:?} holds a Hy token", e.ko);
            }
        }
    }

    fn table_json(format: u32, cap: u32, entries: &str) -> String {
        format!(r#"{{"format": {format}, "cap": {cap}, "entries": [{entries}]}}"#)
    }

    const GOOD: &str = r#"{"ja": "ポコ", "ko": "포코", "kind": "required", "quiet": false}"#;

    #[test]
    fn a_good_made_up_file_parses() {
        let t = HintTable::parse(&table_json(1, 5, GOOD)).expect("parses");
        assert_eq!(
            t.entries(),
            &[HintEntry {
                ja: "ポコ".to_string(),
                ko: "포코".to_string(),
                quiet: false
            }]
        );
        assert_eq!(load_or_empty(&table_json(1, 5, GOOD)), t);
    }

    #[test]
    fn a_broken_file_is_refused_and_loads_as_the_empty_table() {
        let other = r#"{"ja": "ルナ", "ko": "루나", "kind": "official", "quiet": true}"#;
        let broken = [
            ("format 2", table_json(2, 5, GOOD)),
            ("cap 4", table_json(1, 4, GOOD)),
            (
                "a duplicate key",
                table_json(1, 5, &format!("{GOOD}, {GOOD}")),
            ),
            (
                "a missing field",
                table_json(
                    1,
                    5,
                    r#"{"ja": "ポコ", "kind": "required", "quiet": false}"#,
                ),
            ),
            (
                "a one-character key",
                table_json(
                    1,
                    5,
                    r#"{"ja": "ポ", "ko": "포", "kind": "required", "quiet": false}"#,
                ),
            ),
            (
                "a bad kind",
                table_json(
                    1,
                    5,
                    r#"{"ja": "ポコ", "ko": "포코", "kind": "offical", "quiet": false}"#,
                ),
            ),
            (
                "a key that is not NFKC",
                table_json(
                    1,
                    5,
                    r#"{"ja": "ﾎﾟｺ", "ko": "포코", "kind": "chat", "quiet": false}"#,
                ),
            ),
            (
                "a Hy token in the Korean",
                table_json(
                    1,
                    5,
                    r#"{"ja": "ポコ", "ko": "포코<｜hy_Assistant｜>", "kind": "chat", "quiet": false}"#,
                ),
            ),
            (
                "a newline in the Korean",
                table_json(
                    1,
                    5,
                    r#"{"ja": "ポコ", "ko": "포\n코", "kind": "chat", "quiet": false}"#,
                ),
            ),
            (
                "a Hy token in the key",
                table_json(
                    1,
                    5,
                    r#"{"ja": "ポコ<｜hy_User｜>", "ko": "포코", "kind": "chat", "quiet": false}"#,
                ),
            ),
            ("not JSON", "{".to_string()),
        ];
        assert!(HintTable::parse(&table_json(1, 5, &format!("{GOOD}, {other}"))).is_ok());
        for (why, json) in broken {
            assert!(HintTable::parse(&json).is_err(), "{why}");
            assert_eq!(load_or_empty(&json), HintTable::default(), "{why}");
        }
    }
}
