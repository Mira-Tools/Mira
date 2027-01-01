//! The in-game keys of a game's Mod loaders, for keyboards without F10, F11 or Insert.
//!
//! 3DMigoto: `d3dx.ini` stays as shipped. A changed key goes into `qaqm/qaqm_hotkeys.ini`, which `d3dx.ini` includes
//! through the manager's includer; 3DMigoto lets an included file override a global section's values, so `d3dx.ini`'s
//! own value is the default and removing the override restores it. What the engine has beyond that, `mira-*.ini` beside
//! `d3dx.ini`, is in the same list (`engine::keys`): none of them may have a key twice. EFF: its keys live in
//! `data/EFF/eff.ini` `[Hotkeys]` and are edited there. SPF: `data/SPF/spf.ini`, where a running game reads them again.

use std::{collections::HashMap, fs, sync::LazyLock};

use regex::Regex;

use super::{
    definitions::{self, AZUR_PROMILIA, ENDFIELD, SILVER_PALACE, WUTHERING_WAVES},
    endfield::{eff_ini, native_settings},
    engine::{
        self, Backend, Engine,
        keys::{self as engine_keys, EngineKey, KeyPart, Running},
        settings::{EngineField, EngineValue},
    },
    environment::{self, LoaderEnvironment},
    pak::spf::{
        self,
        key::SpfKey,
        keys::{self as spf_keys, SpfKeyTarget},
        pipe::KeyChange,
        settings::{SpfField, SpfFile, SpfValue},
    },
    settings,
};
use crate::{
    overlay::{hotkey_expression, keypress},
    persist::layout,
    prelude::*,
    runtime::data_paths,
};

/// Whose keys: those of `d3dx.ini`, EFF's or SPF's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HotkeyLoader {
    Xxmi,
    Eff,
    Spf,
}

/// A key and the modifiers held with it. `key` is a `KeyboardEvent.code`: `KeyR`, `F10`, `Numpad0`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Chord {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    #[serde(rename = "code")]
    pub key: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HotkeyGroup {
    #[default]
    Common,
    /// These five are the engine's.
    Mods,
    Picture,
    Camera,
    Motion,
    Stage,
    Debug,
}

