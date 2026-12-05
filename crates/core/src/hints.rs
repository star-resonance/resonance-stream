//! Glossary hints for Hy-MT3's prompt: the hint table compiled in from
//! resonance-lab's `configs/hints/s4.json` (copied byte for byte to
//! `crates/core/data/`) and the matcher that finds its names in a line, a port
//! of lab's `glossary.match_hints` (resonance-lab
//! `.memory/active-issues/stream-contract.md`, section 0).

/// sha256 of `data/s4.json`, as the contract pins it.
pub const HINT_TABLE_SHA256: &str =
    "4689b3e081e2c4a3cd275ddc8870628eee4f677a4e66b7f977664e92446b621b";
/// sha256 of `data/s4.cases.json`, as the contract pins it.
pub const HINT_CASES_SHA256: &str =
    "c7412485ae940452fb0e9210cb406d27888f1aca3acde84837f0026f08a2fa2c";

/// The hint table as shipped (resonance-lab `configs/hints/s4.json`).
pub const HINT_TABLE_JSON: &str = include_str!("../data/s4.json");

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
}
