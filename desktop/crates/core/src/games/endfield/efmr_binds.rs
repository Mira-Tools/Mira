//! The player's own keys for what Mods offer: `efmr-binds.ini` (`native/efmr/docs/control.md`, User shortcuts). A line is
//! `keys = source file, section, action`. EFMR keeps what it had before for one line it cannot read.

use std::fmt;

use super::{
    control_pipe::{Control, ControlError, ControlListReply, Failure, Listed},
    controls::{ControlGroup, ControlKind, TargetKind},
    efmr_shortcuts::{Modifiers, Shortcut, key_by_code},
    runtime_version::{Version, at_least},
    settings_file::{Document, Extent, FileFault, lines_of, save, scan},
};
use crate::{prelude::*, support::js};

const FILE: &str = "efmr-binds.ini";
const SECTION: &str = "[binds]";
/// The first runtime that reads the file.
pub const SINCE: Version = [1, 1, 0, 373];
const MAX_BYTES: usize = 65536;
/// What EFMR takes.
const BINDS: usize = 128;
const MODIFIERS: [&str; 3] = ["ctrl", "shift", "alt"];

/// What a key does.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BindAction {
    Play,
    Stop,
    /// Ends an animation that runs, or holds one that cannot end. Plays it otherwise.
    Toggle,
    Button { id: u32, secondary: bool },
    /// Moves a slider by this much, again and again while the key is held.
    Slider { id: u32, step: f64 },
}

impl fmt::Display for BindAction {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Play => formatter.write_str("play"),
            Self::Stop => formatter.write_str("stop"),
            Self::Toggle => formatter.write_str("toggle"),
            Self::Button { id, secondary } => write!(formatter, "button {id}{}", if *secondary { " secondary" } else { "" }),
            Self::Slider { id, step } => write!(formatter, "slider {id} {}{}", if *step < 0. { "-" } else { "+" }, js::number(step.abs())),
        }
    }
}

impl BindAction {
    fn parse(text: &str) -> Option<Self> {
        let id = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit()).then(|| text.parse().ok()).flatten().filter(|id| *id > 0);
        let text = text.to_lowercase();
        Some(match text.split_whitespace().collect::<Vec<_>>()[..] {
            ["play"] => Self::Play,
            ["stop"] => Self::Stop,
            ["toggle"] => Self::Toggle,
            ["button", control] => Self::Button { id: id(control)?, secondary: false },
            ["button", control, "secondary"] => Self::Button { id: id(control)?, secondary: true },
            ["slider", control, step] => {
                let (sign, size) = match step.split_at_checked(1)? {
                    ("+", size) => (1., size),
                    ("-", size) => (-1., size),
                    _ => return None,
                };
                let size = size.parse::<f64>().ok().filter(|size| size.is_finite() && *size > 0. && !step[1..].starts_with(['+', '-']))?;
                Self::Slider { id: id(control)?, step: sign * size }
            }
            _ => return None,
        })
    }
}

/// A key of the player's.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bind {
    /// `ctrl shift 1`, with the modifiers in this order.
    pub chord: String,
    /// The script, relative to EFMR's folder.
    pub source: String,
    pub section: String,
    pub action: BindAction,
}

/// Modifiers in any order and then a key, in EFMR's order. Nothing for what it would refuse.
fn chord(text: &str) -> Option<String> {
    let text = text.to_lowercase();
    let mut words: Vec<&str> = text.split_whitespace().collect();
    let key = words.pop().filter(|key| *key != "off" && Shortcut::HudKey.accepts(key, true))?;
    let held = MODIFIERS.into_iter().filter(|modifier| words.contains(modifier));
    let held: Vec<&str> = held.collect();
    (held.len() == words.len()).then(|| held.into_iter().chain([key]).collect::<Vec<_>>().join(" "))
}

/// The keys of a press, if they can be used.
pub fn recorded(code: &str, held: Modifiers) -> Option<String> {
    let held = [(held.ctrl, "ctrl"), (held.shift, "shift"), (held.alt, "alt"), (held.meta, "win")];
    let words: Vec<&str> = held.iter().filter(|(down, _)| *down).map(|(_, name)| *name).chain([key_by_code(code)?]).collect();
    chord(&words.join(" "))
}

