//! SPF's settings and state files. People and SPF's own panel edit them too, so a change touches one value and
//! everything else stays as it was written.

use std::fs;

use crate::{install::mi_forks::write_atomic, prelude::*};

/// SPF takes no larger settings file.
const MAX_BYTES: usize = 64 * 1024;
/// The states of many Mods are in one file.
const MAX_STATE_BYTES: usize = 4 << 20;

/// Which of two entries of the same name counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::games) enum Wins {
    First,
    Last,
}

#[derive(Clone, Debug)]
pub(in crate::games) struct Ini {
    lines: Vec<String>,
    wins: Wins,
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
    Other,
}

/// A `;` outside of quotes starts a comment.
fn without_comment(text: &str) -> &str {
    let mut quoted = false;
    let end = text.find(|letter: char| {
        quoted ^= letter == '"';
        letter == ';' && !quoted
    });
    text[..end.unwrap_or(text.len())].trim()
}

fn parse(line: &str) -> Line<'_> {
    let line = line.trim_start_matches('\u{feff}').trim();
    if line.starts_with([';', '#']) {
        return Line::Other;
    }
    if let Some(name) = without_comment(line).strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) {
        return Line::Section(name.trim());
    }
    match line.split_once('=') {
        Some((key, value)) => Line::Entry(key.trim(), without_comment(value)),
        None => Line::Other,
    }
}

impl Ini {
    pub fn new(wins: Wins) -> Self {
        Self { lines: Vec::new(), wins }
    }

    pub fn from_text(text: &str, wins: Wins) -> Self {
        Self { lines: text.split('\n').map(str::to_owned).collect(), wins }
    }

    /// `Ok(None)` without the file. The error says why the manager leaves the file alone.
    pub fn read(file: &Path, wins: Wins) -> Result<Option<Self>> {
        Self::read_up_to(file, wins, MAX_BYTES)
    }

    pub fn read_state(file: &Path) -> Result<Option<Self>> {
        Self::read_up_to(file, Wins::First, MAX_STATE_BYTES)
    }

    fn read_up_to(file: &Path, wins: Wins, limit: usize) -> Result<Option<Self>> {
        let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let broken = |reason: &str| Error::msg(t!(format!("desktop.spf.file.{reason}"), file = name));
        let bytes = match fs::read(file) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            read => read.map_err(|_| broken("unreadable"))?,
        };
        ensure!(bytes.len() <= limit, broken("tooLarge"));
        let text = String::from_utf8(bytes).ok().filter(|text| !text.contains('\0')).ok_or_else(|| broken("notText"))?;
        Ok(Some(Self::from_text(&text, wins)))
    }

    pub fn write(&self, file: &Path) -> Result<()> {
        write_atomic(file, Some(self.text().as_bytes())).map_err(|error| {
            warn!("{}: {error:#}", file.display());
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            Error::msg(t!("desktop.spf.file.writeFailed", file = name))
        })
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    /// Every section with its entries, in the order of the file.
    pub fn sections(&self) -> Vec<(&str, Vec<Entry<'_>>)> {
        let mut sections: Vec<(&str, Vec<Entry<'_>>)> = Vec::new();
        for (index, line) in self.lines.iter().enumerate() {
            match parse(line) {
                Line::Section(name) => sections.push((name, Vec::new())),
                Line::Entry(key, value) => {
                    if let Some((_, entries)) = sections.last_mut() {
                        entries.push(Entry { line: index, key, value });
                    }
                }
                Line::Other => {}
            }
        }
        sections
    }

    /// The entries of a section. A second one of the name counts as part of it where the last entry wins.
    pub fn section(&self, name: &str) -> Vec<Entry<'_>> {
        let mut found = self.sections().into_iter().filter(|(own, _)| own.eq_ignore_ascii_case(name)).map(|(_, all)| all);
        match self.wins {
            Wins::First => found.next().unwrap_or_default(),
            Wins::Last => found.flatten().collect(),
        }
    }

    pub fn entry(&self, section: &str, key: &str) -> Option<Entry<'_>> {
        let mut found = self.section(section).into_iter().filter(|entry| entry.key.eq_ignore_ascii_case(key));
        match self.wins {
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
            let text = &self.lines[line];
            let from = text.find('=').map_or(0, |equals| equals + 1);
            let start = if old.is_empty() { from } else { from + text[from..].find(old).unwrap_or_default() };
            let end = start + old.len();
            self.lines[line].replace_range(start..end, value);
            return;
        }
        let ending = self.ending();
        let is_ours = |line: &String| matches!(parse(line), Line::Section(name) if name.eq_ignore_ascii_case(section));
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
        let end = rest.iter().position(|line| matches!(parse(line), Line::Section(_))).unwrap_or(rest.len());
        // A comment at the end may be about the section that follows.
        let last = rest[..end].iter().rposition(|line| matches!(parse(line), Line::Entry(..))).map_or(0, |index| index + 1);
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
        let is_called = |line: &String, name: &str| matches!(parse(line), Line::Section(own) if own.eq_ignore_ascii_case(name));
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

    pub fn remove(&mut self, section: &str, key: &str) {
        while let Some(Entry { line, .. }) = self.entry(section, key) {
            self.lines.remove(line);
        }
    }

    /// Takes a section out with its comments. False without one.
    pub fn remove_section(&mut self, section: &str) -> bool {
        let is_ours = |line: &String| matches!(parse(line), Line::Section(name) if name.eq_ignore_ascii_case(section));
        let Some(start) = self.lines.iter().position(is_ours) else { return false };
        let rest = &self.lines[start + 1..];
        let end = rest.iter().position(|line| matches!(parse(line), Line::Section(_))).unwrap_or(rest.len());
        self.lines.drain(start..start + 1 + end);
        true
    }
}

