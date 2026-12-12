//! Reading and writing UTF-8 text files.
//!
//! Reading refuses files above 100 MB and non-UTF-8 content, and reports a UTF-8
//! BOM separately so the caller can restore it byte-for-byte on save. Saving writes
//! a create-new temp file in the target's own folder, flushes it, then renames it
//! over the original, so a crash mid-save can never truncate the user's file. The
//! text is written exactly as given: line endings are already in the buffer (loaded
//! endings are preserved by the rope, new lines use the detected ending).

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Above this size the app must ask before opening (AGENTS.md section 5).
pub const ASK_BEFORE_OPEN_BYTES: u64 = 5 * 1024 * 1024;
/// Above this size opening is refused outright.
pub const REFUSE_OPEN_BYTES: u64 = 100 * 1024 * 1024;

/// The UTF-8 byte-order mark.
const BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];

/// Text read from a file: the contents with any BOM stripped, plus whether the
/// file started with one (so a save can put the exact same bytes back).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedText {
    pub text: String,
    pub has_bom: bool,
}

/// Why a file could not be read or written. Messages are short and human; the
/// underlying OS error, when there is one, stays available via [`FileError::io`].
#[derive(Debug)]
pub enum FileError {
    /// The bytes are not valid UTF-8.
    NotUtf8,
    /// The file is above [`REFUSE_OPEN_BYTES`].
    TooLarge,
    /// A user-supplied name failed validation (message is user-facing).
    InvalidName(String),
    /// An OS-level failure (missing file, permission denied, ...).
    Io(io::Error),
}

impl FileError {
    /// The underlying OS error, if this failure came from one.
    pub fn io(&self) -> Option<&io::Error> {
        match self {
            FileError::Io(error) => Some(error),
            FileError::NotUtf8 | FileError::TooLarge | FileError::InvalidName(_) => None,
        }
    }
}

impl std::fmt::Display for FileError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FileError::NotUtf8 => formatter.write_str("Only UTF-8 text files are supported."),
            FileError::TooLarge => formatter.write_str("File is larger than 100 MB."),
            FileError::InvalidName(message) => formatter.write_str(message),
            FileError::Io(error) => write!(formatter, "{error}"),
        }
    }
}

impl std::error::Error for FileError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            FileError::Io(error) => Some(error),
            FileError::NotUtf8 | FileError::TooLarge | FileError::InvalidName(_) => None,
        }
    }
}

impl From<io::Error> for FileError {
    fn from(error: io::Error) -> Self {
        FileError::Io(error)
    }
}

/// How an open of `bytes` bytes should be treated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenSize {
    /// Open normally.
    Normal,
    /// Ask the user before opening.
    AskFirst,
    /// Refuse to open.
    Refuse,
}

/// Classify a file size for the 5 MB / 100 MB rules. Pure, so the thresholds are
/// testable without creating huge fixtures.
pub fn assess_open_size(bytes: u64) -> OpenSize {
    if bytes > REFUSE_OPEN_BYTES {
        OpenSize::Refuse
    } else if bytes > ASK_BEFORE_OPEN_BYTES {
        OpenSize::AskFirst
    } else {
        OpenSize::Normal
    }
}

/// Read a whole file as UTF-8 text, refusing anything above 100 MB. A BOM is
/// stripped from the text and reported in [`LoadedText::has_bom`].
pub fn read_text_file(path: &Path) -> Result<LoadedText, FileError> {
    match assess_open_size(std::fs::metadata(path)?.len()) {
        OpenSize::Refuse => Err(FileError::TooLarge),
        OpenSize::AskFirst | OpenSize::Normal => {
            let bytes = std::fs::read(path)?;
            read_text_bytes(bytes)
        }
    }
}

/// Strip an optional BOM and decode UTF-8. Split from the filesystem read so the
/// BOM and UTF-8 rules are testable without files.
fn read_text_bytes(bytes: Vec<u8>) -> Result<LoadedText, FileError> {
    let (has_bom, body) = match bytes.strip_prefix(&BOM) {
        Some(rest) => (true, rest),
        None => (false, bytes.as_slice()),
    };
    let text = String::from_utf8(body.to_vec()).map_err(|_| FileError::NotUtf8)?;
    Ok(LoadedText { text, has_bom })
}