impl From<KeyPart> for HotkeyGroup {
    fn from(part: KeyPart) -> Self {
        match part {
            KeyPart::Mods => Self::Mods,
            KeyPart::Picture => Self::Picture,
            KeyPart::Camera => Self::Camera,
            KeyPart::Motion => Self::Motion,
            KeyPart::Stage => Self::Stage,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HotkeyRow {
    pub id: String,
    /// The name of a key only the file names; the others are `settings.hotkeys.rows.<id>`.
    pub name: Option<String>,
    pub group: HotkeyGroup,
    pub value: String,
    pub default_value: String,
    pub customized: bool,
    /// False for a hunting key while hunting is off.
    pub active: bool,
    /// Why it does nothing now, where it is not for hunting.
    pub idle: Option<String>,
    /// A button of the mouse can have it, which the recorder does not take.
    pub takes_mouse: bool,
    /// It can be without a key.
    pub clearable: bool,
    /// It is pressed with Ctrl, Alt or Shift as well.
    pub takes_modifiers: bool,
    /// Who has the key in the running game instead.
    pub taken_by: Option<String>,
    /// Keys of Mods in the running game that answer as well.
    pub shared_with: Vec<String>,
}

/// What the engine has beside rows: the switch that leaves Mods without keys, and keys of the player's own.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EngineKeys {
    pub menu_only: bool,
    /// Why `mira-options.ini` cannot be changed.
    pub protected: Option<String>,
    /// The game has a change at once, or with its next start when it does not run.
    pub applies: bool,
    /// The game does not hear the keys of the camera while that flies.
    pub flies_alone: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoaderHotkeys {
    pub loader: HotkeyLoader,
    pub available: bool,
    pub file: PathBuf,
    /// The file the manager writes changes of `d3dx.ini`'s keys to.
    pub overrides: Option<PathBuf>,
    pub hunting: bool,
    pub rows: Vec<HotkeyRow>,
    /// Only for the importers, with a build that has its own keys.
    pub engine: Option<EngineKeys>,
    /// What to say of a change, where that is not the usual.
    pub note: Option<String>,
}

fn failure(key: &str) -> Error {
    Error::msg(t!(format!("backend.hotkeys.{key}")))
}

/// What a key is called in each place.
struct Key {
    /// `KeyboardEvent.code`.
    code: String,
    label: String,
    eff: String,
    /// 3DMigoto takes letters and digits bare: `VK_A` does not parse.
    migoto: String,
}

static KEYS: LazyLock<Vec<Key>> = LazyLock::new(|| {
    let key = |code: &str, label: &str, eff: &str, migoto: &str| Key {
        code: code.into(),
        label: label.into(),
        eff: eff.into(),
        migoto: migoto.into(),
    };
    let mut keys: Vec<Key> =
        (1..=24).map(|number| format!("F{number}")).map(|name| key(&name, &name, &name, &format!("VK_{name}"))).collect();
    keys.extend(('A'..='Z').map(String::from).map(|letter| key(&format!("Key{letter}"), &letter, &letter, &letter)));
    keys.extend(('0'..='9').map(String::from).map(|digit| key(&format!("Digit{digit}"), &digit, &digit, &digit)));
    keys.extend(('0'..='9').map(|digit| {
        key(&format!("Numpad{digit}"), &format!("Num {digit}"), &format!("NUMPAD{digit}"), &format!("VK_NUMPAD{digit}"))
    }));
    keys.extend(
        [
            ("NumpadAdd", "Num +", "NUMPADPLUS", "VK_ADD"),
            ("NumpadSubtract", "Num -", "NUMPADMINUS", "VK_SUBTRACT"),
            ("NumpadMultiply", "Num *", "NUMPADMULTIPLY", "VK_MULTIPLY"),
            ("NumpadDivide", "Num /", "NUMPADDIVIDE", "VK_DIVIDE"),
            ("NumpadDecimal", "Num .", "NUMPADDECIMAL", "VK_DECIMAL"),
            ("Insert", "Insert", "INSERT", "VK_INSERT"),
            ("Delete", "Delete", "DELETE", "VK_DELETE"),
            ("Home", "Home", "HOME", "VK_HOME"),
            ("End", "End", "END", "VK_END"),
            ("PageUp", "Page Up", "PAGEUP", "VK_PRIOR"),
            ("PageDown", "Page Down", "PAGEDOWN", "VK_NEXT"),
            ("ArrowUp", "↑", "UP", "VK_UP"),
            ("ArrowDown", "↓", "DOWN", "VK_DOWN"),
            ("ArrowLeft", "←", "LEFT", "VK_LEFT"),
            ("ArrowRight", "→", "RIGHT", "VK_RIGHT"),
            ("Space", "Space", "SPACE", "VK_SPACE"),
            ("Enter", "Enter", "ENTER", "VK_RETURN"),
            ("Backspace", "Backspace", "BACKSPACE", "VK_BACK"),
            ("Semicolon", ";", "SEMICOLON", "VK_OEM_1"),
            ("Equal", "=", "EQUAL", "VK_OEM_PLUS"),
            ("Comma", ",", "COMMA", "VK_OEM_COMMA"),
            ("Minus", "-", "MINUS", "VK_OEM_MINUS"),
            ("Period", ".", "PERIOD", "VK_OEM_PERIOD"),
            ("Slash", "/", "/", "VK_OEM_2"),
            ("Backquote", "`", "TILDE", "VK_OEM_3"),
            ("BracketLeft", "[", "LEFTBRACKET", "VK_OEM_4"),
            ("Backslash", "\\", "BACKSLASH", "VK_OEM_5"),
            ("BracketRight", "]", "RIGHTBRACKET", "VK_OEM_6"),
            ("Quote", "'", "QUOTE", "VK_OEM_7"),
            // Buttons of the mouse have names in the player's language. No recorder takes them, and EFF has none.
            ("MouseMiddle", "", "", "VK_MBUTTON"),
            ("MouseX1", "", "", "VK_XBUTTON1"),
            ("MouseX2", "", "", "VK_XBUTTON2"),
        ]
        .map(|(code, label, eff, migoto)| key(code, label, eff, migoto)),
    );
    keys
});

fn find_key(matches: impl Fn(&Key) -> bool) -> Option<&'static Key> {
    KEYS.iter().find(|key| matches(key))
}

/// A binding of 3DMigoto as the recorder shows it.
pub(crate) fn label_of(text: &str) -> String {
    migoto_label(text)
}

impl Chord {
    /// Fails for a key the loaders do not know.
    fn known(&self) -> Result<&'static Key> {
        find_key(|key| key.code == self.key).ok_or_else(|| failure("unsupportedKey"))
    }

    fn modifiers(&self) -> [bool; 3] {
        [self.ctrl, self.alt, self.shift]
    }

    /// `Ctrl + F10`.
    fn label(&self) -> String {
        let key = self.known().map(|key| key.label.as_str()).unwrap_or(&self.key);
        let held = [(self.ctrl, "Ctrl"), (self.alt, "Alt"), (self.shift, "Shift")].into_iter().filter(|item| item.0);
        held.map(|item| item.1).chain([key]).collect::<Vec<_>>().join(" + ")
    }

    /// `Ctrl+Shift+R`, as EFF writes it.
    fn eff_text(&self) -> Result<String> {
        let held = [(self.ctrl, "Ctrl"), (self.shift, "Shift"), (self.alt, "Alt")].into_iter().filter(|item| item.0);
        let key = Some(self.known()?.eff.as_str()).filter(|key| !key.is_empty()).ok_or_else(|| failure("unsupportedKey"))?;
        Ok(held.map(|item| item.1).chain([key]).collect::<Vec<_>>().join("+"))
    }

    fn from_eff(text: &str) -> Option<Self> {
        let mut chord = Self::default();
        for part in text.split('+') {
            let name = part.trim().to_uppercase();
            let modifier = match name.as_str() {
                "CTRL" | "CONTROL" => &mut chord.ctrl,
                "ALT" => &mut chord.alt,
                "SHIFT" => &mut chord.shift,
                name => {
                    let name = match name {
                        "SLASH" => "/",
                        "GRAVE" => "TILDE",
                        name => name,
                    };
                    if name.is_empty() || !chord.key.is_empty() {
                        return None;
                    }
                    chord.key = find_key(|key| key.eff.eq_ignore_ascii_case(name))?.code.clone();
                    continue;
                }
            };
            if std::mem::replace(modifier, true) {
                return None;
            }
        }
        (!chord.key.is_empty()).then_some(chord)
    }

    /// Modifiers not held are excluded explicitly, so Ctrl+F10 and F10 stay two different bindings.
    fn migoto_text(&self) -> Result<String> {
        let key = &self.known()?.migoto;
        if self.modifiers() == [false; 3] {
            return Ok(format!("no_modifiers {key}"));
        }
        let word = |held: bool, name: &str| if held { name.to_owned() } else { format!("no_{name}") };
        Ok(format!("{} {} {} {key}", word(self.ctrl, "ctrl"), word(self.alt, "alt"), word(self.shift, "shift")))
    }

    /// As the engine's own files have it: `ctrl VK_F7`. Modifiers that are not named have to be up there already.
    pub(crate) fn engine_text(&self) -> Result<String> {
        let held = [(self.ctrl, "ctrl"), (self.alt, "alt"), (self.shift, "shift")].into_iter().filter(|item| item.0);
        Ok(held.map(|item| item.1).chain([self.known()?.migoto.as_str()]).collect::<Vec<_>>().join(" "))
    }

    /// The chord a binding fires on, nothing when it is more than one key and modifiers. Its text stands for itself
    /// then.
    fn from_migoto(text: &str) -> Option<Self> {
        let mut chord = Self::default();
        for word in positive_words(text) {
            match bare(word).as_str() {
                "CTRL" | "CONTROL" => chord.ctrl = true,
                "ALT" | "MENU" => chord.alt = true,
                "SHIFT" => chord.shift = true,
                _ if !chord.key.is_empty() => return None,
                name => chord.key = find_key(|key| bare(&key.migoto) == name)?.code.clone(),
            }
        }
        (!chord.key.is_empty()).then_some(chord)
    }
}

fn bare(word: &str) -> String {
    let word = word.to_uppercase();
    word.strip_prefix("VK_").map(str::to_owned).unwrap_or(word)
}

/// The keys a binding holds down, without those it wants released.
fn positive_words(text: &str) -> impl Iterator<Item = &str> {
    text.split_whitespace().filter(|word| !word.get(..3).is_some_and(|start| start.eq_ignore_ascii_case("no_")))
}

/// A binding in the labels the recorder uses.
fn migoto_label(text: &str) -> String {
    let label = |word: &str| match bare(word).as_str() {
        "CTRL" | "CONTROL" => "Ctrl".to_owned(),
        "ALT" | "MENU" => "Alt".to_owned(),
        "SHIFT" => "Shift".to_owned(),
        name => match find_key(|key| bare(&key.migoto) == name) {
            Some(key) if !key.label.is_empty() => key.label.clone(),
            _ => {
                let label = hotkey_expression::parse(word).display_label;
                if label.is_empty() { word.to_owned() } else { label }
            }
        },
    };
    positive_words(text).map(label).collect::<Vec<_>>().join(" + ")
}

/// The values of an ini file by `section/key` in lower case, as 3DMigoto reads one file: the first section of a name
/// and the first value of a key win. In the order of the file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Ini(Vec<(String, String)>);

impl Ini {
    fn read(file: &Path) -> Self {
        let text = fs::read(file).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).unwrap_or_default();
        let mut ini = Self::default();
        let mut sections: HashMap<String, ()> = HashMap::new();
        let mut current: Option<String> = None;
        for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
            if line.is_empty() || line.starts_with(';') {
                continue;
            }
            if let Some(name) = line.strip_prefix('[').and_then(|line| line.strip_suffix(']')).filter(|name| !name.is_empty()) {
                let name = name.trim().to_lowercase();
                current = sections.insert(name.clone(), ()).is_none().then_some(name);
                continue;
            }
            let (Some(section), Some((key, value))) = (&current, line.split_once('=')) else { continue };
            let key = format!("{section}/{}", key.trim().to_lowercase());
            if ini.get(&key).is_none() {
                ini.0.push((key, value.trim().to_owned()));
            }
        }
        ini
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.0.iter().find(|entry| entry.0 == key).map(|entry| entry.1.as_str())
    }

    fn set(&mut self, key: &str, value: String) {
        match self.0.iter_mut().find(|entry| entry.0 == key) {
            Some(entry) => entry.1 = value,
            None => self.0.push((key.into(), value)),
        }
    }

    fn remove(&mut self, key: &str) {
        self.0.retain(|entry| entry.0 != key);
    }
}

