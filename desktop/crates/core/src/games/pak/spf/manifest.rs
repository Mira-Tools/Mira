//! What SPF reads of a Mod, `mod.ini` or `<name>.spf.ini`, as far as the pages show it: that it is there, what it says
//! about itself, and the keys it binds. A key the player changed in the game is in `state`.

use std::fs;

use super::{
    key::SpfKey,
    state::{self, SavedState},
};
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
    /// The text in the player's language, or the one without a language.
    fn localized(&self, key: &str) -> Option<&str> {
        let own = if i18n::language().starts_with("zh") { "zh" } else { "en" };
        self.get(&format!("{key}.{own}")).or_else(|| self.get(key))
    }
    fn label(&self) -> Option<&str> {
        self.localized("label")
    }
    /// The name behind what every section of this kind begins with.
    fn rest(&self, kind: &str) -> &str {
        Some(&self.name[kind.len()..]).filter(|rest| !rest.is_empty()).unwrap_or(&self.name)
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

/// What the `[Mod]` section of a manifest says about the Mod, about others and about SPF.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Declared {
    pub id: String,
    /// What it calls itself, in the player's language where the author gave one.
    pub name: String,
    pub author: String,
    pub version: String,
    pub description: String,
    /// Ids of Mods that have to be on as well, and of Mods that must not be.
    pub requires: Vec<String>,
    pub conflicts: Vec<String>,
    /// The oldest SPF that will do, empty for any.
    pub min_spf_version: String,
}

/// One for each manifest of a Mod.
pub fn declared(folder: &Path) -> Vec<Declared> {
    let mut found = Vec::new();
    walk(folder, 0, &mut |_, sections| {
        if let Some(section) = mod_section(&sections) {
            let text = |key| section.get(key).unwrap_or_default().to_owned();
            let own = |key| section.localized(key).unwrap_or_default().to_owned();
            let list = |key| {
                let ids = section.get(key).unwrap_or_default().split(',').map(str::trim);
                ids.filter(|id| !id.is_empty()).map(str::to_owned).collect()
            };
            found.push(Declared {
                id: text("id"),
                name: own("name"),
                author: text("author"),
                version: text("version"),
                description: own("description"),
                requires: list("requires"),
                conflicts: list("conflicts"),
                min_spf_version: text("min_spf_version"),
            });
        }
        false
    });
    found
}

/// Names of keys in the words of other scripts, by SPF's.
const KEYS: &[(&str, &str)] = &[
    ("leftbracket", "VK_OEM_4"),
    ("rightbracket", "VK_OEM_6"),
    ("semicolon", "VK_OEM_1"),
    ("comma", "VK_OEM_COMMA"),
    ("period", "VK_OEM_PERIOD"),
    ("slash", "VK_OEM_2"),
    ("tilde", "VK_OEM_3"),
    ("space", "VK_SPACE"),
    ("mouse4", "VK_XBUTTON1"),
    ("mouse5", "VK_XBUTTON2"),
    ("vk_6a", "VK_MULTIPLY"),
    ("vk_6b", "VK_ADD"),
    ("vk_6d", "VK_SUBTRACT"),
    ("vk_6e", "VK_DECIMAL"),
    ("vk_6f", "VK_DIVIDE"),
];

/// `Alt+Num1` as a key expression of other scripts, `alt VK_NUMPAD1`.
fn expression(key: &SpfKey) -> String {
    let text = key.to_string().to_ascii_lowercase();
    let mut words: Vec<&str> = text.split('+').collect();
    let name = words.pop().unwrap_or_default();
    let name = match (name.strip_prefix("num"), name.strip_prefix("vk_"), KEYS.iter().find(|known| known.0 == name)) {
        (Some(digit), ..) => format!("VK_NUMPAD{digit}"),
        (.., Some((_, known))) => (*known).to_owned(),
        (_, Some(code), _) => format!("0x{code}"),
        _ => name.to_owned(),
    };
    words.into_iter().chain([name.as_str()]).collect::<Vec<_>>().join(" ")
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
    let kind = ["ToggleGroup", "Animation", "Attach", "UIWidget", "Event", "Key", "Rule"].into_iter().find(|kind| section.is(kind));
    let rest = section.name[kind.map_or(0, str::len)..].trim_start_matches('_');
    action.or_else(variable).unwrap_or(if rest.is_empty() { &section.name } else { rest })
}

