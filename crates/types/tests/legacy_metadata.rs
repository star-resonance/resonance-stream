//! What an installed 0.6.2-0.6.6 copy makes of the metadata this repo publishes (D-38): those copies
//! read the signed file into their own `GistMetadata`, which has no `model_hy` and no
//! `deny_unknown_fields`, so the new key is dropped and they keep reading the Gemma `model` entry.
//!
//! The structs below are field-for-field copies of `crates/types/src/lib.rs` at tag `v0.6.6`
//! (`VersionInfo`, `RemoteDictionary`, `GistMetadata`; identical at `v0.6.2`). Do not "update" them:
//! they stand for apps that are already installed.

use serde::Deserialize;

#[derive(Deserialize, Debug, Clone, Default)]
#[allow(dead_code)]
struct LegacyVersionInfo {
    latest_version: String,
    download_url: String,
    release_notes: String,
    #[serde(default)]
    sha256: String,
}

#[derive(Deserialize, Debug, Clone)]
#[allow(dead_code)]
struct LegacyRemoteDictionary {
    version: String,
    updated_at: String,
    #[serde(default)]
    sha256: String,
}

#[derive(Deserialize, Debug, Clone)]
#[allow(dead_code)]
struct LegacyGist {
    #[serde(default)]
    revision: u64,
    #[serde(default)]
    app: LegacyVersionInfo,
    model: LegacyVersionInfo,
    dictionary: LegacyRemoteDictionary,
}

/// `metadata/metadata.json` the way `metadata_publish_json` (`.github/scripts/metadata-lib.sh`)
/// publishes it: `revision` first, the dictionary's SHA-256 added, every other key as written.
fn published(revision: u64, dictionary_sha256: &str) -> String {
    let source: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(include_str!("../../../metadata/metadata.json")).unwrap();
    let mut out = serde_json::Map::new();
    out.insert("revision".into(), revision.into());
    out.extend(source);
    out["dictionary"]["sha256"] = dictionary_sha256.into();
    serde_json::to_string(&out).unwrap()
}

#[test]
fn an_installed_0_6_copy_reads_the_published_file_and_still_sees_gemma() {
    let text = published(4, &"c".repeat(64));
    assert!(
        text.contains("\"model_hy\""),
        "the published file carries model_hy"
    );

    let legacy: LegacyGist = serde_json::from_str(&text).expect("0.6.x parses it");
    assert_eq!(legacy.revision, 4);
    assert_eq!(legacy.model.latest_version, "1.1.0");
    assert_eq!(
        legacy.model.download_url,
        "https://huggingface.co/enjay27/TranslateGemma-Blue-Protocol-Translator-JA-KO/resolve/main/translategemma-4b-it-blueprotocol-ja2ko-q4_k_m.gguf"
    );
    assert_eq!(
        legacy.model.sha256,
        "7dc18e6bd8d3d7404f63e8996bb6d44bf35256a20406c1105e37c2424b96847d"
    );
    assert_eq!(legacy.dictionary.sha256, "c".repeat(64));
}

#[test]
fn the_current_app_reads_the_same_published_file_with_model_hy() {
    let text = published(4, &"c".repeat(64));
    let current: resonance_types::GistMetadata = serde_json::from_str(&text).unwrap();
    assert_eq!(current.model.latest_version, "1.1.0");
    assert_eq!(current.model_hy.unwrap().latest_version, "2.0.0");
}