fn parse(keys: &str, value: &str) -> Option<Bind> {
    // Folders can have commas in their names.
    let (rest, action) = value.rsplit_once(',')?;
    let (source, section) = rest.rsplit_once(',')?;
    let (source, section) = (source.trim(), section.trim());
    let has_names = !source.is_empty() && !section.is_empty();
    let action = BindAction::parse(action).filter(|_| has_names)?;
    Some(Bind { chord: chord(keys)?, source: source.replace('/', "\\"), section: section.to_owned(), action })
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BindSettings {
    /// EFMR keeps what it had before, and nothing can be changed.
    pub fault: Option<FileFault>,
    /// In the order of the file, which is that of their numbers in the running game.
    pub binds: Vec<Bind>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BindChange {
    Add(Bind),
    /// Other keys for the same.
    Rekey { chord: String, to: String },
    Remove(String),
}

fn read_file(root: &Path) -> std::result::Result<(Option<Document>, BindSettings), FileFault> {
    let mut settings = BindSettings::default();
    let Some(lines) = lines_of(root, FILE, MAX_BYTES)? else { return Ok((None, settings)) };
    if lines.iter().all(|line| line.trim().is_empty()) {
        return Ok((None, settings));
    }
    let fault = |line: usize| FileFault { file: FILE, line: Some(line) };
    let mut positions = Vec::new();
    for entry in scan(&lines, SECTION).map_err(fault)? {
        let bind = parse(entry.name, entry.value).filter(|_| settings.binds.len() < BINDS).ok_or_else(|| fault(entry.line + 1))?;
        positions.push((bind.chord.clone(), entry.line));
        settings.binds.push(bind);
    }
    let document = Document::new(lines, positions).map_err(fault)?;
    Ok((Some(document), settings))
}

/// Nothing when the EFMR of `version` does not read the file.
pub fn read(root: &Path, version: Option<&str>) -> Option<BindSettings> {
    at_least(version, SINCE).then(|| match read_file(root) {
        Ok((_, settings)) => settings,
        Err(fault) => BindSettings { fault: Some(fault), ..Default::default() },
    })
}

pub fn write(root: &Path, change: &BindChange) -> Result<()> {
    let invalid = || Error::msg(t!("backend.efmr.invalidValue"));
    let (document, settings) = read_file(root)?;
    let mut document = match document {
        Some(document) => document,
        None => Document::new(vec![format!("{SECTION}\r"), String::new()], []).unwrap_or_default(),
    };
    let is_taken = |keys: &str| document.positions.contains_key(keys);
    match change {
        BindChange::Add(bind) => {
            let keys = chord(&bind.chord).ok_or_else(invalid)?;
            let value = format!("{}, {}, {}", bind.source, bind.section, bind.action);
            // What it reads back has to be the same.
            ensure!(!value.contains(['\r', '\n']) && parse(&keys, &value).is_some_and(|read| read.action == bind.action), invalid());
            ensure!(!is_taken(&keys), t!("desktop.efmr.binds.taken"));
            ensure!(settings.binds.len() < BINDS, t!("desktop.efmr.binds.tooMany"));
            document.set(&keys, &value, Extent::Line);
        }
        BindChange::Rekey { chord: from, to } => {
            let to = chord(to).ok_or_else(invalid)?;
            if to == *from {
                return Ok(());
            }
            ensure!(!is_taken(&to), t!("desktop.efmr.binds.taken"));
            let line = &mut document.lines[*document.positions.get(from).ok_or_else(invalid)?];
            let end = line.find('=').map_or(0, |equals| line[..equals].trim_end().len());
            let start = end - line[..end].trim_start().len();
            line.replace_range(start..end, &to);
        }
        BindChange::Remove(keys) => document.remove(keys),
    }
    save(root, FILE, &document.text(), MAX_BYTES)
}

// ---- What a key can do ----

/// Something of a loaded Mod that can have a key.
#[derive(Clone, Debug, PartialEq)]
pub struct BindTarget {
    pub label: String,
    /// The menu it is in.
    pub menu: Option<String>,
    pub source: String,
    pub section: String,
    pub kind: BindKind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BindKind {
    Animation,
    /// The actions it has.
    Button { id: u32, primary: bool, secondary: bool },
    Slider { id: u32, min: f64, max: f64 },
}

impl BindTarget {
    /// Whether a key of the player's works this.
    pub fn is_of(&self, bind: &Bind) -> bool {
        let id = match (self.kind, bind.action) {
            (BindKind::Animation, BindAction::Play | BindAction::Stop | BindAction::Toggle) => true,
            (BindKind::Button { id, .. }, BindAction::Button { id: own, .. }) | (BindKind::Slider { id, .. }, BindAction::Slider { id: own, .. }) => id == own,
            _ => false,
        };
        id && self.section.eq_ignore_ascii_case(&bind.section) && self.source.eq_ignore_ascii_case(&bind.source)
    }
}

/// The targets of one Mod.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BindGroup {
    pub id: String,
    pub title: String,
    pub targets: Vec<BindTarget>,
}

/// Which file each menu is from. The list of controls does not tell.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MenuFiles {
    generation: Option<u32>,
    files: Vec<String>,
    menus: Vec<MenuFile>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct MenuFile {
    index: u32,
    file: Option<usize>,
}

impl MenuFiles {
    pub fn new(files: &[String], menus: impl Iterator<Item = (u32, Option<usize>)>) -> Self {
        Self { generation: None, files: files.to_vec(), menus: menus.map(|(index, file)| MenuFile { index, file }).collect() }
    }

    fn of(&self, menu: u32) -> Option<&String> {
        let menu = self.menus.iter().find(|known| known.index == menu)?;
        self.files.get(menu.file?).filter(|file| !file.is_empty())
    }
}

/// The controls of the running game with the files of their menus, both of the same scripts.
pub fn ask(control: &Control) -> std::result::Result<(Listed, MenuFiles), ControlError> {
    control.session(|connection| {
        let listed = Listed {
            status: connection.request("status", &[])?.read(control.spec)?,
            list: connection.request("list", &[])?.read(control.spec)?,
        };
        let files: MenuFiles = connection.request("hotkeys", &[])?.read(control.spec)?;
        if files.generation != listed.list.generation {
            return Err(control.spec.error(Failure::Remote { error: "stale".into(), reason: None, detail: None }));
        }
        Ok((listed, files))
    })
}

/// What can have a key, under the names and in the order the in-game window shows. Keys of scripts have one already.
pub fn targets(groups: &[ControlGroup], list: &ControlListReply, files: &MenuFiles) -> Vec<BindGroup> {
    let target = |item: &super::controls::ControlItem| {
        let named = |source: &str, section: &str, kind| BindTarget {
            label: item.label.clone(),
            menu: item.menu.clone(),
            source: source.replace('/', "\\"),
            section: section.to_owned(),
            kind,
        };
        let index = *item.target.indices.first()?;
        if item.target.kind == TargetKind::Animation {
            let track = list.animations.iter().find(|track| track.index == index)?;
            // Only those of a section of their own can have one.
            return (!track.section.is_empty()).then(|| named(&track.source, &track.section, BindKind::Animation));
        }
        let menu = list.menus.iter().find(|menu| menu.index == index)?;
        let id = *item.target.indices.get(1)?;
        let kind = match item.kind {
            ControlKind::Button { primary, secondary, .. } => BindKind::Button { id, primary, secondary },
            ControlKind::Slider { min, max, .. } => BindKind::Slider { id, min, max },
            _ => return None,
        };
        Some(named(files.of(index)?, &menu.section, kind))
    };
    let group = |group: &ControlGroup| {
        let targets: Vec<_> = group.items.iter().filter_map(target).collect();
        (!targets.is_empty()).then(|| BindGroup { id: group.id.clone(), title: group.title.clone(), targets })
    };
    groups.iter().filter_map(group).collect()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    const NEW: Option<&str> = Some("1.1.0.373");
    const FILE_TEXT: &str = "; mine\n[binds]\nctrl 1 = Mods\\Role\\Coat, red\\main.efvk, NativeAnimationWave, toggle\n\
        # sliders\n  Shift Ctrl Right =Mods/Role/Coat/menu.efpart,NativeMenuMain, slider 5 +0.05\n";

    fn bind(chord: &str, action: BindAction) -> Bind {
        Bind { chord: chord.into(), source: "Mods\\a\\b.efvk".into(), section: "nativemenumain".into(), action }
    }

    #[test]
    fn lines_are_read_as_efmr_does() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        fs::write(root.join(FILE), FILE_TEXT).unwrap();
        let settings = read(root, NEW).unwrap();
        assert_eq!(settings.binds[0].source, "Mods\\Role\\Coat, red\\main.efvk");
        assert_eq!((settings.binds[1].chord.as_str(), settings.binds[1].action), ("ctrl shift right", BindAction::Slider { id: 5, step: 0.05 }));
        for action in ["play", "stop", "toggle", "button 3", "button 3 secondary", "slider 5 -0.1", "slider 5 +2"] {
            assert_eq!(BindAction::parse(action).unwrap().to_string(), action);
        }
        for action in ["", "jump", "button", "button 0", "button +1", "button 1 2", "slider 5", "slider 5 0.1", "slider 5 +0", "slider 5 +-1", "play now"] {
            assert_eq!(BindAction::parse(action), None, "{action}");
        }
        for (text, line) in [
            ("[binds]\nf10 = a, b, play\n", 2),
            ("[binds]\nctrl ctrl a = a, b, play\n", 2),
            ("[binds]\na = b, play\n", 2),
            ("[binds]\na = x, b, play\nA = x, c, play\n", 3),
            ("a = x, b, play\n", 1),
        ] {
            fs::write(root.join(FILE), text).unwrap();
            assert_eq!(read(root, NEW).unwrap().fault.and_then(|fault| fault.line), Some(line), "{text}");
            assert!(write(root, &BindChange::Remove("a".into())).is_err());
        }
        fs::write(root.join(FILE), "").unwrap();
        assert_eq!(read(root, NEW), Some(BindSettings::default()));
        assert!(read(root, Some("1.1.0.372")).is_none());
    }

    #[test]
    fn a_key_is_added_changed_and_removed_in_its_line() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let text = || fs::read_to_string(root.join(FILE)).unwrap();
        write(root, &BindChange::Add(bind("f6", BindAction::Button { id: 3, secondary: false }))).unwrap();
        assert_eq!(text(), "[binds]\r\nf6=Mods\\a\\b.efvk, nativemenumain, button 3\r\n");
        fs::write(root.join(FILE), FILE_TEXT).unwrap();
        write(root, &BindChange::Rekey { chord: "ctrl shift right".into(), to: "alt f7".into() }).unwrap();
        write(root, &BindChange::Remove("ctrl 1".into())).unwrap();
        write(root, &BindChange::Add(bind("shift ctrl 2", BindAction::Slider { id: 1, step: -0.5 }))).unwrap();
        assert_eq!(
            text(),
            "; mine\n[binds]\n# sliders\n  alt f7 =Mods/Role/Coat/menu.efpart,NativeMenuMain, slider 5 +0.05\n\
             ctrl shift 2=Mods\\a\\b.efvk, nativemenumain, slider 1 -0.5\n"
        );
        assert!(write(root, &BindChange::Add(bind("alt f7", BindAction::Play))).is_err());
        assert!(write(root, &BindChange::Rekey { chord: "alt f7".into(), to: "ctrl shift 2".into() }).is_err());
        for keys in ["f10", "off", "ctrl", "mouse1", "win a"] {
            assert!(write(root, &BindChange::Add(bind(keys, BindAction::Play))).is_err(), "{keys}");
        }
    }

    #[test]
    fn a_press_becomes_keys_efmr_takes() {
        let held = |ctrl, alt, shift, meta| Modifiers { ctrl, alt, shift, meta };
        assert_eq!(recorded("Digit1", held(true, true, false, false)).as_deref(), Some("ctrl alt 1"));
        assert_eq!(recorded("F6", Modifiers::default()).as_deref(), Some("f6"));
        assert_eq!([recorded("F10", Modifiers::default()), recorded("KeyA", held(false, false, false, true)), recorded("Space", Modifiers::default())], [None, None, None]);
    }

    #[test]
    fn targets_have_the_files_of_their_menus() {
        let list: ControlListReply = serde_json::from_value(json!({
            "generation": 5,
            "animations": [
                { "index": 0, "source": "Mods/a/main.efvk", "name": "Wave", "group": "", "active": false, "paused": false, "speed": 1, "section": "nativeanimationwave" },
                { "index": 1, "source": "Mods\\a\\old.ini", "name": "Old", "group": "", "active": false, "paused": false, "speed": 1 }
            ],
            "keys": [{ "index": 0, "scope": "mods\\a\\old.ini", "section": "keycoat", "type": "cycle", "keys": ["f8"] }],
            "menus": [{ "index": 2, "scope": "panel", "section": "nativemenumain", "active": true, "controls": [
                { "id": 3, "kind": "button", "image": "resource\\panel\\coat", "enabled": true, "primary": { "run": true } },
                { "id": 5, "kind": "slider", "enabled": true, "variable": "$\\panel\\tint", "value": 0.5, "min": 0, "max": 2 }] }]
        }))
        .unwrap();
        let files: MenuFiles = serde_json::from_value(json!({
            "generation": 5, "files": ["Mods\\a\\main.efvk", "Mods\\a\\menu.efpart"], "menus": [{ "index": 2, "file": 1, "bindings": [] }]
        }))
        .unwrap();
        let groups = super::super::efmr_control_list::organize(&list, super::super::controls::ControlSource::Efmr, false, |_| 1, |group| group.id.clone());
        let found = targets(&groups, &list, &files);
        let names: Vec<_> = found.iter().flat_map(|group| &group.targets).map(|target| format!("{} {}", target.label, target.source)).collect();
        assert_eq!(names, ["Wave Mods\\a\\main.efvk", "coat Mods\\a\\menu.efpart", "tint Mods\\a\\menu.efpart"]);
        let slider = &found.last().unwrap().targets[1];
        assert_eq!(slider.kind, BindKind::Slider { id: 5, min: 0., max: 2. });
        let own = Bind { chord: "a".into(), source: "mods\\A\\menu.efpart".into(), section: "NativeMenuMain".into(), action: BindAction::Slider { id: 5, step: 1. } };
        assert!(slider.is_of(&own) && !found.last().unwrap().targets[0].is_of(&own));
    }
}