/// A key a manifest binds, or could bind: a toggle group also answers to one the player gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Binding {
    /// The section, for people.
    section: String,
    /// What SPF calls it in `state.ini`.
    pub id: String,
    pub label: String,
    /// The author's own.
    pub key: Option<SpfKey>,
    /// It steps backwards.
    pub reverse: bool,
}

/// `on=key.press(F7)` of a rule.
fn event_key(section: &Section) -> Option<SpfKey> {
    let (event, name) = section.get("on")?.strip_suffix(')')?.split_once('(')?;
    let is_key = ["key.press", "key.release", "key.hold"].iter().any(|known| known.eq_ignore_ascii_case(event.trim()));
    SpfKey::parse(name).filter(|_| is_key)
}

/// The rules are those of `spf_program_compiler.cpp`.
fn bindings(sections: &[Section]) -> Vec<Binding> {
    let key_of = |section: &Section, name: &str, modifier: &str| {
        SpfKey::with_modifier(section.get(name).unwrap_or_default(), section.get(modifier).unwrap_or_default())
    };
    let binding = |section: &Section| {
        let key = if section.is("Rule") { event_key(section) } else { key_of(section, "key", "modifier") };
        let id = if section.is("ToggleGroup") {
            let own = section.get("id").map(str::to_owned);
            format!("group:{}", own.unwrap_or_else(|| slug(section.rest("ToggleGroup"))))
        } else {
            key.as_ref()?;
            match section {
                section if section.is("Animation") => format!("anim:{}", section.rest("Animation")),
                section if section.is("UIWidget") => format!("uiwidget:{}", section.rest("UIWidget")),
                section if section.is("Attach") => format!("attach:{}", section.rest("Attach")),
                section if section.is("Rule") => format!("rule:{}", section.name),
                section if ["Event", "Key"].into_iter().any(|kind| section.is(kind)) => section.name.clone(),
                _ => return None,
            }
        };
        let label = purpose(section, sections).to_owned();
        Some(Binding { section: section.name.clone(), id, label, key, reverse: false })
    };
    // A group and a key that steps through values can have another one that steps back.
    let back = |section: &Section| {
        let steps = section.is("ToggleGroup") || section.is("Key") || section.is("Event");
        let key = key_of(section, "back", "back_modifier").filter(|_| steps)?;
        let forth = binding(section).map(|binding| binding.id).unwrap_or_else(|| section.name.clone());
        let label = purpose(section, sections).to_owned();
        Some(Binding { section: section.name.clone(), id: format!("{forth}:back"), label, key: Some(key), reverse: true })
    };
    sections.iter().flat_map(|section| [binding(section), back(section)]).flatten().collect()
}

/// As SPF makes an id of a section's name.
fn slug(name: &str) -> String {
    let mut slug = String::new();
    for letter in name.chars() {
        if letter.is_ascii_alphanumeric() {
            slug.push(letter.to_ascii_lowercase());
        } else if matches!(letter, '_' | '-' | ' ') && !slug.is_empty() && !slug.ends_with('_') {
            slug.push('_');
        }
    }
    let slug = slug.trim_end_matches('_');
    if slug.is_empty() { "var".into() } else { slug.into() }
}

fn mod_section(sections: &[Section]) -> Option<&Section> {
    sections.iter().find(|section| section.name.eq_ignore_ascii_case("mod"))
}

/// The bindings of one manifest.
pub(super) struct Bound {
    /// The folder of the manifest.
    pub folder: PathBuf,
    pub mod_id: String,
    pub name: String,
    pub bindings: Vec<Binding>,
}

pub(super) fn bound(folder: &Path) -> Vec<Bound> {
    let mut found = Vec::new();
    walk(folder, 0, &mut |place, sections| {
        if let Some((section, mod_id)) = mod_section(&sections).and_then(|section| Some((section, section.get("id")?))) {
            let name = section.localized("name").unwrap_or(mod_id).to_owned();
            let (folder, mod_id) = (place.to_path_buf(), mod_id.to_owned());
            found.push(Bound { folder, mod_id, name, bindings: bindings(&sections) });
        }
        false
    });
    found
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ControlSort {
    Group,
    Value,
    Animation,
}

/// Something the player can change in the game.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct DeclaredControl {
    /// What it has in `state.ini`: `$group_sleeves`, `$glow`, or `speed.sway` of an animation.
    pub entry: String,
    pub sort: ControlSort,
    /// The author's names for it in every language, the one for the player first.
    pub labels: Vec<String>,
    /// The names of a group's states.
    pub states: Vec<String>,
    pub default: f64,
}

