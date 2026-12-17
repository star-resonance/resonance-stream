//! The app's folders are named after its bundle identifier. The identifier changed from
//! `com.enjay.bpsr.resonance-stream` to `com.enjay.srchat` with the rename to SRchat, so a
//! user's model, chat logs, dictionary and settings sit in the old folder. On start the app
//! moves that folder to the new name; this is the decision, the app only passes the paths.

use std::path::{Path, PathBuf};

/// The bundle identifier before the rename; its folder is the one that moves.
pub const OLD_IDENTIFIER: &str = "com.enjay.bpsr.resonance-stream";

/// What [`migrate_dir`] did.
#[derive(Debug, PartialEq, Eq)]
pub enum Migration {
    /// No old folder: a fresh install, or already moved.
    NothingToMove,
    /// The old folder now has the new name.
    Moved,
    /// The whole folder could not be renamed (Windows will not rename a folder while a file in it
    /// is open, e.g. the in-game DLL a running game holds), so the entries were moved one by one;
    /// these stayed in the old folder.
    MovedExcept(Vec<String>),
    /// Both folders hold files: nothing moved, the old one stays as it is for the user.
    BothExist,
    /// The move failed (a file in use, no permission); the old folder is untouched. The text is
    /// the OS error.
    Failed(String),
}

/// The old folder of `new`: the same parent, named [`OLD_IDENTIFIER`].
pub fn old_dir_of(new: &Path) -> Option<PathBuf> {
    Some(new.parent()?.join(OLD_IDENTIFIER))
}

/// Moves the folder named [`OLD_IDENTIFIER`] beside `new` to `new`. A `new` folder that exists
/// but is empty (something made it before this ran) is replaced; one with files in it is never
/// touched.
pub fn migrate_dir(new: &Path) -> Migration {
    let Some(old) = old_dir_of(new) else {
        return Migration::NothingToMove;
    };
    if !old.is_dir() {
        return Migration::NothingToMove;
    }
    if new.exists() {
        if !new.is_dir() {
            return Migration::Failed(format!("{} is a file", new.display()));
        }
        match std::fs::read_dir(new).map(|mut entries| entries.next().is_none()) {
            Ok(true) => {
                if let Err(e) = std::fs::remove_dir(new) {
                    return Migration::Failed(e.to_string());
                }
            }
            Ok(false) => return Migration::BothExist,
            Err(e) => return Migration::Failed(e.to_string()),
        }
    }
    match std::fs::rename(&old, new) {
        Ok(()) => Migration::Moved,
        // Usually a file in it is open (the in-game DLL, with the game running): move what can move.
        Err(e) => match move_entries(&old, new) {
            Migration::Failed(why) => Migration::Failed(format!("{e}; {why}")),
            other => other,
        },
    }
}

