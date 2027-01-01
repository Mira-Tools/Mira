//! The small settings files EFMR reads beside its DLL: one section of `name=value` lines in at most
//! 4096 bytes. The runtime drops a whole file for a single line it does not know, and people edit
//! them by hand, so a change touches only the value it is about, and a file that cannot be read back
//! completely is never replaced.

use std::{collections::HashMap, fmt, fs, path::Path};

use crate::{
    games::ini_file::{Dialect, Ini, Wins, without_comment},
    install::mi_forks::write_atomic,
    prelude::*,
};

/// The runtime counts the entire UTF-8 file, a byte order mark included.
pub(super) const MAX_BYTES: usize = 4096;

/// Why EFMR ignores a settings file as a whole. The manager leaves it alone then.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileFault {
    /// The name, which the texts tell.
    #[serde(skip_deserializing)]
    pub file: &'static str,
    /// The first line that is wrong, from 1. Nothing when it is no text file of a size EFMR reads.
    pub line: Option<usize>,
}

impl fmt::Display for FileFault {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&match self.line {
            Some(line) => t!("desktop.efmr.file.wrongLine", file = self.file, line = line),
            None => t!("desktop.efmr.file.unusable", file = self.file),
        })
    }
}

impl std::error::Error for FileFault {}

/// The lines of a file, none when it does not exist.
pub(super) fn lines_of(root: &Path, file: &'static str, limit: usize) -> std::result::Result<Option<Vec<String>>, FileFault> {
    match read_up_to(&root.join(file), limit) {
        Contents::Missing => Ok(None),
        Contents::Unusable => Err(FileFault { file, line: None }),
        Contents::Lines(lines) => Ok(Some(lines)),
    }
}

/// Replaces a file unless EFMR would not read one of this size.
pub(super) fn save(root: &Path, file: &'static str, text: &str, limit: usize) -> Result<()> {
    ensure!(text.len() <= limit, t!("desktop.efmr.file.tooLarge", file = file));
    write_atomic(&root.join(file), Some(text.as_bytes())).map_err(|error| {
        warn!("{file}: {error:#}");
        Error::msg(t!("desktop.efmr.file.writeFailed", file = file))
    })
}

pub(super) enum Contents {
    Missing,
    /// Not a plain text file of a size the runtime reads.
    Unusable,
    Lines(Vec<String>),
}

pub(super) fn read(file: &Path) -> Contents {
    read_up_to(file, MAX_BYTES)
}

/// For the files that may be longer.
pub(super) fn read_up_to(file: &Path, limit: usize) -> Contents {
    match fs::symlink_metadata(file) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Contents::Missing,
        Ok(data) if data.is_file() && data.len() <= limit as u64 => {}
        _ => return Contents::Unusable,
    }
    let text = fs::read(file).ok().filter(|bytes| bytes.len() <= limit && !bytes.contains(&0));
    match text.map(String::from_utf8) {
        Some(Ok(text)) => Contents::Lines(text.split('\n').map(str::to_owned).collect()),
        _ => Contents::Unusable,
    }
}

pub(super) struct Entry<'a> {
    pub line: usize,
    pub name: &'a str,
    pub value: &'a str,
}

const BLANK: [char; 3] = [' ', '\t', '\r'];

/// The entries of the only section. Nothing when there is anything beside it, comments apart.
pub(super) fn entries<'a>(lines: &'a [String], section: &str) -> Option<Vec<Entry<'a>>> {
    scan(lines, section).ok()
}

/// Like [`entries`]. The error is the first line that does not fit, from 1.
pub(super) fn scan<'a>(lines: &'a [String], section: &str) -> std::result::Result<Vec<Entry<'a>>, usize> {
    let mut entries = Vec::new();
    let mut inside = false;
    for (index, line) in lines.iter().enumerate() {
        let text = if index == 0 { line.strip_prefix('\u{feff}').unwrap_or(line) } else { line }.trim_matches(BLANK);
        if text.is_empty() || text.starts_with([';', '#']) {
            continue;
        }
        if !inside {
            if text != section {
                return Err(index + 1);
            }
            inside = true;
            continue;
        }
        let (name, value) = text.split_once('=').ok_or(index + 1)?;
        entries.push(Entry { line: index, name: name.trim_end_matches(BLANK), value: value.trim_start_matches(BLANK) });
    }
    if inside { Ok(entries) } else { Err(1) }
}