/// The controls of one manifest. Groups, values and animations each stand in the order SPF lists them.
pub(super) struct Controls {
    pub mod_id: String,
    pub controls: Vec<DeclaredControl>,
}

pub(super) fn controls(folder: &Path) -> Vec<Controls> {
    let mut found = Vec::new();
    walk(folder, 0, &mut |_, sections| {
        if let Some(mod_id) = mod_section(&sections).and_then(|section| section.get("id")) {
            found.push(Controls { mod_id: mod_id.to_ascii_lowercase(), controls: declared_controls(&sections) });
        }
        false
    });
    found
}

/// The rules are those of `spf_program_compiler.cpp` and `OpenParameters` of `spf_control_host.cpp`.
fn declared_controls(sections: &[Section]) -> Vec<DeclaredControl> {
    const MOST_STATES: usize = 64;
    let number = |section: &Section| section.get("default").and_then(|value| value.parse().ok()).unwrap_or_default();
    let control = |section: &Section, entry: String, sort: ControlSort, unnamed: &str| {
        let others = section.entries.iter().filter(|(name, _)| name == "label" || name.starts_with("label."));
        let own = section.label().unwrap_or(unnamed).to_owned();
        let others = others.map(|(_, label)| label.clone()).filter(|label| !label.is_empty() && *label != own);
        let labels = std::iter::once(own.clone()).chain(others).collect();
        DeclaredControl { entry: entry.to_ascii_lowercase(), sort, labels, states: Vec::new(), default: number(section) }
    };
    let of_kind = |kind: &'static str| sections.iter().filter(move |section| section.is(kind));
    let groups = of_kind("ToggleGroup").map(|section| {
        let id = section.get("id").map_or_else(|| slug(section.rest("ToggleGroup")), str::to_owned);
        let variable = section.get("variable").map_or_else(|| format!("$group_{}", slug(&id)), str::to_owned);
        let count = section.entries.iter().filter_map(|(name, _)| {
            let index: usize = name.strip_prefix("state.")?.split_once('.')?.0.parse().ok()?;
            (index < MOST_STATES).then_some(index + 1)
        });
        let count = count.max().unwrap_or(2);
        let name = |index: usize| {
            let own = section.localized(&format!("state.{index}.label"));
            own.map_or_else(|| (index + 1).to_string(), str::to_owned)
        };
        DeclaredControl { states: (0..count).map(name).collect(), ..control(section, variable, ControlSort::Group, &id) }
    });
    let morphs = of_kind("Morph").filter(|section| section.get("value").is_none() || section.get("variable").is_some());
    let morphs = morphs.map(|section| {
        let channel = section.get("channel").unwrap_or_else(|| section.rest("Morph"));
        let variable = section.get("variable").map_or_else(
            || format!("${}", Some(slug(channel)).filter(|slug| slug.starts_with("morph_")).unwrap_or_else(|| format!("morph_{}", slug(channel)))),
            str::to_owned,
        );
        control(section, variable, ControlSort::Value, channel)
    });
    let is_open = |section: &&Section| {
        let is_public = section.get("public").is_some_and(|word| ["1", "true", "yes", "on"].contains(&word.to_ascii_lowercase().as_str()));
        is_public && section.get("value").is_none()
    };
    let values = of_kind("Parameter").filter(is_open).filter_map(|section| {
        let variable = section.get("variable")?;
        Some(control(section, variable.to_owned(), ControlSort::Value, variable))
    });
    let animations = of_kind("Animation").map(|section| {
        let id = section.rest("Animation");
        DeclaredControl { default: 1., ..control(section, format!("speed.{id}"), ControlSort::Animation, id) }
    });
    let mut found: Vec<DeclaredControl> = Vec::new();
    for control in groups.chain(morphs).chain(values).chain(animations) {
        if !found.iter().any(|known| known.entry == control.entry) {
            found.push(control);
        }
    }
    found
}

/// The keys in effect.
fn keys_of(sections: &[Section], saved: &SavedState) -> Vec<Hotkey> {
    let saved = mod_section(sections).and_then(|section| saved.get(section.get("id")?));
    let keys = bindings(sections).into_iter().filter_map(|binding| {
        let key = match saved {
            Some(saved) => saved.key(&binding.id, binding.key.as_ref()),
            None => binding.key,
        };
        hotkeys::bound_key(&binding.section, &binding.label, &expression(&key?))
    });
    hotkeys::dedupe_hotkeys(keys.collect())
}

