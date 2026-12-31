//! What SPF reads of a Mod, `mod.ini` or `<name>.spf.ini`, as far as the pages show it: that it is there, and the
//! keys it binds.

use std::fs;

use crate::{
    games::definitions::DISABLED_PREFIX,
    i18n,
    mods::hotkeys::{self, Hotkey, HotkeyGroup},
    prelude::*,
};

const MAX_DEPTH: usize = 8;
const MAX_SIZE: u64 = 4 << 20;

struct Section {
    name: String,
    /// In the order of the file, the names in lower case.
    entries: Vec<(String, String)>,
}

impl Section {
    fn get(&self, key: &str) -> Option<&str> {
        self.entries.iter().find(|(name, _)| name == key).map(|(_, value)| value.as_str()).filter(|value| !value.is_empty())
    }
    fn is(&self, kind: &str) -> bool {
        self.name.get(..kind.len()).is_some_and(|start| start.eq_ignore_ascii_case(kind))
    }
    fn label(&self) -> Option<&str> {
        let own = if i18n::language().starts_with("zh") { "label.zh" } else { "label.en" };
        self.get(own).or_else(|| self.get("label"))
    }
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

fn sections(text: &str) -> Vec<Section> {
    let mut sections: Vec<Section> = Vec::new();
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if line.is_empty() || line.starts_with([';', '#']) {
            continue;
        }
        let bare = without_comment(line);
        if let Some(name) = bare.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) {
            sections.push(Section { name: name.trim().to_owned(), entries: Vec::new() });
        } else if let (Some(section), Some((key, value))) = (sections.last_mut(), line.split_once('=')) {
            section.entries.push((key.trim().to_ascii_lowercase(), without_comment(value.trim()).to_owned()));
        }
    }
    sections
}

fn read(file: &Path) -> Option<Vec<Section>> {
    if fs::metadata(file).ok()?.len() > MAX_SIZE {
        return None;
    }
    let sections = sections(&String::from_utf8_lossy(&fs::read(file).ok()?));
    sections.iter().any(|section| section.name.eq_ignore_ascii_case("mod")).then_some(sections)
}

/// Visits the manifests below a folder as SPF finds them, until `visit` returns true.
fn walk(folder: &Path, depth: usize, visit: &mut dyn FnMut(&Path, Vec<Section>) -> bool) -> bool {
    let mut entries: Vec<_> = fs::read_dir(folder).into_iter().flatten().flatten().collect();
    entries.sort_by_key(|entry| entry.file_name().to_ascii_lowercase());
    let (folders, files): (Vec<_>, Vec<_>) = entries.into_iter().partition(|entry| entry.path().is_dir());
    let is_manifest = |name: &str| name == "mod.ini" || name.len() > 8 && name.ends_with(".spf.ini");
    for file in files {
        if is_manifest(&file.file_name().to_string_lossy().to_ascii_lowercase())
            && let Some(sections) = read(&file.path())
            && visit(folder, sections)
        {
            return true;
        }
    }
    folders.into_iter().any(|entry| {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        let skipped = name.starts_with(['_', '.'])
            || name.starts_with(&DISABLED_PREFIX.to_ascii_lowercase())
            || name == "disabled"
            || name.ends_with(".disabled");
        depth < MAX_DEPTH && !skipped && walk(&entry.path(), depth + 1, visit)
    })
}

/// Whether SPF has something to do for this Mod.
pub fn is_used_by(folder: &Path) -> bool {
    walk(folder, 0, &mut |_, _| true)
}