/// A section of one of the newer files, whose entries change by [`Ini`].
pub(super) struct Section<'a> {
    /// The line of its head, from 0.
    pub line: usize,
    /// In lower case.
    pub name: String,
    pub entries: Vec<Entry<'a>>,
}

/// Every section, named in any case and no one twice. With `notes` a `;` behind a value starts one. The error is the
/// first line that does not fit, from 1.
pub(super) fn sections(lines: &[String], notes: bool) -> std::result::Result<Vec<Section<'_>>, usize> {
    let mut sections: Vec<Section<'_>> = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let line = if index == 0 { line.strip_prefix('\u{feff}').unwrap_or(line) } else { line };
        let text = line.trim();
        if text.is_empty() || text.starts_with([';', '#']) {
            continue;
        }
        if let Some(rest) = text.strip_prefix('[') {
            let name = rest.strip_suffix(']').ok_or(index + 1)?.trim().to_lowercase();
            if sections.iter().any(|known| known.name == name) {
                return Err(index + 1);
            }
            sections.push(Section { line: index, name, entries: Vec::new() });
            continue;
        }
        let (name, value) = text.split_once('=').ok_or(index + 1)?;
        let value = if notes { without_comment(value) } else { value.trim() };
        let section = sections.last_mut().ok_or(index + 1)?;
        section.entries.push(Entry { line: index, name: name.trim(), value });
    }
    if sections.is_empty() { Err(1) } else { Ok(sections) }
}

const fn dialect(notes: bool) -> Dialect {
    Dialect { wins: Wins::Last, trailing_comments: notes, max_bytes: usize::MAX, texts: "desktop.efmr.file" }
}

/// A newer file that is not there yet.
pub(super) fn new_ini() -> Ini {
    Ini::new(dialect(true))
}

/// Reads a newer file, where EFMR may take `notes` behind values. `check` is given its sections and answers with what
/// they say, or with the first line EFMR would refuse, from 1.
pub(super) fn read_ini<T>(
    root: &Path,
    file: &'static str,
    limit: usize,
    notes: bool,
    check: impl FnOnce(Vec<Section<'_>>) -> std::result::Result<T, usize>,
) -> std::result::Result<Option<(Ini, T)>, FileFault> {
    let Some(lines) = lines_of(root, file, limit)? else { return Ok(None) };
    let said = sections(&lines, notes).and_then(check).map_err(|line| FileFault { file, line: Some(line) })?;
    Ok(Some((Ini::from_text(&lines.join("\n"), dialect(notes)), said)))
}

/// The entries of the only section a file may have.
pub(super) fn only<'a>(sections: Vec<Section<'a>>, name: &str) -> std::result::Result<Vec<Entry<'a>>, usize> {
    match sections.iter().find(|section| section.name != name) {
        Some(other) => Err(other.line + 1),
        None => Ok(sections.into_iter().flat_map(|section| section.entries).collect()),
    }
}

/// A switch of the newer files.
pub(super) fn on_off(value: &str) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

pub(super) const fn word(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// The part of a line that is the value.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Extent {
    /// Up to the next blank.
    Word,
    /// Up to the end of the line. `ctrl f8` is one value.
    Line,
}

/// An existing file with the line of each of its entries.
#[derive(Clone, Debug, Default)]
pub(super) struct Document {
    pub lines: Vec<String>,
    pub positions: HashMap<String, usize>,
}

impl Document {
    /// A document whose lines were read before. The error is the line of an entry that comes twice.
    pub fn new(lines: Vec<String>, entries: impl IntoIterator<Item = (String, usize)>) -> std::result::Result<Self, usize> {
        let mut positions = HashMap::new();
        for (name, line) in entries {
            if positions.insert(name, line).is_some() {
                return Err(line + 1);
            }
        }
        Ok(Self { lines, positions })
    }

    /// Takes an entry out with its line.
    pub fn remove(&mut self, name: &str) {
        let Some(line) = self.positions.remove(name) else { return };
        self.lines.remove(line);
        self.positions.values_mut().filter(|position| **position > line).for_each(|position| *position -= 1);
    }