/// The keys of a Mod, by the folder of the manifest that binds them.
pub fn hotkey_groups(folder: &Path, mod_name: &str) -> Vec<HotkeyGroup> {
    keys_with(folder, mod_name, &state::read(&super::root()))
}

fn keys_with(folder: &Path, mod_name: &str, saved: &SavedState) -> Vec<HotkeyGroup> {
    let mut groups: Vec<HotkeyGroup> = Vec::new();
    walk(folder, 0, &mut |place, sections| {
        let found = keys_of(&sections, saved);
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
back=NumPadOne
back_modifier=Shift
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
        let groups = keys_with(folder.path(), "Alf", &SavedState::default());
        let shown: Vec<_> = groups
            .iter()
            .map(|group| {
                let keys = group.hotkeys.iter().map(|key| format!("{}={}", key.description, key.keys.join("+")));
                (group.name.as_str(), keys.collect::<Vec<_>>())
            })
            .collect();
        assert_eq!(shown[0], ("Alf", ["袖子=NumPad1", "袖子=Shift+NumPad1", "发光=Alt+F7", "复位=Ctrl+Shift+[", "Sway=NumPad*"].map(str::to_owned).to_vec()));
        assert_eq!(shown[1].0, "extra");
        assert_eq!((shown[1].1.len(), shown.len()), (1, 2));
        assert!(groups[0].hotkeys.iter().all(|key| key.can_apply));
    }

    #[test]
    fn keys_that_were_changed_in_the_game_take_the_place_of_the_authors() {
        let folder = tempfile::tempdir().unwrap();
        write(folder.path(), "mod.ini", MANIFEST);
        write(folder.path(), "SPF/state.ini", "[State.toggle]\nkey.group:sleeves=F9\nkey.group:none=Ctrl+F8\nkey.Key_Reset=none\n");
        let groups = keys_with(folder.path(), "Alf", &state::read(&folder.path().join("SPF")));
        let shown: Vec<_> = groups[0].hotkeys.iter().map(|key| format!("{}={}", key.description, key.keys.join("+"))).collect();
        assert_eq!(shown, ["袖子=F9", "袖子=Shift+NumPad1", "None=Ctrl+F8", "发光=Alt+F7", "Sway=NumPad*"]);
        let bound = bound(folder.path());
        let ids: Vec<_> = bound[0].bindings.iter().map(|binding| binding.id.as_str()).collect();
        assert_eq!(ids, ["group:sleeves", "group:sleeves:back", "group:none", "KeyGlow", "Key_Reset", "anim:Sway"]);
        assert_eq!((bound[0].mod_id.as_str(), bound[0].name.as_str()), ("Toggle", "Toggle"));
    }

    #[test]
    fn rules_and_attachments_have_keys_too() {
        let folder = tempfile::tempdir().unwrap();
        let text = "[Mod]\nid=a\n[RuleWet]\non=key.press(Ctrl+F7)\n[RuleRain]\non=tick\n[AttachWings]\nkey=PAD_LB+PAD_UP\n";
        write(folder.path(), "mod.ini", text);
        let bound = bound(folder.path());
        let keys = bound[0].bindings.iter().map(|one| format!("{} {} {}", one.id, one.label, one.key.as_ref().unwrap()));
        assert_eq!(keys.collect::<Vec<_>>(), ["rule:RuleWet Wet Ctrl+F7", "attach:Wings Wings PAD_LB+PAD_UP"]);
    }

    #[test]
    fn a_manifest_says_what_it_is_and_what_it_needs() {
        let folder = tempfile::tempdir().unwrap();
        let text = "[Mod]\nid=Coat\nname=Coat\nname.zh=外套\nauthor=A\nversion=1.2\nrequires=Base, Extra\nmin_spf_version=1.0.6\n";
        write(folder.path(), "mod.ini", text);
        let [found] = declared(folder.path()).try_into().unwrap();
        assert_eq!((found.name.as_str(), found.author.as_str(), found.version.as_str()), ("外套", "A", "1.2"));
        assert_eq!((found.requires, found.min_spf_version.as_str()), (vec!["Base".to_owned(), "Extra".into()], "1.0.6"));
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
