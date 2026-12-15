//! Finds clickable links in terminal content: OSC 8 hyperlinks, plain-text URLs
//! and file paths.

use std::ops::Range;
use std::path::PathBuf;

use super::terminal::{Terminal, parse_file_uri};
use super::{PageCoord, PageList, PageRow};

/// Maximum number of rows inspected above and below the requested cell.
const MAX_LINK_ROWS: usize = 32;

/// Maximum number of end positions tried for a drive path that contains spaces.
const MAX_SPACED_PATH_ENDS: usize = 8;

/// URL schemes that are recognized in plain text.
const TEXT_SCHEMES: [&str; 3] = ["https://", "http://", "file://"];

/// URL schemes that may be handed to the operating system. Others are refused
/// because terminal output is untrusted and can name arbitrary protocol handlers.
const WEB_SCHEMES: [&str; 3] = ["https://", "http://", "mailto:"];

/// What a link points to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    Url(String),
    File(PathBuf),
}

/// A horizontal stretch of cells that belongs to a link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkRun {
    pub abs_row: usize,
    pub cols: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub target: LinkTarget,
    pub runs: Vec<LinkRun>,
    /// `true` for OSC 8 links, `false` for links detected in plain text.
    pub explicit: bool,
}

impl Link {
    pub fn contains(&self, at: PageCoord) -> bool {
        self.runs
            .iter()
            .any(|run| run.abs_row == at.abs_row && run.cols.contains(&at.col))
    }
}

/// One character of a logical line together with the cells it occupies.
struct TextCell {
    ch: char,
    abs_row: usize,
    cols: Range<usize>,
}

impl Terminal {
    /// Returns the link at an absolute cell position.
    ///
    /// `resolve_path` turns path text into an existing file or directory, or
    /// returns `None` if there is none.
    pub fn link_at(
        &self,
        at: PageCoord,
        resolve_path: impl Fn(&str) -> Option<PathBuf>,
    ) -> Option<Link> {
        let row = self.screen.row(at.abs_row)?;
        let mut col = at.col;
        // The right half of a wide character belongs to the cell before it.
        if row.cells.get(col)?.width == 0 {
            col = col.checked_sub(1)?;
        }

        let id = row.cells.get(col)?.hyperlink_id;
        if let Some(url) = self.hyperlink_url(id)
            && let Some(target) = uri_target(url, &resolve_path)
        {
            return Some(Link { target, runs: hyperlink_runs(&self.screen, at.abs_row, id), explicit: true });
        }

        let cells = logical_line(&self.screen, at.abs_row);
        let index = cells
            .iter()
            .position(|cell| cell.abs_row == at.abs_row && cell.cols.start == col)?;
        let text: Vec<char> = cells.iter().map(|cell| cell.ch).collect();
        let (range, target) = detect_link(&text, index, &resolve_path)?;
        Some(Link { target, runs: merge_runs(&cells[range]), explicit: false })
    }
}

/// Maps a URI to a target, or `None` when its scheme is not allowed.
fn uri_target(uri: &str, resolve_path: &impl Fn(&str) -> Option<PathBuf>) -> Option<LinkTarget> {
    if WEB_SCHEMES.iter().any(|scheme| has_scheme(uri, scheme)) {
        return Some(LinkTarget::Url(uri.to_string()));
    }
    let path = parse_file_uri(uri)?;
    let file = resolve_path(&path).or_else(|| {
        let chars: Vec<char> = path.chars().collect();
        let (path_len, _) = find_line_suffix(&chars)?;
        resolve_path(&chars[..path_len].iter().collect::<String>())
    })?;
    Some(LinkTarget::File(file))
}

fn has_scheme(uri: &str, scheme: &str) -> bool {
    uri.get(..scheme.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(scheme))
}

/// Collects the rows around `abs_row` for which `joined(upper, lower)` holds
/// between each pair of neighbours.
fn connected_rows(
    screen: &PageList,
    abs_row: usize,
    joined: impl Fn(&PageRow, &PageRow) -> bool,
) -> Range<usize> {
    let is_joined = |upper: usize| {
        matches!((screen.row(upper), screen.row(upper + 1)), (Some(a), Some(b)) if joined(a, b))
    };
    let mut first = abs_row;
    while first > 0 && abs_row - first < MAX_LINK_ROWS && is_joined(first - 1) {
        first -= 1;
    }
    let mut last = abs_row;
    while last - abs_row < MAX_LINK_ROWS && is_joined(last) {
        last += 1;
    }
    first..last + 1
}