/// A key of `d3dx.ini`. A `hunting` one is only registered while `[Hunting] hunting` is not 0.
struct MigotoRow {
    id: String,
    named: bool,
    keys: Vec<String>,
    hunting: bool,
    group: HotkeyGroup,
}

const SHOW_ORIGINAL: &str = "showOriginal";

fn migoto_rows() -> Vec<MigotoRow> {
    let row = |id: &str, keys: &[&str], hunting, group| MigotoRow {
        id: id.into(),
        named: false,
        keys: keys.iter().map(|key| key.to_string()).collect(),
        hunting,
        group,
    };
    use HotkeyGroup::{Common, Debug};
    vec![
        row("reload", &["hunting/reload_config", "hunting/reload_fixes"], false, Common),
        row("wipe", &["hunting/wipe_user_config"], false, Common),
        row("input", &["input/toggle_input"], false, Common),
        row(SHOW_ORIGINAL, &["hunting/show_original"], true, Common),
        row("toggleHunting", &["hunting/toggle_hunting"], true, Debug),
        row("analyseFrame", &["hunting/analyse_frame"], true, Debug),
        row("monitorPerformance", &["hunting/monitor_performance"], false, Debug),
        row("freezePerformance", &["hunting/freeze_performance_monitor"], false, Debug),
    ]
}

/// The hunting keys of Mod authors, listed under their names in the file when `d3dx.ini` binds them.
fn hunting_keys() -> Vec<String> {
    const TARGETS: [&str; 9] = [
        "pixelshader",
        "vertexshader",
        "computeshader",
        "geometryshader",
        "domainshader",
        "hullshader",
        "indexbuffer",
        "vertexbuffer",
        "rendertarget",
    ];
    let mut keys = vec!["next_marking_mode".to_owned()];
    keys.extend(TARGETS.iter().flat_map(|target| ["previous", "next", "mark"].map(|word| format!("{word}_{target}"))));
    let rest = ["previous_vertexbuffer_slot", "next_vertexbuffer_slot", "done_hunting", "kill_deferred"];
    keys.extend(rest.map(str::to_owned));
    keys.extend((1..=4).flat_map(|number| [format!("tune{number}_up"), format!("tune{number}_down")]));
    keys
}

/// The files of a 3DMigoto loader's keys.
struct MigotoFiles {
    environment: LoaderEnvironment,
    overrides: PathBuf,
    includer: PathBuf,
    /// The engine in that folder.
    engine: Option<Engine>,
}