    /// Changes a value in place, or adds the entry at the end with the line ending of the first line.
    pub fn set(&mut self, name: &str, value: &str, extent: Extent) {
        let Some(&index) = self.positions.get(name) else {
            let ending = if self.lines.first().is_some_and(|line| line.ends_with('\r')) { "\r" } else { "" };
            let last = self.lines.len().saturating_sub(1);
            if self.lines.last().is_some_and(String::is_empty) {
                self.lines.insert(last, format!("{name}={value}{ending}"));
                self.positions.insert(name.to_owned(), last);
            } else {
                // Half a line ending would follow the line that was the last.
                if !ending.is_empty() && self.lines.last().is_some_and(|line| !line.ends_with('\r')) {
                    self.lines[last].push_str(ending);
                }
                self.lines.push(format!("{name}={value}"));
                self.positions.insert(name.to_owned(), last + 1);
            }
            return;
        };
        let line = &mut self.lines[index];
        let Some(equals) = line.find('=') else { return };
        let start = line.len() - line[equals + 1..].trim_start_matches([' ', '\t']).len();
        let length = match extent {
            Extent::Word => line[start..].find(char::is_whitespace).unwrap_or(line.len() - start),
            Extent::Line => line[start..].trim_end_matches([' ', '\t', '\r']).len(),
        };
        line.replace_range(start..start + length, value);
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }
}

/// A file made from nothing.
pub(super) fn new_text<'a>(section: &str, entries: impl IntoIterator<Item = (&'a str, String)>) -> String {
    let mut text = format!("{section}\r\n");
    for (name, value) in entries {
        text.push_str(&format!("{name}={value}\r\n"));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document(text: &str) -> Document {
        let lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
        let positions = entries(&lines, "[native]").unwrap().iter().map(|entry| (entry.name.to_owned(), entry.line)).collect();
        Document { lines, positions }
    }

    #[test]
    fn a_change_keeps_comments_spacing_and_line_endings() {
        let mut file = document("\u{feff}; mine\r\n[native]\r\n  hud_key =  ctrl f8\t \r\n# end\r\nmenu=on\r\n");
        file.set("hud_key", "f7", Extent::Line);
        file.set("menu", "off", Extent::Word);
        file.set("glow", "on", Extent::Line);
        assert_eq!(file.text(), "\u{feff}; mine\r\n[native]\r\n  hud_key =  f7\t \r\n# end\r\nmenu=off\r\nglow=on\r\n");
        let mut open = document("[native]\nmenu=on");
        open.set("glow", "on", Extent::Line);
        assert_eq!(open.text(), "[native]\nmenu=on\nglow=on");
        file.remove("hud_key");
        file.set("menu", "on", Extent::Word);
        file.set("glow", "off", Extent::Line);
        file.set("rain", "off", Extent::Line);
        assert_eq!(file.text(), "\u{feff}; mine\r\n[native]\r\n# end\r\nmenu=on\r\nglow=off\r\nrain=off\r\n");
    }

    #[test]
    fn anything_beside_the_section_is_refused() {
        let read = |text: &str| entries(&text.split('\n').map(str::to_owned).collect::<Vec<_>>(), "[uid]").map(|found| found.len());
        assert_eq!(read("[uid]\r\nmenu = hide\r\n; x\r\n"), Some(1));
        for refused in ["", "menu=hide\n", "[uid]\nmenu\n", "[uid]\n[uid]\n", "[other]\nmenu=hide", "[uid]\n[names]\nmenu=hide"] {
            assert_eq!(read(refused), None, "{refused}");
        }
        let lines = |text: &str| text.split('\n').map(str::to_owned).collect::<Vec<_>>();
        let named = |text: &str| sections(&lines(text), true).map(|found| found.iter().map(|one| (one.name.clone(), one.entries.len())).collect());
        assert_eq!(named("\u{feff}[A]\r\nx = 1 ; one\r\n; c\r\n[b]\r\n"), Ok(vec![("a".to_owned(), 1), ("b".to_owned(), 0)]));
        for (text, line) in [("x=1\n[a]", 1), ("[a]\n[A]", 2), ("[a]\nx", 2), ("[a", 1), ("[a] ; one\n", 1), ("; a\n", 1)] {
            assert_eq!(named(text), Err(line), "{text}");
        }
        let strict = lines("[a]\nx=1 ; one\n");
        assert_eq!(sections(&strict, false).map(|found| found[0].entries[0].value), Ok("1 ; one"));
        let wrong = |text: &str| scan(&text.split('\n').map(str::to_owned).collect::<Vec<_>>(), "[uid]").err();
        assert_eq!([wrong("; x\n[uid]\nmenu\n"), wrong("menu=hide"), wrong(""), wrong("[uid]\n")], [Some(3), Some(1), Some(1), None]);
    }
}