/// Write `text` to `path` atomically: a create-new temp file in the same folder is
/// written and flushed, then renamed over the target. On any failure the temp file
/// is removed and the original is left untouched. When `has_bom` is set, the UTF-8
/// BOM is written first, restoring the bytes the file was loaded with.
pub fn save_text_file(path: &Path, text: &str, has_bom: bool) -> Result<(), FileError> {
    let temp = TempPath::create_for(path)?;
    let outcome = write_temp(&temp.path, text, has_bom)
        .and_then(|()| std::fs::rename(&temp.path, path).map_err(FileError::Io));
    if outcome.is_err() {
        temp.remove();
    }
    outcome
}

/// Write the BOM (if any) and text to a fresh temp file, then flush and sync it so
/// the rename never exposes a half-written file.
fn write_temp(path: &Path, text: &str, has_bom: bool) -> Result<(), FileError> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    if has_bom {
        file.write_all(&BOM)?;
    }
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    Ok(())
}

/// A not-yet-created temp path next to the save target. Cleanup is explicit
/// (AGENTS.md: never silently delete user files; this is our own temp file, removed
/// on failure or consumed by the rename on success).
struct TempPath {
    path: PathBuf,
}

impl TempPath {
    /// Pick a temp name in the target's folder that does not exist yet.
    fn create_for(target: &Path) -> Result<Self, FileError> {
        let dir = target.parent().unwrap_or_else(|| Path::new("."));
        let stem = target
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "fasditor".to_string());
        for attempt in 0..100u32 {
            let path = dir.join(format!(
                ".{stem}.fasditor-tmp-{}-{attempt}",
                std::process::id()
            ));
            if !path.exists() {
                return Ok(Self { path });
            }
        }
        Err(FileError::Io(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not find a free temp file name",
        )))
    }

    /// Best-effort removal of the temp file after a failed save.
    fn remove(&self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// One entry of a directory listing, as the sidebar tree consumes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntryInfo {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
}

/// List one directory level (no recursion; the tree loads lazily level by
/// level). A symlink to a directory counts as a directory. Entries that
/// vanish mid-listing are skipped rather than failing the whole listing.
pub fn list_dir(path: &Path) -> Result<Vec<DirEntryInfo>, FileError> {
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(path)? {
        let Ok(entry) = entry else {
            continue;
        };
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_dir = path.is_dir();
        entries.push(DirEntryInfo { path, name, is_dir });
    }
    sort_dir_entries(&mut entries);
    Ok(entries)
}

/// Tree order: folders first, then files, each alphabetical ignoring case
/// (ties broken by the exact name so the order is total).
pub fn sort_dir_entries(entries: &mut [DirEntryInfo]) {
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
}

/// Validate a single file/folder name (no path separators). The error message
/// is short and user-facing; the prompt bar shows it verbatim.
pub fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("Name is empty.".to_string());
    }
    if name == "." || name == ".." {
        return Err("That name is not allowed.".to_string());
    }
    if name
        .chars()
        .any(|c| "/\\:*?\"<>|".contains(c) || c.is_control())
    {
        return Err("Name contains a character that is not allowed.".to_string());
    }
    Ok(())
}

/// Join `dir` and a validated `name`, refusing an existing target so a create
/// can never overwrite. Returns the would-be path.
fn fresh_child_path(dir: &Path, name: &str) -> Result<PathBuf, FileError> {
    validate_name(name).map_err(FileError::InvalidName)?;
    let path = dir.join(name);
    if path.exists() {
        return Err(FileError::InvalidName(
            "A file or folder with that name already exists.".to_string(),
        ));
    }
    Ok(path)
}

/// Create a new empty file `name` inside `dir` with create-new semantics
/// (never overwrites). Returns its path.
pub fn create_new_file(dir: &Path, name: &str) -> Result<PathBuf, FileError> {
    let path = fresh_child_path(dir, name)?;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    Ok(path)
}

/// Create a new folder `name` inside `dir` (fails if it already exists).
/// Returns its path.
pub fn create_folder(dir: &Path, name: &str) -> Result<PathBuf, FileError> {
    let path = fresh_child_path(dir, name)?;
    std::fs::create_dir(&path)?;
    Ok(path)
}

