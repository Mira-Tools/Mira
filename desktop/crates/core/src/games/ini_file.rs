//! Settings files that runtimes read and people edit, so a change touches one value and everything else stays as it
//! was written: SPF's, and those of the engine of the importers. A [`Dialect`] is how the reader understands them.

use std::fs;

use crate::{install::mi_forks::write_atomic, prelude::*};

/// Which of two entries of the same name counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::games) enum Wins {
    First,
    Last,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::games) struct Dialect {
    pub wins: Wins,
    /// A `;` behind a value starts a comment. Otherwise it belongs to the value.
    pub trailing_comments: bool,
    /// The reader takes no larger file.
    pub max_bytes: usize,
    /// The group of the messages about files.
    pub texts: &'static str,
}

#[derive(Clone, Debug)]
pub(in crate::games) struct Ini {
    lines: Vec<String>,
    dialect: Dialect,
    exact: bool,
    spaced: bool,
}

/// A line of a section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::games) struct Entry<'a> {
    /// From 0.
    pub line: usize,
    pub key: &'a str,
    pub value: &'a str,
}

enum Line<'a> {
    Section(&'a str),
    Entry(&'a str, &'a str),
    /// Something that is none of these, which a strict reader refuses.
    Unknown,
    Other,
}

/// A `;` outside of quotes starts a comment.
pub(in crate::games) fn without_comment(text: &str) -> &str {
    let mut quoted = false;
    let end = text.find(|letter: char| {
        quoted ^= letter == '"';
        letter == ';' && !quoted
    });
    text[..end.unwrap_or(text.len())].trim()
}

/// Only a `;` behind a blank starts a comment.
fn without_spaced_comment(text: &str) -> &str {
    let end = [" ;", "\t;"].into_iter().filter_map(|mark| text.find(mark)).min();
    text[..end.unwrap_or(text.len())].trim()
}

fn parse(line: &str, trailing_comments: bool) -> Line<'_> {
    let line = line.trim_start_matches('\u{feff}').trim();
    if line.starts_with([';', '#']) {
        return Line::Other;
    }
    if let Some(name) = without_comment(line).strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) {
        return Line::Section(name.trim());
    }
    match line.split_once('=') {
        Some((key, value)) if trailing_comments => Line::Entry(key.trim(), without_comment(value)),
        Some((key, value)) => Line::Entry(key.trim(), value.trim()),
        None if line.is_empty() => Line::Other,
        None => Line::Unknown,
    }
}

impl Ini {
    pub fn new(dialect: Dialect) -> Self {
        Self { lines: Vec::new(), dialect, exact: false, spaced: false }
    }

    pub fn from_text(text: &str, dialect: Dialect) -> Self {
        Self { lines: text.split('\n').map(str::to_owned).collect(), dialect, exact: false, spaced: false }
    }

    /// The reader tells entries apart that differ in capitals alone.
    pub fn exact(mut self) -> Self {
        self.exact = true;
        self
    }

    /// The reader takes a `;` behind a value for a comment when a blank goes before it, and for a part of the value
    /// otherwise. The dialect has no trailing comments then.
    pub fn spaced_comments(mut self) -> Self {
        self.spaced = true;
        self
    }

