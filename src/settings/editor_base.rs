use std::fmt::{Display, Formatter};
use std::fs::{read, remove_file, File};
use std::io::{self, Seek, Write};
use std::path::Path;
use std::time::{Duration, Instant};

/// How long a warning has to be shown before saving again confirms it, so that a double-click doesn't.
const CONFIRM_DELAY: Duration = Duration::from_secs(1);

/// The text of the settings file as it's shown in the settings editor. imgui-rs would cut it off at a NUL.
pub fn editor_text(src: &str) -> String {
    src.replace(['\r', '\0'], "")
}

pub enum SaveResult {
    Saved,
    /// Saved, but the new settings can't be applied
    SavedWithError,
    /// Not saved, since the file was changed outside the game
    Conflict,
    Failed(io::Error),
}

// These are shown in a popup, which is a single line that disappears after a few seconds
impl Display for SaveResult {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Saved => write!(f, "Settings saved"),
            Self::SavedWithError => write!(f, "Saved, but the file has an error. The last valid settings stay active"),
            Self::Conflict => write!(f, "Not saved: the file was changed outside the game. Save again to overwrite it"),
            Self::Failed(err) => write!(f, "Not saved: {err}"),
        }
    }
}

/// Replaces the content of `file`. It isn't emptied first, so that it keeps its space on a full disk in case
/// the old content has to be restored.
fn overwrite(file: &mut File, content: &[u8]) -> io::Result<()> {
    file.rewind()?;
    file.write_all(content)?;
    file.set_len(content.len() as u64)
}

/// The text of the settings file that the editor started from. This is what tells unsaved edits and changes
/// made outside the game apart, so that neither of them gets lost without the player knowing.
pub struct EditorBase {
    text: String,
    /// The changed text that [EditorBase::save] refused to overwrite, and when it first did
    conflict: Option<(String, Instant)>,
}

impl EditorBase {
    pub fn new(src: &str) -> Self {
        Self {
            text: editor_text(src),
            conflict: None,
        }
    }

    /// Returns what to show when the editor is opened, or None if `text` has unsaved edits.
    pub fn reopen(&mut self, text: &str, src: &str) -> Option<String> {
        self.conflict = None;
        if text != self.text {
            return None;
        }
        self.text = editor_text(src);
        Some(self.text.clone())
    }

    /// Returns whether `text` was written to `path`. If the file was changed outside the game, it's only
    /// overwritten by saving again after [CONFIRM_DELAY], and only if it didn't change again since the warning.
    /// If writing fails, the old content is restored. If that fails too, whatever is left is the new base.
    pub fn save(&mut self, path: &Path, text: &str, now: Instant) -> io::Result<bool> {
        self.save_with(path, text, now, overwrite)
    }

    fn save_with(
        &mut self, path: &Path, text: &str, now: Instant,
        mut overwrite: impl FnMut(&mut File, &[u8]) -> io::Result<()>,
    ) -> io::Result<bool> {
        let old = match read(path) {
            Ok(old) => Some(old),
            Err(err) if err.kind() == io::ErrorKind::NotFound => None,
            Err(err) => return Err(err),
        };
        if let Some(old) = &old && !self.can_overwrite(old, now)? {
            return Ok(false);
        }
        let mut file = File::options().write(true).create(true).truncate(false).open(path)?;
        if let Err(err) = overwrite(&mut file, text.as_bytes()) {
            let restored = match &old {
                Some(old) => overwrite(&mut file, old),
                None => {
                    drop(file);
                    remove_file(path)
                }
            };
            let current = read(path).ok();
            if current != old {
                tracing::error!("Could not restore the settings file after a failed save: {restored:?}");
                *self = Self::new(&String::from_utf8_lossy(&current.unwrap_or_default()));
            }
            return Err(err);
        }
        *self = Self::new(text);
        Ok(true)
    }