/// Two bindings that fire on the same keys.
fn is_same(left: &str, right: &str) -> bool {
    match (Chord::from_migoto(left), Chord::from_migoto(right)) {
        (Some(left), Some(right)) => left == right,
        (None, None) => left.eq_ignore_ascii_case(right),
        _ => false,
    }
}

/// Games with a `d3dx.ini`: those with an importer, and Azur Promilia with APMI.
fn has_d3dx(game_id: &str) -> bool {
    definitions::importer(game_id).is_some() || game_id == AZUR_PROMILIA
}

fn migoto_files(game_id: &str) -> Result<Option<MigotoFiles>> {
    ensure!(has_d3dx(game_id), failure("unknownLoader"));
    Ok(environment::importer_environment(game_id).map(|environment| MigotoFiles::new(environment, Engine::of(game_id))))
}

struct State {
    id: String,
    name: Option<String>,
    group: HotkeyGroup,
    keys: Vec<String>,
    active: bool,
    text: String,
    default: String,
    customized: bool,
    /// Set for a key that is not in `d3dx.ini`.
    own: Option<engine_keys::OwnKey>,
    /// The add-on for Direct3D 12 takes a key alone.
    plain: bool,
}

struct MigotoState {
    base: Ini,
    overrides: Ini,
    hunting: bool,
    rows: Vec<State>,
}

impl MigotoFiles {
    fn new(environment: LoaderEnvironment, engine: Option<Engine>) -> Self {
        Self {
            engine,
            overrides: layout::bridge_file(&environment.root, layout::HOTKEYS_FILE),
            includer: layout::bridge_file(&environment.root, layout::INCLUDER_FILE),
            environment,
        }
    }

    fn state(&self) -> MigotoState {
        let (base, overrides) = (Ini::read(&self.environment.d3dx), Ini::read(&self.overrides));
        // Text that is no number counts as on, as it does for 3DMigoto's reader of booleans.
        let hunting = base.get("hunting/hunting").is_some_and(|value| !value.is_empty() && value.parse() != Ok(0.));
        let bound = |key: &str| base.get(key).is_some() || overrides.get(key).is_some();
        let extra = hunting_keys().into_iter().map(|key| (format!("hunting/{key}"), key)).filter(|(key, _)| bound(key));
        let extra = extra.map(|(key, id)| MigotoRow { id, named: true, keys: vec![key], hunting: true, group: HotkeyGroup::Debug });
        // The add-on shows the game without Mods by itself, whether or not hunting is on.
        let is_dx12 = self.engine.as_ref().is_some_and(|engine| engine.backend == Backend::Dx12);
        let rows = migoto_rows().into_iter().chain(extra).map(|row| {
            let default = base.get(&row.keys[0]).unwrap_or_default().to_owned();
            let text = overrides.get(&row.keys[0]).map_or_else(|| default.clone(), str::to_owned);
            let plain = is_dx12 && row.id == SHOW_ORIGINAL;
            let is_plain = Chord::from_migoto(&text).is_some_and(|chord| chord.modifiers() == [false; 3]);
            State {
                plain,
                name: row.named.then(|| row.id.clone()),
                id: row.id,
                group: row.group,
                active: if plain { is_plain } else { !row.hunting || hunting },
                text,
                default,
                customized: row.keys.iter().any(|key| overrides.get(key).is_some()),
                keys: row.keys,
                own: None,
            }
        });
        let own = self.engine.iter().flat_map(|engine| engine_keys::own(engine, engine.game_id == WUTHERING_WAVES));
        let own = own.map(|own| State {
            id: own.key.id(),
            name: Some(own.label.clone()),
            group: own.part.into(),
            keys: Vec::new(),
            active: own.idle.is_none(),
            text: own.text.clone(),
            default: own.default.to_owned(),
            customized: !is_same(&own.text, own.default),
            plain: !own.takes_modifiers,
            own: Some(own),
        });
        let rows = rows.chain(own);
        MigotoState { rows: rows.collect(), base, overrides, hunting }
    }

    fn write(&self, overrides: &Ini) -> Result<()> {
        layout::ensure_bridge_dir(&self.environment.root)?;
        let existing = fs::read_to_string(&self.includer).ok();
        let includer = existing.as_deref().unwrap_or_default();
        let includer = if overrides.0.is_empty() {
            if self.overrides.exists() {
                fs::remove_file(&self.overrides)?;
            }
            layout::remove_include_entry(includer, layout::HOTKEYS_SECTION)
        } else {
            let mut lines = vec![
                "; These bindings override d3dx.ini. Edit them in Mira.".to_owned(),
            ];
            for (section, title) in [("hunting/", "Hunting"), ("input/", "Input")] {
                let own = overrides.0.iter().filter_map(|(key, value)| Some((key.strip_prefix(section)?, value)));
                let entries: Vec<String> = own.map(|(key, value)| format!("{key} = {value}")).collect();
                if !entries.is_empty() {
                    lines.extend([String::new(), format!("[{title}]")]);
                    lines.extend(entries);
                }
            }
            fs::write(&self.overrides, lines.join("\n") + "\n")?;
            layout::ensure_include_entry(includer, layout::HOTKEYS_SECTION, layout::HOTKEYS_FILE)
        };
        if existing.is_some() || !overrides.0.is_empty() {
            layout::write_file_if_changed(&self.includer, &includer)?;
        }
        Ok(())
    }

    /// Whether `d3dx.ini` reaches the overrides, through the includer the launch bridge adds.
    fn is_included(&self) -> bool {
        static INCLUDE: LazyLock<Regex> = LazyLock::new(|| {
            let (folder, file) = (regex::escape(layout::BRIDGE_DIR), regex::escape(layout::INCLUDER_FILE));
            Regex::new(&format!(r"(?im)^\s*include\s*=\s*{folder}[/\\]{file}\s*$")).expect("a valid expression")
        });
        let text = fs::read(&self.environment.d3dx).unwrap_or_default();
        INCLUDE.is_match(&String::from_utf8_lossy(&text))
    }

