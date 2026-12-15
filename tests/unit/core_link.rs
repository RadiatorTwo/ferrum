use super::*;

const COLS: usize = 80;

/// Finds the link at the first occurrence of `needle` in single-row output.
/// Only the listed files exist.
fn link_in(output: &str, needle: &str, files: &[&str]) -> Option<Link> {
    let mut term = Terminal::new(5, COLS);
    term.process(output.as_bytes());
    let row: String = (0..COLS).map(|col| term.screen.viewport_get(0, col).first_char()).collect();
    let col = row[..row.find(needle).unwrap()].chars().count();
    link_at(&term, 0, col, files)
}

fn link_at(term: &Terminal, abs_row: usize, col: usize, files: &[&str]) -> Option<Link> {
    term.link_at(PageCoord { abs_row, col }, |path| {
        files.contains(&path).then(|| PathBuf::from(path))
    })
}

fn file(path: &str) -> Option<LinkTarget> {
    Some(LinkTarget::File(PathBuf::from(path)))
}

fn url(url: &str) -> Option<LinkTarget> {
    Some(LinkTarget::Url(url.to_string()))
}

fn target(link: Option<Link>) -> Option<LinkTarget> {
    link.map(|l| l.target)
}

#[test]
fn plain_url_without_sentence_punctuation() {
    let link = link_in("see (https://example.com/a?b=1&c=2).", "example", &[]);
    assert_eq!(target(link), url("https://example.com/a?b=1&c=2"));
}

#[test]
fn url_keeps_balanced_brackets() {
    let link = link_in("https://example.com/Rust_(lang)", "lang", &[]);
    assert_eq!(target(link), url("https://example.com/Rust_(lang)"));
}

#[test]
fn text_next_to_url_is_no_link() {
    assert_eq!(link_in("see https://example.com", "see", &[]), None);
}

#[test]
fn wrapped_url_is_one_link() {
    let mut term = Terminal::new(5, 10);
    term.process(b"https://example.com/abc");
    let link = link_at(&term, 1, 2, &[]).unwrap();
    assert_eq!(link.target, LinkTarget::Url("https://example.com/abc".to_string()));
    let runs: Vec<_> = link.runs.iter().map(|r| (r.abs_row, r.cols.clone())).collect();
    assert_eq!(runs, [(0, 0..10), (1, 0..10), (2, 0..3)]);
}

#[test]
fn only_existing_paths_are_links() {
    assert_eq!(target(link_in("edit src/main.rs now", "main", &["src/main.rs"])), file("src/main.rs"));
    assert_eq!(link_in("edit src/main.rs now", "main", &[]), None);
}

#[test]
fn plain_word_is_no_path() {
    assert_eq!(link_in("the src folder", "src", &["src"]), None);
}

#[test]
fn path_in_tool_call() {
    let files = [r"F:\!Code2\app\main.rs"];
    let link = link_in(r"Update(F:\!Code2\app\main.rs)", "app", &files);
    assert_eq!(target(link), file(files[0]));
}

#[test]
fn path_with_line_and_column() {
    for text in ["src/a.rs:12:5: error", "src/a.rs:12", "src/a.rs#L12", "src/a.rs:12:use x", "src/a.rs(12,5): error"] {
        assert_eq!(target(link_in(text, "a.rs", &["src/a.rs"])), file("src/a.rs"), "{text}");
    }
}

#[test]
fn drive_path_with_spaces() {
    let files = [r"C:\Program Files\My App\readme.txt"];
    let output = r"open C:\Program Files\My App\readme.txt please";
    for needle in ["Program", "Files", "readme"] {
        assert_eq!(target(link_in(output, needle, &files)), file(files[0]), "{needle}");
    }
    assert_eq!(link_in(output, "please", &files), None);
}

#[test]
fn quoted_mentioned_and_bracketed_paths() {
    assert_eq!(target(link_in("\"my file.txt\"", "file", &["my file.txt"])), file("my file.txt"));
    assert_eq!(target(link_in("@src/a.rs", "a.rs", &["src/a.rs"])), file("src/a.rs"));
    let route = "app/[id]/page.tsx";
    assert_eq!(target(link_in(route, "page", &[route])), file(route));
}

#[test]
fn path_after_wide_characters() {
    let link = link_in("日本 src/a.rs", "a.rs", &["src/a.rs"]);
    assert_eq!(target(link), file("src/a.rs"));
}

#[test]
fn osc8_link_uses_its_target() {
    let link = link_in("\x1b]8;;https://example.com\x1b\\docs\x1b]8;;\x1b\\ end", "docs", &[]).unwrap();
    assert!(link.explicit);
    assert_eq!(link.target, LinkTarget::Url("https://example.com".to_string()));
    assert_eq!(link.runs, [LinkRun { abs_row: 0, cols: 0..4 }]);
}

#[test]
fn osc8_unknown_scheme_is_refused() {
    let output = "\x1b]8;;ms-msdt:/id\x1b\\docs\x1b]8;;\x1b\\";
    assert_eq!(link_in(output, "docs", &[]), None);
}

#[cfg(target_os = "windows")]
#[test]
fn osc8_file_uri_is_decoded() {
    let output = "\x1b]8;;file:///C:/my%20dir/a.rs#L3\x1b\\a.rs\x1b]8;;\x1b\\";
    assert_eq!(target(link_in(output, "a.rs", &[r"C:\my dir\a.rs"])), file(r"C:\my dir\a.rs"));
}

#[test]
fn osc8_file_uri_of_other_host_is_refused() {
    let output = "\x1b]8;;file://other-host.invalid/share/a\x1b\\docs\x1b]8;;\x1b\\";
    assert_eq!(link_in(output, "docs", &["/share/a", "//other-host.invalid/share/a"]), None);
}