    /// `Ok(None)` without the file. The error says why the manager leaves the file alone.
    pub fn read(file: &Path, dialect: Dialect) -> Result<Option<Self>> {
        let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let broken = |reason: &str| Error::msg(t!(format!("{}.{reason}", dialect.texts), file = name));
        let bytes = match fs::read(file) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            read => read.map_err(|_| broken("unreadable"))?,
        };
        ensure!(bytes.len() <= dialect.max_bytes, broken("tooLarge"));
        let text = String::from_utf8(bytes).ok().filter(|text| !text.contains('\0')).ok_or_else(|| broken("notText"))?;
        Ok(Some(Self::from_text(&text, dialect)))
    }

    pub fn write(&self, file: &Path) -> Result<()> {
        let text = self.text();
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        ensure!(text.len() <= self.dialect.max_bytes, t!(format!("{}.tooLarge", self.dialect.texts), file = name));
        write_atomic(file, Some(text.as_bytes())).map_err(|error| {
            warn!("{}: {error:#}", file.display());
            Error::msg(t!(format!("{}.writeFailed", self.dialect.texts), file = name))
        })
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    fn parse<'a>(&self, line: &'a str) -> Line<'a> {
        match parse(line, self.dialect.trailing_comments) {
            Line::Entry(key, value) if self.spaced => Line::Entry(key, without_spaced_comment(value)),
            line => line,
        }
    }

    /// Lines that are neither blank, a comment, a section nor an entry, by their number from 0. So is an entry above the
    /// first section.
    pub fn strangers(&self) -> Vec<(usize, &str)> {
        let mut inside = false;
        let lines = self.lines.iter().enumerate();
        let strange = lines.filter(|(_, line)| match self.parse(line) {
            Line::Section(_) => {
                inside = true;
                false
            }
            Line::Entry(..) => !inside,
            Line::Unknown => true,
            Line::Other => false,
        });
        strange.map(|(index, line)| (index, line.trim())).collect()
    }

    /// Every section with its entries, in the order of the file.
    pub fn sections(&self) -> Vec<(&str, Vec<Entry<'_>>)> {
        let mut sections: Vec<(&str, Vec<Entry<'_>>)> = Vec::new();
        for (index, line) in self.lines.iter().enumerate() {
            match self.parse(line) {
                Line::Section(name) => sections.push((name, Vec::new())),
                Line::Entry(key, value) => {
                    if let Some((_, entries)) = sections.last_mut() {
                        entries.push(Entry { line: index, key, value });
                    }
                }
                Line::Unknown | Line::Other => {}
            }
        }
        sections
    }

    /// Every entry, wherever it stands.
    pub fn entries(&self) -> Vec<Entry<'_>> {
        let lines = self.lines.iter().enumerate();
        let entries = lines.filter_map(|(line, text)| match self.parse(text) {
            Line::Entry(key, value) => Some(Entry { line, key, value }),
            _ => None,
        });
        entries.collect()
    }

    /// Changes an entry for a reader without sections, or takes it out.
    pub fn set_anywhere(&mut self, key: &str, value: Option<&str>) {
        let lines: Vec<usize> = self.entries().iter().filter(|entry| entry.key == key).map(|entry| entry.line).collect();
        let Some(value) = value else {
            lines.iter().rev().for_each(|line| drop(self.lines.remove(*line)));
            return;
        };
        let Some(line) = lines.last() else {
            let added = format!("{key}={value}{}", self.ending());
            // Above the blank end of the last line.
            let place = self.lines.len() - usize::from(self.lines.last().is_some_and(String::is_empty));
            self.lines.insert(place, added);
            if place + 1 == self.lines.len() {
                self.lines.push(String::new());
            }
            return;
        };
        let old = self.entries().into_iter().find(|entry| entry.line == *line).map(|entry| entry.value.to_owned());
        self.replace(*line, &old.unwrap_or_default(), value);
    }

    /// Puts a value in the place of the one a line has.
    fn replace(&mut self, line: usize, old: &str, value: &str) {
        let text = &self.lines[line];
        let from = text.find('=').map_or(0, |equals| equals + 1);
        let start = if old.is_empty() { from } else { from + text[from..].find(old).unwrap_or_default() };
        self.lines[line].replace_range(start..start + old.len(), value);
    }

    /// The entries of a section. A second one of the name counts as part of it where the last entry wins.
    pub fn section(&self, name: &str) -> Vec<Entry<'_>> {
        let mut found = self.sections().into_iter().filter(|(own, _)| own.eq_ignore_ascii_case(name)).map(|(_, all)| all);
        match self.dialect.wins {
            Wins::First => found.next().unwrap_or_default(),
            Wins::Last => found.flatten().collect(),
        }
    }

    pub fn entry(&self, section: &str, key: &str) -> Option<Entry<'_>> {
        let is_key = |entry: &Entry<'_>| if self.exact { entry.key == key } else { entry.key.eq_ignore_ascii_case(key) };
        let mut found = self.section(section).into_iter().filter(is_key);
        match self.dialect.wins {
            Wins::First => found.next(),
            Wins::Last => found.last(),
        }
    }

    pub fn get(&self, section: &str, key: &str) -> Option<&str> {
        self.entry(section, key).map(|entry| entry.value)
    }

    fn ending(&self) -> &'static str {
        // A new file is written as Windows does.
        let is_windows = self.lines.first().is_none_or(|line| line.ends_with('\r') || self.lines.len() < 2);
        if is_windows { "\r" } else { "" }
    }

    /// Changes a value in place, or adds the entry behind the last one of its section.
    pub fn set(&mut self, section: &str, key: &str, value: &str) {
        if let Some(Entry { line, value: old, .. }) = self.entry(section, key) {
            let old = old.to_owned();
            self.replace(line, &old, value);
            return;
        }
        let (ending, trailing) = (self.ending(), self.dialect.trailing_comments);
        let is_ours = |line: &String| matches!(parse(line, trailing), Line::Section(name) if name.eq_ignore_ascii_case(section));
        let added = format!("{key}={value}{ending}");
        let Some(start) = self.lines.iter().position(is_ours) else {
            while self.lines.last().is_some_and(|line| line.trim().is_empty()) {
                self.lines.pop();
            }
            if let Some(last) = self.lines.last_mut() {
                if !last.ends_with(ending) {
                    last.push_str(ending);
                }
                self.lines.push(ending.into());
            }
            self.lines.extend([format!("[{section}]{ending}"), added, String::new()]);
            return;
        };
        let rest = &self.lines[start + 1..];
        let end = rest.iter().position(|line| matches!(self.parse(line), Line::Section(_))).unwrap_or(rest.len());
        // A comment at the end may be about the section that follows.
        let last = rest[..end].iter().rposition(|line| matches!(self.parse(line), Line::Entry(..))).map_or(0, |index| index + 1);
        let place = start + 1 + last;
        if !self.lines[place - 1].ends_with(ending) {
            self.lines[place - 1].push_str(ending);
        }
        self.lines.insert(place, added);
        if place + 1 == self.lines.len() {
            self.lines.push(String::new());
        }
    }

    /// Adds an empty section at the end, or before another one and the comments that stand above it.
    pub fn add_section(&mut self, section: &str, before: Option<&str>) {
        let ending = self.ending();
        let is_called = |line: &String, name: &str| matches!(self.parse(line), Line::Section(own) if own.eq_ignore_ascii_case(name));
        let place = before.and_then(|before| self.lines.iter().position(|line| is_called(line, before)));
        let Some(mut place) = place else {
            while self.lines.last().is_some_and(|line| line.trim().is_empty()) {
                self.lines.pop();
            }
            if let Some(last) = self.lines.last_mut() {
                if !last.ends_with(ending) {
                    last.push_str(ending);
                }
                self.lines.push(ending.into());
            }
            self.lines.extend([format!("[{section}]{ending}"), String::new()]);
            return;
        };
        while place > 0 && self.lines[place - 1].trim_start().starts_with([';', '#']) {
            place -= 1;
        }
        // The mark of the encoding stays the first thing in the file.
        let mark = if self.lines[place].starts_with('\u{feff}') { "\u{feff}" } else { "" };
        self.lines[place].drain(..mark.len());
        self.lines.splice(place..place, [format!("{mark}[{section}]{ending}"), ending.to_owned()]);
    }

    /// Puts entries of a section in this order, on the lines they have among them. Comments and other entries stay.
    pub fn arrange(&mut self, section: &str, keys: &[String]) {
        let found: Vec<usize> = keys.iter().filter_map(|key| self.entry(section, key)).map(|entry| entry.line).collect();
        let texts: Vec<String> = found.iter().map(|line| self.lines[*line].trim_end_matches('\r').to_owned()).collect();
        let mut places = found;
        places.sort_unstable();
        for (place, text) in places.into_iter().zip(texts) {
            let ending = if self.lines[place].ends_with('\r') { "\r" } else { "" };
            self.lines[place] = text + ending;
        }
    }

    pub fn remove(&mut self, section: &str, key: &str) {
        while let Some(Entry { line, .. }) = self.entry(section, key) {
            self.lines.remove(line);
        }
    }

    /// Takes a section out with its comments. False without one.
    pub fn remove_section(&mut self, section: &str) -> bool {
        let is_ours = |line: &String| matches!(self.parse(line), Line::Section(name) if name.eq_ignore_ascii_case(section));
        let Some(start) = self.lines.iter().position(is_ours) else { return false };
        let rest = &self.lines[start + 1..];
        let end = rest.iter().position(|line| matches!(self.parse(line), Line::Section(_))).unwrap_or(rest.len());
        self.lines.drain(start..start + 1 + end);
        true
    }
}