    /// The answer is what to say of it, where that is not the usual.
    fn set(&self, id: &str, chord: Option<&Chord>) -> Result<Option<String>> {
        let MigotoState { base, mut overrides, rows, .. } = self.state();
        let row = rows.iter().find(|row| row.id == id).ok_or_else(|| failure("unknownKey"))?;
        // Going back to the standard key can meet another one as well.
        let standard = || Chord::from_migoto(&row.default).filter(|_| row.own.is_some());
        let wanted = chord.cloned().or_else(standard);
        // The engine refuses a file that has a key twice, whether or not it listens to it now.
        let is_of_stage = |row: &State| matches!(row.group, HotkeyGroup::Motion | HotkeyGroup::Stage);
        let meets = |other: &&State| other.id != id && (other.active || is_of_stage(row) && is_of_stage(other));
        for other in rows.iter().filter(meets) {
            if wanted.is_some() && Chord::from_migoto(&other.text) == wanted {
                let name = other.name.clone().unwrap_or_else(|| t!(format!("settings.hotkeys.rows.{}", other.id)));
                bail!(t!("backend.hotkeys.conflict", name = name));
            }
        }
        ensure!(!row.plain || chord.is_none_or(|chord| chord.modifiers() == [false; 3]), failure("plainKey"));
        if let Some(own) = &row.own {
            let text = chord.map(Chord::engine_text).transpose()?;
            let text = text.or_else(|| Some(row.default.clone()).filter(|text| !text.is_empty()));
            return self.save_own(own.key, text);
        }
        let text = chord.map(Chord::migoto_text).transpose()?;
        for key in &row.keys {
            match &text {
                Some(text) if Chord::from_migoto(base.get(key).unwrap_or_default()).as_ref() != chord => {
                    overrides.set(key, text.clone());
                }
                _ => overrides.remove(key),
            }
        }
        self.write(&overrides)?;
        Ok(self.hand_over())
    }

    /// Has the running game take over a key of `d3dx.ini`. Nothing where the player has to.
    fn hand_over(&self) -> Option<String> {
        let engine = self.engine.as_ref().filter(|engine| engine.support().control)?;
        let control = engine.control();
        if !control.is_running() {
            return Some(t!("desktop.engine.saved"));
        }
        if !self.is_included() || control.status().is_err() {
            return None;
        }
        let applied = engine::reload(engine);
        Some(applied.note.unwrap_or_else(|| t!("desktop.engine.applied")))
    }

    /// Takes a key of the engine's own away. Those of `d3dx.ini` always have one.
    fn clear(&self, id: &str) -> Result<Option<String>> {
        let own = self.state().rows.into_iter().find(|row| row.id == id).and_then(|row| row.own);
        self.save_own(own.ok_or_else(|| failure("unknownKey"))?.key, None)
    }

    /// The answer says how the change reached a running game.
    fn save_own(&self, key: EngineKey, text: Option<String>) -> Result<Option<String>> {
        let game_id = self.engine.as_ref().map(|engine| engine.game_id.as_str()).unwrap_or_default();
        let applied = engine_keys::set(game_id, key, text)?;
        Ok(Some(applied.note.unwrap_or_else(|| {
            t!(if applied.applied { "desktop.engine.applied" } else { "desktop.engine.saved" })
        })))
    }

    fn status(&self) -> LoaderHotkeys {
        let state = self.state();
        let live = self.engine.as_ref().and_then(engine_keys::in_game);
        let others = |row: &State| match &live {
            Some(live) if row.active && !row.text.is_empty() => meetings(row, live),
            _ => Default::default(),
        };
        let options = self.engine.as_ref().map(engine::settings::read);
        let support = self.engine.as_ref().map(Engine::support).unwrap_or_default();
        let engine = options.filter(|_| support.control).map(|options| EngineKeys {
            menu_only: options.is_on(EngineField::MenuOnly),
            protected: options.protected(EngineField::MenuOnly).map(str::to_owned),
            applies: options.is_on(EngineField::ControlPipe),
            flies_alone: self.engine.as_ref().is_some_and(engine::camera::takes_input),
        });
        let row = |row: State| {
            let (taken_by, shared_with) = others(&row);
            let idle = row.own.as_ref().and_then(|own| own.idle).map(|idle| t!(format!("desktop.engine.keys.idle.{}", idle.name())));
            let idle = idle.or_else(|| (row.plain && row.own.is_none() && !row.active).then(|| t!("desktop.engine.keys.idle.plainOnly")));
            HotkeyRow {
                value: migoto_label(&row.text),
                default_value: migoto_label(&row.default),
                group: row.group,
                customized: row.customized,
                active: row.active,
                idle,
                takes_mouse: row.own.as_ref().is_some_and(|own| own.key == EngineKey::Setting(EngineField::DragKey)),
                clearable: row.own.is_some(),
                takes_modifiers: !row.plain,
                taken_by,
                shared_with,
                id: row.id,
                name: row.name,
            }
        };
        LoaderHotkeys {
            engine,
            note: None,
            loader: HotkeyLoader::Xxmi,
            available: true,
            file: self.environment.d3dx.clone(),
            overrides: Some(self.overrides.clone()),
            hunting: state.hunting,
            rows: state.rows.into_iter().map(row).collect(),
        }
    }
}

