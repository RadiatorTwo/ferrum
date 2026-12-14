//! Command-line arguments.

use std::ffi::OsString;
use std::path::PathBuf;

/// Returns the start directory passed as the first command-line argument.
///
/// Explorer context menu entries pass a folder (`%V`) or the selected item
/// (`%1`). For a file, its parent folder is used. Returns `None` when no
/// argument is given or the path does not exist.
pub fn start_dir(args: impl IntoIterator<Item = OsString>) -> Option<String> {
    let arg = args.into_iter().nth(1)?;
    let raw = arg.to_str()?;
    // `"%V"` on a drive root expands to `"C:\"`, which Windows parses as `C:"`.
    let trimmed = raw.trim().trim_end_matches('"');
    if trimmed.is_empty() {
        return None;
    }
    let path = std::path::absolute(drive_root_fix(trimmed)).ok()?;
    let dir = if path.is_file() {
        path.parent()?.to_path_buf()
    } else {
        path
    };
    if !dir.is_dir() {
        return None;
    }
    dir.to_str().map(str::to_owned)
}

/// Turns a bare drive like `C:` into `C:\`; `C:` alone means the current
/// directory of that drive, not its root.
fn drive_root_fix(path: &str) -> PathBuf {
    let bytes = path.as_bytes();
    if cfg!(windows) && bytes.len() == 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        return PathBuf::from(format!("{path}\\"));
    }
    PathBuf::from(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn args(list: &[&str]) -> Vec<OsString> {
        std::iter::once("ferrum")
            .chain(list.iter().copied())
            .map(OsString::from)
            .collect()
    }

    #[test]
    fn no_argument_gives_none() {
        assert_eq!(start_dir(args(&[])), None);
    }

    #[test]
    fn missing_path_gives_none() {
        assert_eq!(start_dir(args(&["/definitely/not/a/real/dir/xyz"])), None);
    }

    #[test]
    fn directory_is_used() {
        let dir = std::env::temp_dir();
        let expected = std::path::absolute(&dir).unwrap();
        assert_eq!(
            start_dir(args(&[dir.to_str().unwrap()])),
            Some(expected.to_str().unwrap().to_owned())
        );
    }

    #[test]
    fn file_uses_parent_directory() {
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        let file = manifest.join("Cargo.toml");
        assert_eq!(
            start_dir(args(&[file.to_str().unwrap()])),
            Some(manifest.to_str().unwrap().to_owned())
        );
    }

    #[test]
    fn trailing_quote_is_removed() {
        let manifest = env!("CARGO_MANIFEST_DIR");
        let quoted = format!("{manifest}\"");
        assert_eq!(start_dir(args(&[&quoted])), Some(manifest.to_owned()));
    }

    #[cfg(windows)]
    #[test]
    fn bare_drive_means_drive_root() {
        assert_eq!(start_dir(args(&["C:"])), Some("C:\\".to_owned()));
        assert_eq!(start_dir(args(&["C:\""])), Some("C:\\".to_owned()));
    }
}