/// Rename `old` to the name `new_name` in the same folder. Refuses to
/// overwrite an existing file or folder. Returns the new path.
pub fn rename_path(old: &Path, new_name: &str) -> Result<PathBuf, FileError> {
    validate_name(new_name).map_err(FileError::InvalidName)?;
    let parent = old.parent().unwrap_or_else(|| Path::new(""));
    let new_path = parent.join(new_name);
    if new_path.exists() {
        return Err(FileError::InvalidName(
            "A file or folder with that name already exists.".to_string(),
        ));
    }
    std::fs::rename(old, &new_path)?;
    Ok(new_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT_DIR: AtomicU32 = AtomicU32::new(0);

    /// A unique empty directory under the OS temp folder, removed on drop.
    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            let unique = format!(
                "fasditor-file-tests-{}-{}",
                std::process::id(),
                NEXT_DIR.fetch_add(1, Ordering::Relaxed)
            );
            let path = std::env::temp_dir().join(unique);
            std::fs::create_dir_all(&path).expect("create test dir");
            Self(path)
        }

        fn file(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn open_size_thresholds() {
        assert_eq!(assess_open_size(0), OpenSize::Normal);
        assert_eq!(assess_open_size(ASK_BEFORE_OPEN_BYTES), OpenSize::Normal);
        assert_eq!(
            assess_open_size(ASK_BEFORE_OPEN_BYTES + 1),
            OpenSize::AskFirst
        );
        assert_eq!(assess_open_size(REFUSE_OPEN_BYTES), OpenSize::AskFirst);
        assert_eq!(assess_open_size(REFUSE_OPEN_BYTES + 1), OpenSize::Refuse);
    }

    #[test]
    fn reads_lf_and_crlf_unchanged() {
        let dir = TestDir::new();
        for content in ["a\nb\n", "a\r\nb\r\n", "no trailing newline"] {
            let path = dir.file("sample.txt");
            std::fs::write(&path, content).expect("write fixture");
            let loaded = read_text_file(&path).expect("read fixture");
            assert_eq!(loaded.text, content);
            assert!(!loaded.has_bom);
        }
    }

    #[test]
    fn bom_is_stripped_and_reported() {
        let dir = TestDir::new();
        let path = dir.file("bom.txt");
        let mut bytes = BOM.to_vec();
        bytes.extend_from_slice("héllo\r\n".as_bytes());
        std::fs::write(&path, &bytes).expect("write fixture");

        let loaded = read_text_file(&path).expect("read fixture");
        assert_eq!(loaded.text, "héllo\r\n");
        assert!(loaded.has_bom);
    }

    #[test]
    fn save_roundtrips_bom_and_crlf_byte_for_byte() {
        let dir = TestDir::new();
        let path = dir.file("roundtrip.txt");
        let mut original = BOM.to_vec();
        original.extend_from_slice(b"one\r\ntwo\r\n");
        std::fs::write(&path, &original).expect("write fixture");

        let loaded = read_text_file(&path).expect("read fixture");
        save_text_file(&path, &loaded.text, loaded.has_bom).expect("save");

        assert_eq!(std::fs::read(&path).expect("re-read"), original);
    }

    #[test]
    fn save_without_bom_writes_plain_text() {
        let dir = TestDir::new();
        let path = dir.file("plain.txt");
        save_text_file(&path, "abc\n", false).expect("save");
        assert_eq!(std::fs::read(&path).expect("re-read"), b"abc\n");
    }

    #[test]
    fn save_overwrites_existing_file() {
        let dir = TestDir::new();
        let path = dir.file("existing.txt");
        std::fs::write(&path, "old contents that are longer").expect("write fixture");

        save_text_file(&path, "new\n", false).expect("save");

        assert_eq!(std::fs::read_to_string(&path).expect("re-read"), "new\n");
    }

    #[test]
    fn save_empty_text_keeps_bom_only() {
        let dir = TestDir::new();
        let path = dir.file("empty.txt");
        save_text_file(&path, "", true).expect("save");
        assert_eq!(std::fs::read(&path).expect("re-read"), BOM);
    }

    #[test]
    fn save_leaves_no_temp_file_behind() {
        let dir = TestDir::new();
        let path = dir.file("clean.txt");
        save_text_file(&path, "data", false).expect("save");
        let names: Vec<String> = std::fs::read_dir(&dir.0)
            .expect("list dir")
            .map(|entry| {
                entry
                    .expect("dir entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(names, ["clean.txt"]);
    }

    #[test]
    fn invalid_utf8_is_not_utf8_error() {
        let dir = TestDir::new();
        let path = dir.file("binary.bin");
        std::fs::write(&path, [0x66, 0x80, 0x67]).expect("write fixture");

        match read_text_file(&path) {
            Err(FileError::NotUtf8) => {}
            other => panic!("expected NotUtf8, got {other:?}"),
        }
    }

    #[test]
    fn missing_file_is_io_error() {
        let dir = TestDir::new();
        let path = dir.file("does-not-exist.txt");

        match read_text_file(&path) {
            Err(FileError::Io(_)) => {}
            other => panic!("expected Io error, got {other:?}"),
        }
    }

    #[test]
    fn save_into_missing_folder_is_io_error() {
        let dir = TestDir::new();
        let path = dir.file("no-such-folder/file.txt");

        match save_text_file(&path, "data", false) {
            Err(FileError::Io(_)) => {}
            other => panic!("expected Io error, got {other:?}"),
        }
        assert!(!dir.file("no-such-folder").exists());
    }

    #[test]
    fn list_dir_sorts_folders_first_then_alphabetical() {
        let dir = TestDir::new();
        std::fs::create_dir(dir.file("zeta")).expect("mkdir");
        std::fs::create_dir(dir.file("Alpha")).expect("mkdir");
        std::fs::write(dir.file("beta.txt"), "x").expect("write");
        std::fs::write(dir.file("Alpha.txt"), "x").expect("write");

        let entries = list_dir(&dir.0).expect("list");
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Alpha", "zeta", "Alpha.txt", "beta.txt"]);
        assert!(entries[0].is_dir && entries[1].is_dir);
        assert!(!entries[2].is_dir && !entries[3].is_dir);
    }

    #[test]
    fn list_dir_missing_folder_is_io_error() {
        let dir = TestDir::new();
        match list_dir(&dir.file("nope")) {
            Err(FileError::Io(_)) => {}
            other => panic!("expected Io error, got {other:?}"),
        }
    }

    #[test]
    fn validate_name_rules() {
        assert!(validate_name("ok name-1.txt").is_ok());
        assert!(validate_name("ünïcødé.rs").is_ok());
        assert_eq!(validate_name(""), Err("Name is empty.".to_string()));
        for bad in [".", ".."] {
            assert!(validate_name(bad).is_err(), "{bad}");
        }
        for bad in [
            "a/b", "a\\b", "a:b", "a*b", "a?b", "a\"b", "a<b", "a>b", "a|b", "a\nb",
        ] {
            assert!(validate_name(bad).is_err(), "{bad:?} must be rejected");
        }
    }

    #[test]
    fn create_new_file_refuses_to_overwrite() {
        let dir = TestDir::new();
        let created = create_new_file(&dir.0, "a.txt").expect("create");
        std::fs::write(&created, "keep me").expect("seed");
        match create_new_file(&dir.0, "a.txt") {
            Err(FileError::InvalidName(message)) => {
                assert!(message.contains("already exists"), "{message}");
            }
            other => panic!("expected already-exists, got {other:?}"),
        }
        assert_eq!(
            std::fs::read_to_string(&created).expect("re-read"),
            "keep me"
        );
    }

    #[test]
    fn create_folder_and_rename_round_trip() {
        let dir = TestDir::new();
        let folder = create_folder(&dir.0, "sub").expect("mkdir");
        assert!(folder.is_dir());
        assert!(create_folder(&dir.0, "sub").is_err());

        let file = dir.file("old.txt");
        std::fs::write(&file, "data").expect("seed");
        let renamed = rename_path(&file, "new.txt").expect("rename");
        assert!(!file.exists());
        assert_eq!(std::fs::read_to_string(&renamed).expect("read"), "data");
        // Renaming onto an existing name is refused, source untouched.
        std::fs::write(dir.file("taken.txt"), "x").expect("seed");
        assert!(rename_path(&renamed, "taken.txt").is_err());
        assert!(renamed.exists());
    }

    #[test]
    fn error_messages_are_short() {
        assert_eq!(
            FileError::NotUtf8.to_string(),
            "Only UTF-8 text files are supported."
        );
        assert_eq!(
            FileError::TooLarge.to_string(),
            "File is larger than 100 MB."
        );
    }
}