/// Who has the key of a row in the running game instead of it, and which keys of Mods answer beside it.
fn meetings(row: &State, live: &Running) -> (Option<String>, Vec<String>) {
    const MOST: usize = 3;
    let reported = match row.id.as_str() {
        "mira:mods_key" => "framework:mods_key",
        "reload" => "framework:reload",
        "analyseFrame" => "framework:capture",
        _ => "",
    };
    if let Some((_, winner)) = live.taken.iter().find(|(id, _)| id == reported) {
        return (Some(winner.clone()), Vec::new());
    }
    let same = live.keys.iter().filter(|key| key.chords.iter().any(|chord| is_same(chord, &row.text)));
    let mut names: Vec<String> = same.map(|key| key.title.clone()).collect();
    names.dedup();
    names.truncate(MOST);
    (None, names)
}

const EFF_DEFAULTS: [(&str, &str); 3] = [("reload", "F10"), ("gui", "INSERT"), ("toggle_mods", "F11")];

struct EffRow {
    id: &'static str,
    text: String,
    default: &'static str,
}

fn eff_file() -> PathBuf {
    data_paths::loader_data_root("EFF").join("eff.ini")
}

fn eff_available(file: &Path) -> bool {
    file.exists() || file.with_file_name("eff.dll").exists()
}

fn read_eff(file: &Path) -> String {
    fs::read(file).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).unwrap_or_default()
}

fn eff_rows(text: &str) -> Vec<EffRow> {
    let mut values: HashMap<String, &str> = HashMap::new();
    let mut in_section = false;
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if line.is_empty() || line.starts_with([';', '#']) {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|line| line.strip_suffix(']')) {
            in_section = name.trim().eq_ignore_ascii_case("hotkeys");
        } else if let Some((key, value)) = line.split_once('=').filter(|_| in_section) {
            values.entry(key.trim().to_lowercase()).or_insert(value.trim());
        }
    }
    let text = |id: &str, default: &str| values.get(id).copied().unwrap_or(default).to_owned();
    EFF_DEFAULTS.map(|(id, default)| EffRow { id, text: text(id, default), default }).into()
}

fn eff_status(file: &Path) -> LoaderHotkeys {
    let available = eff_available(file);
    let row = |row: EffRow| {
        let (chord, standard) = (Chord::from_eff(&row.text), Chord::from_eff(row.default));
        HotkeyRow {
            id: row.id.into(),
            name: None,
            group: HotkeyGroup::Common,
            customized: chord.is_none() || chord != standard,
            value: chord.map_or(row.text, |chord| chord.label()),
            default_value: standard.map(|chord| chord.label()).unwrap_or_default(),
            active: true,
            takes_modifiers: true,
            ..Default::default()
        }
    };
    LoaderHotkeys {
        loader: HotkeyLoader::Eff,
        available,
        file: file.to_path_buf(),
        overrides: None,
        hunting: false,
        rows: if available { eff_rows(&read_eff(file)).into_iter().map(row).collect() } else { Vec::new() },
        engine: None,
        note: None,
    }
}

fn set_eff(file: &Path, id: &str, chord: Option<&Chord>) -> Result<()> {
    ensure!(eff_available(file), failure("effMissing"));
    let text = read_eff(file);
    let rows = eff_rows(&text);
    let row = rows.iter().find(|row| row.id == id).ok_or_else(|| failure("unknownKey"))?;
    let chord = chord.cloned().or_else(|| Chord::from_eff(row.default)).ok_or_else(|| failure("unsupportedKey"))?;
    // EFF tells its global keys apart by the key alone, whatever the modifiers.
    let same_key = |other: &&EffRow| other.id != id && Chord::from_eff(&other.text).is_some_and(|own| own.key == chord.key);
    if let Some(other) = rows.iter().find(same_key) {
        bail!(t!("backend.hotkeys.effConflict", name = t!(format!("settings.hotkeys.rows.{}", other.id))));
    }
    fs::write(file, eff_ini::write_eff_value(&text, id, &chord.eff_text()?))?;
    Ok(())
}

fn spf_status(root: &Path) -> LoaderHotkeys {
    let settings = spf::settings::read(root);
    let row = |field: SpfField| {
        let (key, standard) = (settings.key(field), field.default_value());
        let label = |key: Option<&SpfKey>| key.map(SpfKey::label).unwrap_or_default();
        HotkeyRow {
            id: field.key().into(),
            name: Some(spf_keys::setting_label(field)),
            group: HotkeyGroup::Common,
            value: label(key.as_ref()),
            customized: SpfValue::Key(key.clone()) != standard,
            default_value: if let SpfValue::Key(standard) = &standard { label(standard.as_ref()) } else { String::new() },
            active: true,
            takes_modifiers: true,
            ..Default::default()
        }
    };
    LoaderHotkeys {
        loader: HotkeyLoader::Spf,
        available: true,
        file: root.join(SpfFile::Main.name()),
        overrides: None,
        hunting: false,
        rows: spf_keys::FRAMEWORK.map(row).into(),
        engine: None,
        note: None,
    }
}

fn set_spf(root: &Path, id: &str, chord: Option<&Chord>) -> Result<()> {
    let field = spf_keys::FRAMEWORK.into_iter().find(|field| field.key() == id).ok_or_else(|| failure("unknownKey"))?;
    let change = match chord {
        Some(chord) => KeyChange::Set(SpfKey::from_chord(chord).ok_or_else(|| failure("unsupportedKey"))?),
        None => KeyChange::Default,
    };
    spf_keys::change(root, &spf::control(), &SpfKeyTarget::Setting(field), &change).map(drop)
}

pub fn status(game_id: &str, loader: HotkeyLoader) -> Result<LoaderHotkeys> {
    match loader {
        HotkeyLoader::Spf => {
            ensure!(game_id == SILVER_PALACE, failure("unknownLoader"));
            Ok(spf_status(&spf::root()))
        }
        HotkeyLoader::Eff => {
            ensure!(game_id == ENDFIELD, failure("unknownLoader"));
            Ok(eff_status(&eff_file()))
        }
        HotkeyLoader::Xxmi => Ok(match migoto_files(game_id)? {
            Some(files) => files.status(),
            None => LoaderHotkeys {
                loader,
                available: false,
                file: PathBuf::new(),
                overrides: None,
                hunting: false,
                rows: Vec::new(),
                engine: None,
                note: None,
            },
        }),
    }
}