/// Moves every entry of `old` into `new` one by one, for when the folder itself cannot be
/// renamed. An entry that cannot move, or whose name is already in `new`, stays in `old`.
pub fn move_entries(old: &Path, new: &Path) -> Migration {
    if let Err(e) = std::fs::create_dir_all(new) {
        return Migration::Failed(e.to_string());
    }
    let entries = match std::fs::read_dir(old) {
        Ok(entries) => entries,
        Err(e) => return Migration::Failed(e.to_string()),
    };
    let mut moved = 0;
    let mut left = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let target = new.join(&name);
        if !target.exists() && std::fs::rename(entry.path(), &target).is_ok() {
            moved += 1;
        } else {
            left.push(name.to_string_lossy().into_owned());
        }
    }
    if left.is_empty() {
        // Only an empty folder is left; if it will not go, it does no harm.
        let _ = std::fs::remove_dir(old);
        Migration::Moved
    } else if moved == 0 {
        Migration::Failed(format!("nothing could be moved: {}", left.join(", ")))
    } else {
        left.sort();
        Migration::MovedExcept(left)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A fresh parent folder per test (no tempfile crate in this one).
    fn parent() -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "srchat-migration-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn old_in(parent: &Path) -> PathBuf {
        parent.join(OLD_IDENTIFIER)
    }

    #[test]
    fn the_old_folder_is_a_sibling_named_by_the_old_identifier() {
        let new = Path::new("/roaming/com.enjay.srchat");
        assert_eq!(
            old_dir_of(new),
            Some(PathBuf::from("/roaming/com.enjay.bpsr.resonance-stream"))
        );
        assert_eq!(old_dir_of(Path::new("/")), None);
    }

    #[test]
    fn nothing_to_move_without_an_old_folder() {
        let p = parent();
        assert_eq!(migrate_dir(&p.join("new")), Migration::NothingToMove);
        assert!(!p.join("new").exists());
    }

    #[test]
    fn the_old_folder_moves_with_everything_in_it() {
        let p = parent();
        let old = old_in(&p);
        fs::create_dir_all(old.join("models")).unwrap();
        fs::write(old.join("config.json"), "{}").unwrap();
        fs::write(old.join("models/m.gguf"), "x").unwrap();

        let new = p.join("new");
        assert_eq!(migrate_dir(&new), Migration::Moved);
        assert!(!old.exists());
        assert_eq!(fs::read_to_string(new.join("config.json")).unwrap(), "{}");
        assert_eq!(fs::read_to_string(new.join("models/m.gguf")).unwrap(), "x");
    }

    #[test]
    fn an_empty_new_folder_does_not_block_the_move() {
        let p = parent();
        let old = old_in(&p);
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("config.json"), "{}").unwrap();
        let new = p.join("new");
        fs::create_dir_all(&new).unwrap();

        assert_eq!(migrate_dir(&new), Migration::Moved);
        assert!(new.join("config.json").exists());
        assert!(!old.exists());
    }

    #[test]
    fn a_new_folder_with_files_is_never_touched() {
        let p = parent();
        let old = old_in(&p);
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("config.json"), "old").unwrap();
        let new = p.join("new");
        fs::create_dir_all(&new).unwrap();
        fs::write(new.join("config.json"), "new").unwrap();

        assert_eq!(migrate_dir(&new), Migration::BothExist);
        assert_eq!(fs::read_to_string(new.join("config.json")).unwrap(), "new");
        assert_eq!(fs::read_to_string(old.join("config.json")).unwrap(), "old");
    }

    #[test]
    fn a_second_run_finds_nothing_to_move() {
        let p = parent();
        fs::create_dir_all(old_in(&p)).unwrap();
        let new = p.join("new");
        assert_eq!(migrate_dir(&new), Migration::Moved);
        assert_eq!(migrate_dir(&new), Migration::NothingToMove);
    }

    #[test]
    fn a_file_where_the_new_folder_goes_is_a_failure_not_a_loss() {
        let p = parent();
        let old = old_in(&p);
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("config.json"), "old").unwrap();
        let new = p.join("new");
        fs::write(&new, "a file").unwrap();

        assert!(matches!(migrate_dir(&new), Migration::Failed(_)));
        assert!(old.join("config.json").exists());
    }

    #[test]
    fn entries_that_cannot_move_stay_in_the_old_folder() {
        let p = parent();
        let old = old_in(&p);
        fs::create_dir_all(old.join("models")).unwrap();
        fs::create_dir_all(old.join("bin")).unwrap();
        fs::write(old.join("config.json"), "{}").unwrap();
        fs::write(old.join("bin/dll"), "locked").unwrap();
        let new = p.join("new");
        // The name is taken in the new folder, the same effect on the move as a locked entry.
        fs::create_dir_all(new.join("bin")).unwrap();

        assert_eq!(
            move_entries(&old, &new),
            Migration::MovedExcept(vec!["bin".to_string()])
        );
        assert!(new.join("config.json").exists());
        assert!(new.join("models").exists());
        assert_eq!(fs::read_to_string(old.join("bin/dll")).unwrap(), "locked");
        assert!(!old.join("config.json").exists());
    }

    #[test]
    fn when_every_entry_moves_the_old_folder_is_removed() {
        let p = parent();
        let old = old_in(&p);
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("config.json"), "{}").unwrap();
        let new = p.join("new");

        assert_eq!(move_entries(&old, &new), Migration::Moved);
        assert!(!old.exists());
        assert!(new.join("config.json").exists());
    }

    #[test]
    fn when_nothing_can_move_it_is_a_failure() {
        let p = parent();
        let old = old_in(&p);
        fs::create_dir_all(old.join("bin")).unwrap();
        let new = p.join("new");
        fs::create_dir_all(new.join("bin")).unwrap();

        assert!(matches!(move_entries(&old, &new), Migration::Failed(_)));
        assert!(old.join("bin").exists());
    }
}