fn text_cells(screen: &PageList, rows: Range<usize>) -> impl Iterator<Item = (TextCell, u16)> + '_ {
    rows.filter_map(|abs_row| screen.row(abs_row).map(|row| (abs_row, row)))
        .flat_map(|(abs_row, row)| {
            row.cells
                .iter()
                .enumerate()
                .filter(|(_, cell)| cell.width > 0)
                .map(move |(col, cell)| {
                    let cols = col..col + usize::from(cell.width);
                    (TextCell { ch: cell.first_char(), abs_row, cols }, cell.hyperlink_id)
                })
        })
}

/// Returns the cells of an OSC 8 link, including its continuation on neighbouring rows.
fn hyperlink_runs(screen: &PageList, abs_row: usize, id: u16) -> Vec<LinkRun> {
    let has_id = |row: &PageRow| row.cells.iter().any(|cell| cell.hyperlink_id == id);
    let rows = connected_rows(screen, abs_row, |a, b| has_id(a) && has_id(b));
    let cells: Vec<TextCell> = text_cells(screen, rows)
        .filter_map(|(cell, cell_id)| (cell_id == id).then_some(cell))
        .collect();
    merge_runs(&cells)
}

/// Returns the characters of the soft-wrapped line that contains `abs_row`.
fn logical_line(screen: &PageList, abs_row: usize) -> Vec<TextCell> {
    let rows = connected_rows(screen, abs_row, |upper, _| upper.wrapped);
    text_cells(screen, rows).map(|(cell, _)| cell).collect()
}

fn merge_runs(cells: &[TextCell]) -> Vec<LinkRun> {
    let mut runs: Vec<LinkRun> = Vec::new();
    for cell in cells {
        match runs.last_mut() {
            Some(run) if run.abs_row == cell.abs_row && run.cols.end == cell.cols.start => {
                run.cols.end = cell.cols.end;
            }
            _ => runs.push(LinkRun { abs_row: cell.abs_row, cols: cell.cols.clone() }),
        }
    }
    runs
}

/// Finds the URL or existing path around `at` in plain text.
fn detect_link(
    text: &[char],
    at: usize,
    resolve_path: &impl Fn(&str) -> Option<PathBuf>,
) -> Option<(Range<usize>, LinkTarget)> {
    if let Some(range) = find_url(text, at) {
        let url: String = text[range.clone()].iter().collect();
        return uri_target(&url, resolve_path).map(|target| (range, target));
    }
    path_candidates(text, at)
        .into_iter()
        .find_map(|range| resolve_candidate(text, range, at, resolve_path))
}

fn find_url(text: &[char], at: usize) -> Option<Range<usize>> {
    (0..=at).find_map(|start| {
        let follows_word = start > 0 && text[start - 1].is_alphanumeric();
        if follows_word || !TEXT_SCHEMES.iter().any(|scheme| starts_with(&text[start..], scheme)) {
            return None;
        }
        let len = text[start..].iter().position(|&c| ends_url(c)).unwrap_or(text.len() - start);
        let range = start..trim_end(text, start..start + len);
        range.contains(&at).then_some(range)
    })
}

fn starts_with(text: &[char], prefix: &str) -> bool {
    let mut chars = text.iter();
    prefix.chars().all(|c| chars.next() == Some(&c))
}

fn ends_url(c: char) -> bool {
    c.is_whitespace() || c.is_control() || matches!(c, '"' | '`' | '<' | '>' | '|' | '^' | '│')
}

/// Drops punctuation that ends a sentence, and closing brackets without an opening one.
fn trim_end(text: &[char], range: Range<usize>) -> usize {
    let mut end = range.end;
    while end > range.start {
        let body = &text[range.start..end];
        let count = |wanted: char| body.iter().filter(|&&c| c == wanted).count();
        let drop = match body[body.len() - 1] {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '…' => true,
            ')' => count(')') > count('('),
            ']' => count(']') > count('['),
            '}' => count('}') > count('{'),
            _ => false,
        };
        if !drop {
            break;
        }
        end -= 1;
    }
    end
}