/// Binds a key, or restores the loader's own one.
pub fn set(game_id: &str, loader: HotkeyLoader, id: &str, chord: Option<&Chord>) -> Result<LoaderHotkeys> {
    let mut note = None;
    match loader {
        HotkeyLoader::Spf => {
            ensure!(game_id == SILVER_PALACE, failure("unknownLoader"));
            set_spf(&spf::root(), id, chord)?;
        }
        HotkeyLoader::Eff => {
            ensure!(game_id == ENDFIELD, failure("unknownLoader"));
            set_eff(&eff_file(), id, chord)?;
        }
        HotkeyLoader::Xxmi => {
            let files = migoto_files(game_id)?.ok_or_else(|| failure("xxmiMissing"))?;
            note = files.set(id, chord)?;
            // The next launch adds the include for a game that is not active.
            if !files.is_included() && game_id == settings::active_game_id() {
                keypress::ensure_bridge_for_active_game()?;
            }
        }
    }
    Ok(LoaderHotkeys { note, ..status(game_id, loader)? })
}

/// Leaves a key of an importer's engine without one.
pub fn clear(game_id: &str, id: &str) -> Result<LoaderHotkeys> {
    let files = migoto_files(game_id)?.ok_or_else(|| failure("xxmiMissing"))?;
    let note = files.clear(id)?;
    Ok(LoaderHotkeys { note, ..files.status() })
}

/// Whether Mods answer only to menus and the in-game window.
pub fn set_menu_only(game_id: &str, on: bool) -> Result<LoaderHotkeys> {
    let saved = engine::set(game_id, &[(EngineField::MenuOnly, Some(EngineValue::Switch(on)))])?.applied;
    let said = || t!(if saved.applied { "desktop.engine.applied" } else { "desktop.engine.saved" });
    let note = Some(saved.note.clone().unwrap_or_else(said));
    Ok(LoaderHotkeys { note, ..status(game_id, HotkeyLoader::Xxmi)? })
}

/// The keys that reload the game's Mods in 3DMigoto's words, when they are not plain F10, which is pressed by default.
/// `loaded_key` is the key a running EFMR reports. Fails when EFMR's options cannot be read or its key not be pressed.
pub fn custom_reload_keys(game_id: &str, loaded_key: Option<&str>) -> Result<Option<String>> {
    let primary = settings::primary_loader(game_id);
    if let Some(loader) = primary.filter(|loader| loader.id == "efmr") {
        let root = data_paths::loader_data_root(loader.data_root.unwrap_or("EFMR"));
        let saved = native_settings::saved_shortcuts(&root);
        let key = loaded_key.or_else(|| saved.shortcut(super::endfield::efmr_shortcuts::Shortcut::ReloadKey));
        return match key {
            None => Err(Error::msg(t!("backend.efmr.optionsProtected"))),
            Some("numpad_enter") => Err(Error::msg(t!("settings.efmrKeys.manualEnter"))),
            Some("f10") => Ok(None),
            Some(key) => Ok(Some(format!("no_modifiers {}", native_settings::helper_token(key)))),
        };
    }
    // These are d3dx.ini's keys, which only 3DMigoto reads.
    if !has_d3dx(game_id) || primary.is_some_and(|loader| loader.data_root.is_some()) {
        return Ok(None);
    }
    let files = environment::importer_environment(game_id).map(|environment| MigotoFiles::new(environment, None));
    let text = files.and_then(|files| files.state().rows.into_iter().find(|row| row.id == "reload")).map(|row| row.text);
    let plain = Chord { key: "F10".into(), ..Default::default() };
    Ok(text.filter(|text| !text.is_empty() && Chord::from_migoto(text).as_ref() != Some(&plain)))
}