/// `true` as the runtimes read a switch. Nothing for any other word.
pub(in crate::games) fn switch(value: &str) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn with(wins: Wins) -> Dialect {
        Dialect { wins, trailing_comments: true, max_bytes: 1 << 16, texts: "desktop.spf.file" }
    }

    #[test]
    fn a_change_keeps_comments_other_keys_and_line_endings() {
        let text = "\u{feff}; mine\r\n[Hotkeys]\r\n  toggle_panel = Insert ; open\r\nunknown=1\r\n\r\n[Runtime]\r\nhide_uid=true\r\n";
        let mut file = Ini::from_text(text, with(Wins::First));
        file.set("hotkeys", "toggle_panel", "Ctrl+F7");
        file.set("Hotkeys", "menu_only", "true");
        file.set("Runtime", "hide_name", "true");
        file.set("UI", "language", "zh");
        assert_eq!(
            file.text(),
            "\u{feff}; mine\r\n[Hotkeys]\r\n  toggle_panel = Ctrl+F7 ; open\r\nunknown=1\r\nmenu_only=true\r\n\r\n\
             [Runtime]\r\nhide_uid=true\r\nhide_name=true\r\n\r\n[UI]\r\nlanguage=zh\r\n"
        );
        assert_eq!(file.get("HOTKEYS", "Toggle_Panel"), Some("Ctrl+F7"));
        file.set("UI", "language", "");
        file.set("UI", "language", "en");
        assert_eq!(file.get("UI", "language"), Some("en"));
    }

    #[test]
    fn a_new_file_holds_only_what_was_set() {
        let mut file = Ini::new(with(Wins::Last));
        file.set("hud", "hide_damage", "on");
        file.set("picture", "bloom", "off");
        file.set("hud", "hide_key", "F9");
        assert_eq!(file.text(), "[hud]\r\nhide_damage=on\r\nhide_key=F9\r\n\r\n[picture]\r\nbloom=off\r\n");
        let mut open = Ini::from_text("[hud]\nhide_damage=on", with(Wins::Last));
        open.set("hud", "hide_key", "F9");
        assert_eq!(open.text(), "[hud]\nhide_damage=on\nhide_key=F9\n");
    }

    #[test]
    fn a_section_is_added_before_another_one() {
        let mut file = Ini::from_text("\u{feff}; first\n[a]\nx=1\n\n# about b\n[b]\ny=1", with(Wins::Last));
        file.add_section("c", Some("B"));
        file.set("c", "z", "1");
        file.add_section("d", None);
        assert_eq!(file.text(), "\u{feff}; first\n[a]\nx=1\n\n[c]\nz=1\n\n# about b\n[b]\ny=1\n\n[d]\n");
        let mut first = Ini::from_text("\u{feff}[a]\r\nx=1\r\n", with(Wins::Last));
        first.add_section("c", Some("a"));
        assert_eq!(first.text(), "\u{feff}[c]\r\n\r\n[a]\r\nx=1\r\n");
    }

    #[test]
    fn the_entry_that_counts_is_the_one_that_changes() {
        let text = "[a]\nx=1\nx=2\n[b]\ny=1\n[a]\nx=3\n";
        let changed = |wins| {
            let mut file = Ini::from_text(text, with(wins));
            let before = file.get("a", "x").map(str::to_owned);
            file.set("a", "x", "9");
            (before.unwrap(), file.text())
        };
        assert_eq!(changed(Wins::First), ("1".into(), "[a]\nx=9\nx=2\n[b]\ny=1\n[a]\nx=3\n".into()));
        assert_eq!(changed(Wins::Last), ("3".into(), "[a]\nx=1\nx=2\n[b]\ny=1\n[a]\nx=9\n".into()));
        let mut file = Ini::from_text(text, with(Wins::First));
        file.remove("a", "x");
        assert!(file.remove_section("b") && !file.remove_section("b"));
        assert_eq!(file.text(), "[a]\n[a]\nx=3\n");
    }

    #[test]
    fn a_reader_without_trailing_comments_takes_them_for_the_value() {
        let text = "a=0\n[hide]\nuid = on ; mine\nnonsense\n# fine\n";
        let mut file = Ini::from_text(text, Dialect { trailing_comments: false, ..with(Wins::Last) });
        assert_eq!(file.get("hide", "uid"), Some("on ; mine"));
        assert_eq!(file.strangers(), [(0, "a=0"), (3, "nonsense")]);
        file.set("hide", "uid", "off");
        assert_eq!(file.text(), "a=0\n[hide]\nuid = off\nnonsense\n# fine\n");
        // A colour and a name may have what starts a comment elsewhere.
        let text = "[a]\ncolour = #ff8800 ; warm\nx;y=1;2\t; three\n";
        let mut file = Ini::from_text(text, Dialect { trailing_comments: false, ..with(Wins::Last) }).spaced_comments();
        assert_eq!((file.get("a", "colour"), file.get("a", "x;y")), (Some("#ff8800"), Some("1;2")));
        file.set("a", "colour", "#0088ff");
        assert_eq!(file.text(), text.replace("ff8800", "0088ff"));
    }

    #[test]
    fn entries_change_places_and_keep_their_comments_and_case() {
        let text = "[a]\r\n; first\r\nB.x = on\r\n\r\nb.x=off\r\nc=on";
        let mut file = Ini::from_text(text, with(Wins::Last)).exact();
        file.arrange("a", &["c".into(), "B.x".into(), "gone".into()]);
        assert_eq!(file.text(), "[a]\r\n; first\r\nc=on\r\n\r\nb.x=off\r\nB.x = on");
        file.set("a", "b.x", "on");
        file.remove("a", "c");
        assert_eq!(file.text(), "[a]\r\n; first\r\n\r\nb.x=on\r\nB.x = on");
    }
}