fn is_quote(c: char) -> bool {
    matches!(c, '"' | '\'' | '`')
}

fn is_path_boundary(c: char) -> bool {
    c.is_whitespace() || is_quote(c) || matches!(c, '<' | '>' | '|' | '│')
}

fn is_strict_path_boundary(c: char) -> bool {
    is_path_boundary(c) || matches!(c, '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';' | '=')
}

/// Returns text ranges around `at` that may be a path, most specific first.
fn path_candidates(text: &[char], at: usize) -> Vec<Range<usize>> {
    let mut candidates = Vec::new();

    // Enclosed text may contain spaces: "my file.txt", Update(src/main.rs).
    for (open, close) in [('"', '"'), ('\'', '\''), ('`', '`'), ('(', ')')] {
        if let Some(start) = text[..at].iter().rposition(|&c| c == open)
            && let Some(len) = text[at..].iter().position(|&c| c == close)
        {
            candidates.push(start + 1..at + len);
        }
    }

    // A single word. The loose variant keeps names such as app/[id]/page.tsx.
    for is_boundary in [is_path_boundary, is_strict_path_boundary] {
        if !is_boundary(text[at]) {
            let start = text[..at].iter().rposition(|&c| is_boundary(c)).map_or(0, |i| i + 1);
            let len = text[at..].iter().position(|&c| is_boundary(c)).unwrap_or(text.len() - at);
            candidates.push(start..at + len);
        }
    }

    // A drive path with unquoted spaces: C:\Program Files\app\readme.txt.
    if let Some(start) = (0..=at).rev().find(|&i| is_drive_start(text, i)) {
        let mut ends: Vec<usize> = (at + 1..=text.len())
            .filter(|&end| {
                text.get(end).is_none_or(|&c| is_strict_path_boundary(c))
                    && !text[end - 1].is_whitespace()
            })
            .take(MAX_SPACED_PATH_ENDS)
            .collect();
        ends.reverse();
        candidates.extend(ends.into_iter().map(|end| start..end));
    }

    candidates
}

fn is_drive_start(text: &[char], at: usize) -> bool {
    matches!(text[at..], [drive, ':', '\\' | '/', ..] if drive.is_ascii_alphabetic())
        && (at == 0 || !text[at - 1].is_alphanumeric())
}

fn resolve_candidate(
    text: &[char],
    range: Range<usize>,
    at: usize,
    resolve_path: &impl Fn(&str) -> Option<PathBuf>,
) -> Option<(Range<usize>, LinkTarget)> {
    // Mentions are written as @src/main.rs.
    let start = range.start + usize::from(text.get(range.start) == Some(&'@'));
    if start >= range.end {
        return None;
    }
    let end = trim_end(text, start..range.end);
    let candidate = &text[start..end];

    let resolve = |path: &[char], link_len: usize| {
        let link = start..start + link_len;
        if !link.contains(&at) || !looks_like_path(path) {
            return None;
        }
        let file = resolve_path(&path.iter().collect::<String>())?;
        Some((link, LinkTarget::File(file)))
    };
    resolve(candidate, candidate.len()).or_else(|| {
        let (path_len, link_len) = find_line_suffix(candidate)?;
        resolve(&candidate[..path_len], link_len)
    })
}

/// Plain words are skipped, otherwise every directory name in a text would be a link.
fn looks_like_path(path: &[char]) -> bool {
    path.iter().any(|c| matches!(c, '/' | '\\' | '.')) && path.iter().any(|c| c.is_alphanumeric())
}

/// Finds a position suffix such as `:12`, `:12:5` or `#L12`.
///
/// Returns the length of the path before it and the length including it.
fn find_line_suffix(text: &[char]) -> Option<(usize, usize)> {
    let digits = |from: usize| text[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    (1..text.len()).find_map(|i| {
        let number_start = match text[i..] {
            [':', ..] => i + 1,
            ['#', 'L', ..] => i + 2,
            _ => return None,
        };
        let line_len = digits(number_start);
        if line_len == 0 {
            return None;
        }
        let mut end = number_start + line_len;
        if text.get(end) == Some(&':') {
            let column_len = digits(end + 1);
            if column_len > 0 {
                end += 1 + column_len;
            }
        }
        Some((i, end))
    })
}

#[cfg(test)]
#[path = "../../tests/unit/core_link.rs"]
mod tests;