/// `true` as SPF reads a switch. Nothing for any other word.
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

    #[test]
    fn a_change_keeps_comments_other_keys_and_line_endings() {
        let text = "\u{feff}; mine\r\n[Hotkeys]\r\n  toggle_panel = Insert ; open\r\nunknown=1\r\n\r\n[Runtime]\r\nhide_uid=true\r\n";
        let mut file = Ini::from_text(text, Wins::First);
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
        let mut file = Ini::new(Wins::Last);
        file.set("hud", "hide_damage", "on");
        file.set("picture", "bloom", "off");
        file.set("hud", "hide_key", "F9");
        assert_eq!(file.text(), "[hud]\r\nhide_damage=on\r\nhide_key=F9\r\n\r\n[picture]\r\nbloom=off\r\n");
        let mut open = Ini::from_text("[hud]\nhide_damage=on", Wins::Last);
        open.set("hud", "hide_key", "F9");
        assert_eq!(open.text(), "[hud]\nhide_damage=on\nhide_key=F9\n");
    }

    #[test]
    fn a_section_is_added_before_another_one() {
        let mut file = Ini::from_text("\u{feff}; first\n[a]\nx=1\n\n# about b\n[b]\ny=1", Wins::Last);
        file.add_section("c", Some("B"));
        file.set("c", "z", "1");
        file.add_section("d", None);
        assert_eq!(file.text(), "\u{feff}; first\n[a]\nx=1\n\n[c]\nz=1\n\n# about b\n[b]\ny=1\n\n[d]\n");
        let mut first = Ini::from_text("\u{feff}[a]\r\nx=1\r\n", Wins::Last);
        first.add_section("c", Some("a"));
        assert_eq!(first.text(), "\u{feff}[c]\r\n\r\n[a]\r\nx=1\r\n");
    }

    #[test]
    fn the_entry_that_counts_is_the_one_that_changes() {
        let text = "[a]\nx=1\nx=2\n[b]\ny=1\n[a]\nx=3\n";
        let changed = |wins| {
            let mut file = Ini::from_text(text, wins);
            let before = file.get("a", "x").map(str::to_owned);
            file.set("a", "x", "9");
            (before.unwrap(), file.text())
        };
        assert_eq!(changed(Wins::First), ("1".into(), "[a]\nx=9\nx=2\n[b]\ny=1\n[a]\nx=3\n".into()));
        assert_eq!(changed(Wins::Last), ("3".into(), "[a]\nx=1\nx=2\n[b]\ny=1\n[a]\nx=9\n".into()));
        let mut file = Ini::from_text(text, Wins::First);
        file.remove("a", "x");
        assert!(file.remove_section("b") && !file.remove_section("b"));
        assert_eq!(file.text(), "[a]\n[a]\nx=3\n");
    }
}