/// Unreal's names of the keys that scripts call otherwise. SPF also takes `VK_` and a hexadecimal number.
const KEYS: &[(&str, &str)] = &[
    ("zero", "0"),
    ("one", "1"),
    ("two", "2"),
    ("three", "3"),
    ("four", "4"),
    ("five", "5"),
    ("six", "6"),
    ("seven", "7"),
    ("eight", "8"),
    ("nine", "9"),
    ("leftbracket", "VK_OEM_4"),
    ("rightbracket", "VK_OEM_6"),
    ("semicolon", "VK_OEM_1"),
    ("comma", "VK_OEM_COMMA"),
    ("period", "VK_OEM_PERIOD"),
    ("slash", "VK_OEM_2"),
    ("tilde", "VK_OEM_3"),
    ("spacebar", "VK_SPACE"),
    ("thumbmousebutton", "VK_XBUTTON1"),
    ("mouse4", "VK_XBUTTON1"),
    ("thumbmousebutton2", "VK_XBUTTON2"),
    ("mouse5", "VK_XBUTTON2"),
    ("vk_6a", "VK_MULTIPLY"),
    ("vk_6b", "VK_ADD"),
    ("vk_6d", "VK_SUBTRACT"),
    ("vk_6e", "VK_DECIMAL"),
    ("vk_6f", "VK_DIVIDE"),
];

/// `Alt+NumPadOne` as a key expression of other scripts, `alt VK_NUMPAD1`.
fn expression(key: &str, modifier: &str) -> Option<String> {
    let (held, key) = key.rsplit_once('+').filter(|(_, key)| !key.is_empty()).unwrap_or(("", key));
    let key = key.trim().to_ascii_lowercase();
    if key.is_empty() || key == "none" {
        return None;
    }
    let digit = |name: &str| KEYS[..10].iter().position(|(word, digit)| *word == name || *digit == name);
    let pad = key.strip_prefix("numpad").or_else(|| key.strip_prefix("num")).map(str::trim).and_then(digit);
    let hex = key.strip_prefix("vk_").filter(|code| code.len() <= 2 && u8::from_str_radix(code, 16).is_ok());
    let known = KEYS.iter().find(|(name, _)| *name == key).map(|(_, name)| *name);
    let name = match (pad, known, hex) {
        (Some(digit), ..) => format!("VK_NUMPAD{digit}"),
        (None, Some(name), _) => name.to_owned(),
        (None, None, Some(code)) => format!("0x{code}"),
        _ => key.clone(),
    };
    let held = format!("{held} {modifier}").to_ascii_lowercase();
    let is_held = |names: &[&str]| names.iter().any(|name| held.contains(name));
    let modifiers = [("ctrl", is_held(&["ctrl", "control"])), ("alt", is_held(&["alt"])), ("shift", is_held(&["shift"]))];
    let words = modifiers.into_iter().filter(|(_, held)| *held).map(|(name, _)| name);
    Some(words.chain([name.as_str()]).collect::<Vec<_>>().join(" "))
}

/// What a key does, in the author's words.
fn purpose<'a>(section: &'a Section, all: &'a [Section]) -> &'a str {
    if let Some(label) = section.label() {
        return label;
    }
    let named = |name: &str, kind: &str| {
        let is_it = |other: &&Section| {
            other.name.eq_ignore_ascii_case(name)
                || other.is(kind) && other.name[kind.len()..].eq_ignore_ascii_case(name)
        };
        all.iter().find(is_it).and_then(Section::label)
    };
    let of_variable = |variable: &str| {
        let sets = |other: &&Section| other.get("variable").is_some_and(|name| name.eq_ignore_ascii_case(variable));
        all.iter().find(sets).and_then(Section::label)
    };
    let action = section.get("action").and_then(|name| named(name, "Action"));
    let variable = || section.entries.iter().find(|(name, _)| name.starts_with('$')).and_then(|(name, _)| of_variable(name));
    let kind = ["ToggleGroup", "Animation", "Attach", "UIWidget", "Event", "Key"].into_iter().find(|kind| section.is(kind));
    let rest = section.name[kind.map_or(0, str::len)..].trim_start_matches('_');
    action.or_else(variable).unwrap_or(if rest.is_empty() { &section.name } else { rest })
}