/// The keys that reload EFF's Mods, in 3DMigoto's words.
pub fn companion_reload_keys() -> Option<String> {
    let rows = eff_rows(&read_eff(&eff_file()));
    Chord::from_eff(&rows.iter().find(|row| row.id == "reload")?.text)?.migoto_text().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::test_files::write;

    fn chord(code: &str, held: &str) -> Chord {
        Chord {
            ctrl: held.contains('c'),
            alt: held.contains('a'),
            shift: held.contains('s'),
            key: code.into(),
        }
    }

    fn row<'a>(state: &'a LoaderHotkeys, id: &str) -> Option<&'a HotkeyRow> {
        state.rows.iter().find(|row| row.id == id)
    }

    #[test]
    fn keys_convert_between_a_keydown_effs_names_and_3dmigotos_expressions() {
        let keys = chord("KeyR", "cs");
        assert_eq!(keys.eff_text().unwrap(), "Ctrl+Shift+R");
        assert_eq!(keys.migoto_text().unwrap(), "ctrl no_alt shift R", "3DMigoto only parses letters bare");
        assert_eq!(Chord::from_eff("ctrl+shift+r").as_ref(), Some(&keys));
        assert_eq!(Chord::from_migoto("ctrl no_alt shift R"), Some(keys));
        assert_eq!(chord("PageUp", "").migoto_text().unwrap(), "no_modifiers VK_PRIOR");
        assert_eq!(migoto_label("no_modifiers NO_VK_DECIMAL VK_NUMPAD0"), "Num 0");
        assert_eq!(migoto_label("ctrl no_shift no_alt VK_F11"), "Ctrl + F11");
        assert!(chord("MetaLeft", "").migoto_text().is_err());
        assert_eq!(Chord::from_eff("F10+F11"), None);
    }

    #[test]
    fn keys_of_d3dx_are_overridden_beside_it_and_restored_by_removing_the_override() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let text = "[Include]\ninclude = qaqm\\qaqm_includer.ini\n\n[Hunting]\nhunting = 0\nreload_fixes = no_modifiers VK_F10\nreload_config = no_modifiers VK_F10\nwipe_user_config = ctrl alt no_shift VK_F10\nshow_original = ctrl no_shift no_alt VK_F11\nnext_pixelshader = no_modifiers NO_VK_DECIMAL VK_NUMPAD2\n\n[Input]\ntoggle_input = ctrl alt shift VK_END\n";
        let d3dx = write(root, "d3dx.ini", text);
        let includer = write(root, "qaqm/qaqm_includer.ini", "[IncludeKeypress]\ninclude = qaqm_keypress.ini\n");
        let files = MigotoFiles::new(LoaderEnvironment { root: root.into(), d3dx: d3dx.clone() }, None);
        let read = |file: &Path| fs::read_to_string(file).unwrap();
        assert!(files.is_included());
        let state = files.status();
        assert_eq!(row(&state, "reload").unwrap().value, "F10");
        assert_eq!(row(&state, "next_pixelshader").unwrap().group, HotkeyGroup::Debug);
        assert!(row(&state, "next_vertexshader").is_none(), "unbound hunting keys are not listed");

        files.set("reload", Some(&chord("F9", ""))).unwrap();
        let overrides = read(&files.overrides);
        assert!(overrides.contains("[Hunting]\nreload_config = no_modifiers VK_F9\nreload_fixes = no_modifiers VK_F9\n"));
        assert!(read(&includer).contains("[IncludeHotkeys]\ninclude = qaqm_hotkeys.ini"));
        assert_eq!(read(&d3dx), text, "d3dx.ini is never edited");
        let state = files.status();
        let reload = row(&state, "reload").unwrap();
        assert_eq!((reload.value.as_str(), reload.default_value.as_str(), reload.customized), ("F9", "F10", true));

        assert!(files.set("wipe", Some(&chord("F9", ""))).is_err());
        // Hunting keys, inactive without hunting, do not block a choice.
        files.set("input", Some(&chord("Numpad2", ""))).unwrap();
        assert_eq!(row(&files.status(), "input").unwrap().value, "Num 2");
        files.set("input", Some(&chord("End", "cas"))).unwrap();
        assert!(!row(&files.status(), "input").unwrap().customized, "choosing d3dx.ini's key again drops the override");
        files.set("reload", None).unwrap();
        assert_eq!(row(&files.status(), "reload").unwrap().value, "F10");
        assert!(!files.overrides.exists());
        assert!(!read(&includer).contains("IncludeHotkeys"), "no include of a missing file is left behind");
    }

    #[test]
    fn on_direct3d_12_the_original_shows_without_hunting_and_keys_of_the_stage_stay_distinct() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let d3dx = write(root, "d3dx.ini", "[Hunting]\nhunting = 0\nshow_original = ctrl no_shift no_alt VK_F11\n");
        let with = |engine| MigotoFiles::new(LoaderEnvironment { root: root.into(), d3dx: d3dx.clone() }, Some(engine));
        let mut engine = engine::tests::newest(root);
        assert!(!row(&with(engine.clone()).status(), "showOriginal").unwrap().active);
        engine.backend = Backend::Dx12;
        let files = with(engine);
        let original = |state: &LoaderHotkeys| row(state, "showOriginal").map(|row| (row.active, row.takes_modifiers, row.idle.is_some()));
        assert_eq!(original(&files.status()), Some((false, false, true)), "only a key alone");
        assert!(files.set("showOriginal", Some(&chord("F9", "c"))).is_err());
        files.set("showOriginal", Some(&chord("F9", ""))).unwrap();
        assert_eq!(original(&files.status()), Some((true, false, false)));
        // The movements are off, but a key that is there twice would void their file.
        write(root, "mira-stage.ini", "[stage]\nenabled=off\nplay=F4\npause=VK_XBUTTON1\n");
        assert!(files.set("mira:next", Some(&chord("F4", ""))).is_err());
        assert!(files.set("mira:next", Some(&chord("MouseX1", ""))).is_err());
        assert!(!row(&files.status(), "mira:pause").unwrap().value.contains("VK"));
    }

    #[test]
    fn effs_keys_are_edited_in_place_and_stay_distinct() {
        let folder = tempfile::tempdir().unwrap();
        let text = "; EFF global settings\r\n[Hotkeys]\r\nreload=F10\r\ngui=INSERT\r\n\r\n[Graphics]\r\ndisable_camera_fade=true\r\n";
        let file = write(folder.path(), "eff.ini", text);
        let values = || {
            let rows = eff_status(&file).rows.into_iter();
            rows.map(|row| (row.id, row.value, row.customized)).collect::<Vec<_>>()
        };
        let expected = [("reload", "F10"), ("gui", "Insert"), ("toggle_mods", "F11")];
        assert_eq!(values(), expected.map(|(id, value)| (id.into(), value.into(), false)));
        set_eff(&file, "toggle_mods", Some(&chord("End", "c"))).unwrap();
        let changed = text.replace("gui=INSERT\r\n", "gui=INSERT\r\ntoggle_mods=Ctrl+END\r\n");
        assert_eq!(fs::read_to_string(&file).unwrap(), changed);
        assert!(set_eff(&file, "reload", Some(&chord("End", "s"))).is_err(), "EFF compares keys without modifiers");
        set_eff(&file, "gui", Some(&chord("Home", ""))).unwrap();
        assert_eq!(values()[1], ("gui".into(), "Home".into(), true));
        set_eff(&file, "gui", None).unwrap();
        assert_eq!(values()[1], ("gui".into(), "Insert".into(), false));
    }
}