    /// Whether the file with the content `old` can be overwritten without losing changes made outside the game.
    fn can_overwrite(&mut self, old: &[u8], now: Instant) -> io::Result<bool> {
        // A failed save can leave part of a character behind, which must not block saving again
        let current = editor_text(&String::from_utf8_lossy(old));
        if current == self.text {
            return Ok(true);
        }
        str::from_utf8(old).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        match &self.conflict {
            Some((text, warned)) if *text == current => Ok(now.duration_since(*warned) >= CONFIRM_DELAY),
            _ => {
                self.conflict = Some((current, now));
                Ok(false)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::tests::TempToml;
    use std::fs::{metadata, read_to_string, set_permissions, write};

    const BASE: &str = "style = \"pretty\"\n";
    const EDITED: &str = "style = \"simple\"\n";
    const OUTSIDE: &str = "debugging = true\n";
    const OUTSIDE_2: &str = "debugging = false\n";

    /// A file that the editor started from, and that was changed outside the game since then
    fn changed_outside(name: &str) -> (TempToml, EditorBase) {
        let file = TempToml::new(name);
        write(&file.0, OUTSIDE).unwrap();
        (file, EditorBase::new(BASE))
    }

    fn read(file: &TempToml) -> String {
        read_to_string(&file.0).unwrap()
    }

    /// Saves as if the disk was full, so that only half of `text` gets written
    fn save_to_full_disk(base: &mut EditorBase, file: &TempToml, text: &str, can_restore: bool) {
        let err = base.save_with(&file.0, text, Instant::now(), |file, content| {
            if content == text.as_bytes() {
                file.write_all(&content[..content.len() / 2])?;
            } else if can_restore {
                return overwrite(file, content);
            }
            Err(io::ErrorKind::StorageFull.into())
        }).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::StorageFull);
    }

    #[test]
    fn unedited_text_follows_the_file() {
        let mut base = EditorBase::new(BASE);
        assert_eq!(base.reopen(BASE, OUTSIDE).as_deref(), Some(OUTSIDE));
        assert_eq!(base.reopen(OUTSIDE, OUTSIDE_2).as_deref(), Some(OUTSIDE_2));

        let file = TempToml::new("follows");
        write(&file.0, OUTSIDE_2).unwrap();
        assert!(base.save(&file.0, EDITED, Instant::now()).unwrap());
        assert_eq!(read(&file), EDITED);
    }

    #[test]
    fn edits_are_kept() {
        let (file, mut base) = changed_outside("edits");
        assert_eq!(base.reopen(EDITED, OUTSIDE), None);
        // Still based on the old text
        assert!(!base.save(&file.0, EDITED, Instant::now()).unwrap());
    }

    #[test]
    fn saved_text_is_the_new_base() {
        let file = TempToml::new("new-base");
        write(&file.0, BASE).unwrap();
        let mut base = EditorBase::new(BASE);
        assert!(base.save(&file.0, EDITED, Instant::now()).unwrap());
        assert!(base.save(&file.0, BASE, Instant::now()).unwrap());
        assert_eq!(read(&file), BASE);
        assert_eq!(base.reopen(BASE, OUTSIDE).as_deref(), Some(OUTSIDE));
    }

    #[test]
    fn conflict_blocks_once() {
        let (file, mut base) = changed_outside("conflict");
        let now = Instant::now();
        assert!(!base.save(&file.0, EDITED, now).unwrap());
        assert_eq!(read(&file), OUTSIDE);
        assert!(base.save(&file.0, EDITED, now + CONFIRM_DELAY).unwrap());
        assert_eq!(read(&file), EDITED);

        // The confirmation was only for that one time
        write(&file.0, OUTSIDE).unwrap();
        assert!(!base.save(&file.0, EDITED, now + CONFIRM_DELAY * 2).unwrap());
        assert_eq!(read(&file), OUTSIDE);
    }

    #[test]
    fn double_click_does_not_confirm() {
        let (file, mut base) = changed_outside("double-click");
        let now = Instant::now();
        // Clicking again and again doesn't restart the wait either
        for millis in [0, 0, 200, 600, 999] {
            assert!(!base.save(&file.0, EDITED, now + Duration::from_millis(millis)).unwrap());
            assert_eq!(read(&file), OUTSIDE);
        }
        assert!(base.save(&file.0, EDITED, now + Duration::from_millis(1000)).unwrap());
        assert_eq!(read(&file), EDITED);
    }

    #[test]
    fn changing_again_after_the_warning_blocks_again() {
        let (file, mut base) = changed_outside("changed-again");
        let now = Instant::now();
        assert!(!base.save(&file.0, EDITED, now).unwrap());
        write(&file.0, OUTSIDE_2).unwrap();
        // The wait starts again as well
        for _ in 0..2 {
            assert!(!base.save(&file.0, EDITED, now + CONFIRM_DELAY).unwrap());
            assert_eq!(read(&file), OUTSIDE_2);
        }
        assert!(base.save(&file.0, EDITED, now + CONFIRM_DELAY * 2).unwrap());
    }

    #[test]
    fn reopening_resets_the_confirmation() {
        let (file, mut base) = changed_outside("reopening");
        let now = Instant::now();
        assert!(!base.save(&file.0, EDITED, now).unwrap());
        assert_eq!(base.reopen(EDITED, OUTSIDE), None);
        assert!(!base.save(&file.0, EDITED, now + CONFIRM_DELAY).unwrap());
        assert_eq!(read(&file), OUTSIDE);
    }

    #[test]
    fn missing_file_is_no_conflict() {
        let (file, mut base) = changed_outside("missing");
        remove_file(&file.0).unwrap();
        assert!(base.save(&file.0, EDITED, Instant::now()).unwrap());
        assert_eq!(read(&file), EDITED);
    }

    #[test]
    fn unreadable_file_is_not_overwritten() {
        let file = TempToml::new("unreadable");
        write(&file.0, [0xFF, 0xFE]).unwrap();
        // Nothing could be loaded at startup
        let mut base = EditorBase::new("");
        let now = Instant::now();
        for i in 0..2 {
            let err = base.save(&file.0, "", now + CONFIRM_DELAY * i).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        }
        assert_eq!(std::fs::read(&file.0).unwrap(), [0xFF, 0xFE]);
    }

    #[test]
    fn crlf_is_no_change() {
        let file = TempToml::new("crlf");
        write(&file.0, BASE.replace('\n', "\r\n")).unwrap();
        let mut base = EditorBase::new(&read(&file));
        let now = Instant::now();
        assert_eq!(base.reopen(BASE, &read(&file)).as_deref(), Some(BASE));
        assert!(base.save(&file.0, EDITED, now).unwrap());

        // Also counts as the same content after the warning
        write(&file.0, OUTSIDE).unwrap();
        assert!(!base.save(&file.0, EDITED, now).unwrap());
        write(&file.0, OUTSIDE.replace('\n', "\r\n")).unwrap();
        assert!(base.save(&file.0, EDITED, now + CONFIRM_DELAY).unwrap());
    }

    #[test]
    fn crlf_conflict_can_be_confirmed() {
        let (file, mut base) = changed_outside("crlf-conflict");
        write(&file.0, OUTSIDE.replace('\n', "\r\n")).unwrap();
        let now = Instant::now();
        assert!(!base.save(&file.0, EDITED, now).unwrap());
        assert!(base.save(&file.0, EDITED, now + CONFIRM_DELAY).unwrap());
        assert_eq!(read(&file), EDITED);
    }

    #[test]
    fn nul_is_removed() {
        let file = TempToml::new("nul");
        let src = "style = \0\"pretty\"\n\0";
        write(&file.0, src).unwrap();
        let mut base = EditorBase::new(src);
        assert_eq!(base.reopen(BASE, src).as_deref(), Some(BASE));
        assert!(base.save(&file.0, EDITED, Instant::now()).unwrap());
    }

    #[test]
    fn failed_write_restores_the_file() {
        let file = TempToml::new("restores");
        // Restored as it was, not as it's shown in the editor
        let src = "\u{FEFF}style = \"pretty\"\r\n# \0\r\n";
        write(&file.0, src).unwrap();
        let mut base = EditorBase::new(src);
        let text = EDITED.repeat(10);
        save_to_full_disk(&mut base, &file, &text, true);
        assert_eq!(read(&file), src);
        assert_eq!(base.reopen(&text, src), None);
        assert!(base.save(&file.0, &text, Instant::now()).unwrap());
        assert_eq!(read(&file), text);
    }

    #[test]
    fn failed_write_removes_a_new_file() {
        let file = TempToml::new("removes");
        let mut base = EditorBase::new(BASE);
        save_to_full_disk(&mut base, &file, EDITED, false);
        assert!(!file.0.exists());
        assert_eq!(base.reopen(EDITED, BASE), None);
    }

    #[test]
    fn leftovers_of_a_failed_write_are_the_new_base() {
        let file = TempToml::new("leftovers");
        write(&file.0, BASE).unwrap();
        let mut base = EditorBase::new(BASE);
        let text = "# ż";
        save_to_full_disk(&mut base, &file, "żżż", false);
        // Cut in the middle of a character
        assert!(str::from_utf8(&std::fs::read(&file.0).unwrap()).is_err());
        // Even the text that was in the file before is unsaved now
        for text in [BASE, text] {
            assert_eq!(base.reopen(text, OUTSIDE), None);
        }
        assert!(base.save(&file.0, text, Instant::now()).unwrap());
        assert_eq!(read(&file), text);
    }

    #[test]
    fn unwritable_file_is_untouched() {
        let file = TempToml::new("unwritable");
        write(&file.0, BASE).unwrap();
        let mut base = EditorBase::new(BASE);
        let mut assert_fails = || {
            base.save(&file.0, EDITED, Instant::now()).unwrap_err();
            assert_eq!(read(&file), BASE);
            assert_eq!(base.reopen(EDITED, BASE), None);
        };

        let writable = metadata(&file.0).unwrap().permissions();
        let mut read_only = writable.clone();
        read_only.set_readonly(true);
        set_permissions(&file.0, read_only).unwrap();
        assert_fails();
        set_permissions(&file.0, writable).unwrap();

        // This one can be opened for writing, but not written to
        let lock = File::open(&file.0).unwrap();
        lock.lock_shared().unwrap();
        assert_fails();
        drop(lock);

        assert!(base.save(&file.0, EDITED, Instant::now()).unwrap());
    }

    #[test]
    fn locked_file_is_untouched() {
        let (file, mut base) = changed_outside("locked");
        // This one can't even be read, which doesn't mean that it's missing
        let lock = File::open(&file.0).unwrap();
        lock.lock().unwrap();
        base.save(&file.0, EDITED, Instant::now()).unwrap_err();
        lock.unlock().unwrap();
        assert_eq!(read(&file), OUTSIDE);
    }
}