fn keys_of(sections: &[Section]) -> Vec<Hotkey> {
    let binds = |section: &&Section| {
        ["ToggleGroup", "Animation", "Attach", "UIWidget", "Event", "Key"].into_iter().any(|kind| section.is(kind))
    };
    let bound = sections.iter().filter(binds).filter_map(|section| {
        let expression = expression(section.get("key")?, section.get("modifier").unwrap_or_default())?;
        hotkeys::bound_key(&section.name, purpose(section, sections), &expression)
    });
    hotkeys::dedupe_hotkeys(bound.collect())
}

/// The keys of a Mod, by the folder of the manifest that binds them.
pub fn hotkey_groups(folder: &Path, mod_name: &str) -> Vec<HotkeyGroup> {
    let mut groups: Vec<HotkeyGroup> = Vec::new();
    walk(folder, 0, &mut |place, sections| {
        let found = keys_of(&sections);
        if !found.is_empty() {
            let relative_path = place.strip_prefix(folder).unwrap_or(place).to_string_lossy().replace('\\', "/");
            let name = match place.file_name().filter(|_| !relative_path.is_empty()) {
                Some(name) => name.to_string_lossy().into_owned(),
                None => mod_name.to_owned(),
            };
            match groups.iter_mut().find(|group| group.relative_path == relative_path) {
                Some(group) => group.hotkeys.extend(found),
                None => groups.push(HotkeyGroup { name, relative_path, hotkeys: found }),
            }
        }
        false
    });
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::test_files::write;

    const MANIFEST: &str = "\u{feff}[Mod] ; made by hand
id=Toggle

[ToggleGroupSleeves]
label=袖子 ; both
label.en=Sleeves
key=NumPadOne
state.0.label=显示

[ToggleGroupNone]
key=None

[ParameterGlow]
variable=$glow
label=发光

[KeyGlow]
key=Alt+F7
$glow=0, 1

[ActionReset]
label=复位

[Key_Reset]
key = LeftBracket
modifier = Ctrl+Shift
action=Reset

[AnimationSway]
key=vk_6A
";

    #[test]
    fn keys_are_read_with_the_authors_names_for_them() {
        let folder = tempfile::tempdir().unwrap();
        write(folder.path(), "mod.ini", MANIFEST);
        write(folder.path(), "extra/part.spf.ini", "[Mod]\nid=part\n[KeyX]\nkey=ThumbMouseButton\n");
        write(folder.path(), "DISABLED_old/mod.ini", "[Mod]\nid=old\n[KeyX]\nkey=X\n");
        write(folder.path(), "_backup/mod.ini", "[Mod]\nid=old\n[KeyX]\nkey=X\n");
        let groups = hotkey_groups(folder.path(), "Alf");
        let shown: Vec<_> = groups
            .iter()
            .map(|group| {
                let keys = group.hotkeys.iter().map(|key| format!("{}={}", key.description, key.keys.join("+")));
                (group.name.as_str(), keys.collect::<Vec<_>>())
            })
            .collect();
        assert_eq!(shown[0], ("Alf", ["袖子=NumPad1", "发光=Alt+F7", "复位=Ctrl+Shift+[", "Sway=NumPad*"].map(str::to_owned).to_vec()));
        assert_eq!(shown[1].0, "extra");
        assert_eq!((shown[1].1.len(), shown.len()), (1, 2));
        assert!(groups[0].hotkeys.iter().all(|key| key.can_apply));
    }

    #[test]
    fn only_a_manifest_of_spf_counts() {
        let folder = tempfile::tempdir().unwrap();
        write(folder.path(), "a/mod.ini", "[Constants]\nglobal $x = 1\n");
        write(folder.path(), "a/x_P.pak", "");
        assert!(!is_used_by(&folder.path().join("a")));
        write(folder.path(), "b/inner/Look.spf.ini", "[Mod]\nid=b\n");
        assert!(is_used_by(&folder.path().join("b")));
    }
}
