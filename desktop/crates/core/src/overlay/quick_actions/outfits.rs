//! A named combination of Mods for one character: which are on, and in Silver Palace what was chosen in them. EFMR keeps
//! the options of each Mod by itself when its folder is switched off.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::PoisonError,
};

use super::{ACTIONS, EFMR, Slot, loader_changed};
use crate::{
    characters::directories,
    games::{
        definitions::{ENDFIELD, SILVER_PALACE},
        endfield::efmr_control,
        pak::{
            self,
            spf::{
                self,
                choices::{self, Choices, Chosen, SPEED},
            },
        },
        settings,
    },
    mods::{
        library::{self, ModToggle},
        selection::{self, ToggleBatch},
    },
    prelude::*,
    support::json_store,
};

type Selection = BTreeSet<String>;
type Wardrobe = BTreeMap<String, BTreeMap<String, Look>>;

/// A combination as it is saved. The first ones were a plain list of Mods, and one without choices still is.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "SavedLook", into = "SavedLook")]
struct Look {
    mods: Selection,
    /// By Mod.
    choices: BTreeMap<String, Choices>,
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum SavedLook {
    Plain(Selection),
    Chosen {
        mods: Selection,
        #[serde(default)]
        choices: BTreeMap<String, Choices>,
    },
}

impl From<SavedLook> for Look {
    fn from(saved: SavedLook) -> Self {
        match saved {
            SavedLook::Plain(mods) => Self { mods, choices: BTreeMap::new() },
            SavedLook::Chosen { mods, choices } => Self { mods, choices },
        }
    }
}

impl From<Look> for SavedLook {
    fn from(Look { mods, choices }: Look) -> Self {
        if choices.is_empty() { Self::Plain(mods) } else { Self::Chosen { mods, choices } }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Outfit {
    pub name: String,
    pub mods: Vec<String>,
    pub selected: bool,
    pub missing: Vec<String>,
}

/// The combinations of a character after an action.
#[derive(Clone, Debug, Default)]
pub struct Outfits {
    pub list: Vec<Outfit>,
    /// Mods of the one that was put on that come with the next start of the game, as they replace its files.
    pub next_start: usize,
}

#[derive(Clone, Debug)]
pub enum OutfitAction {
    List,
    Save(String),
    Remove(String),
    Wear(String),
}

/// The loaders that can change Mods, or what is chosen in them, while the game runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    Efmr,
    Spf,
}

impl Scope {
    fn current() -> Result<Self> {
        match settings::active_game_id().as_str() {
            ENDFIELD if settings::primary_loader(ENDFIELD).is_some_and(|loader| loader.id == EFMR) => Ok(Self::Efmr),
            SILVER_PALACE => Ok(Self::Spf),
            _ => Err(loader_changed()),
        }
    }

    const fn game(self) -> &'static str {
        match self {
            Self::Efmr => ENDFIELD,
            Self::Spf => SILVER_PALACE,
        }
    }

    fn file(self) -> PathBuf {
        paths::profile_dir().join(match self {
            Self::Efmr => "efmr-outfits.json",
            Self::Spf => "spf-outfits.json",
        })
    }

    fn check(self) -> Result<()> {
        ensure!(Self::current()? == self, loader_changed());
        Ok(())
    }
}

// Preflight the entire set before taking off the previous one.
fn changes(current: &Selection, available: &Selection, wanted: &Selection) -> Result<Vec<(String, bool)>> {
    if let Some(name) = wanted.difference(available).next() {
        bail!(t!("desktop.overlay.outfit.missing", name = name));
    }
    ensure!(!wanted.is_empty(), t!("desktop.overlay.outfit.none"));
    Ok(current
        .difference(wanted)
        .map(|name| (name.clone(), false))
        .chain(wanted.difference(current).map(|name| (name.clone(), true)))
        .collect())
}

/// Switches the Mods, and back again when `settle`, which tells the game, fails.
fn switch(scope: Scope, character: &str, plan: &[(String, bool)], settle: impl FnOnce() -> Result<()>) -> Result<()> {
    let mut batch = ToggleBatch::default();
    let mut toggle = |name: &str, enable: bool| -> Result<()> {
        scope.check()?;
        let request = ModToggle {
            game_id: scope.game().to_owned(),
            character_name: character.to_owned(),
            mod_name: name.to_owned(),
            enable,
            auto_reload: false,
        };
        library::apply_mod_toggle(&request, Some(&mut batch))?;
        Ok(())
    };
    let mut attempted = 0;
    let result = (|| -> Result<()> {
        for (name, on) in plan {
            // A toggle can fail while publishing state after the rename.
            attempted += 1;
            toggle(name, *on)?;
        }
        scope.check()?;
        settle()
    })();
    if let Err(error) = result {
        let mut restored = true;
        for (name, on) in plan[..attempted].iter().rev() {
            if let Err(failure) = toggle(name, !on) {
                warn!("Restoring {name}: {failure:#}");
                restored = false;
            }
        }
        library::commit_toggle_batch(&mut batch)?;
        if !restored {
            bail!(t!("desktop.overlay.outfit.partial", error = error));
        }
        return Err(error);
    }
    library::commit_toggle_batch(&mut batch)
}

fn wear_efmr(character: &str, plan: &[(String, bool)]) -> Result<()> {
    let control = efmr_control::control_for(ENDFIELD).ok_or_else(loader_changed)?;
    let status = control.status()?;
    ensure!(status.ready && !status.hidden && !status.reloading, t!("desktop.overlay.outfit.busy"));
    switch(Scope::Efmr, character, plan, || Ok(control.reload().map(drop)?))
}

/// Returns how many Mods wait for the next start.
fn wear_spf(character: &str, folder: &Path, plan: &[(String, bool)], look: &Look) -> Result<usize> {
    let place = |name: &str| directories::mod_folder_path(folder, name, SILVER_PALACE);
    if !plan.is_empty() {
        switch(Scope::Spf, character, plan, || pak::reload(SILVER_PALACE).map(drop))?;
    }
    let chosen: Vec<(PathBuf, Choices)> =
        look.choices.iter().filter(|(name, _)| look.mods.contains(*name)).map(|(name, own)| (place(name), own.clone())).collect();
    let given = choices::give(&spf::root(), &spf::control(), &chosen)?;
    let disabled = |name: &str| folder.join(format!("{}{name}", crate::games::definitions::DISABLED_PREFIX));
    let waits = |(name, on): &&(String, bool)| {
        let folder = if *on { place(name) } else { disabled(name) };
        pak::waits_for_start(SILVER_PALACE, &folder)
    };
    Ok(plan.iter().filter(waits).count().max(given.waiting))
}

/// What is chosen in these Mods now.
fn chosen_in(folder: &Path, mods: &Selection) -> BTreeMap<String, Choices> {
    let now = Chosen::now(&spf::root(), &spf::control());
    let of = |name: &String| (name.clone(), now.of(&directories::mod_folder_path(folder, name, SILVER_PALACE)));
    mods.iter().map(of).filter(|(_, choices)| !choices.is_empty()).collect()
}

pub fn update(character: &str, action: &OutfitAction) -> Result<Outfits> {
    let _turn = ACTIONS.turn.lock().unwrap_or_else(PoisonError::into_inner);
    let scope = Scope::current()?;
    let game = scope.game();
    let name = library::safe_character_name(character)?;
    let entry = directories::resolve_character_folder(&name, game).ok_or_else(library::mod_not_found)?;
    let character = entry.display_name;
    let file = scope.file();
    let mut wardrobe: Wardrobe = if file.try_exists()? { json_store::read(&file)? } else { Wardrobe::new() };
    let outfits = wardrobe.entry(character.clone()).or_default();
    let changing = matches!(action, OutfitAction::Save(_) | OutfitAction::Wear(_));
    let reserved = changing.then(|| selection::reserve_outfit(game, &entry.root)).transpose()?;
    let folders = directories::mod_folders(&entry.root, game);
    let available: Selection = folders.iter().map(|f| f.mod_name.clone()).collect();
    let mods: Selection = folders.iter().filter(|f| f.enabled).map(|f| f.mod_name.clone()).collect();
    let choices = if scope == Scope::Spf { chosen_in(&entry.root, &mods) } else { BTreeMap::new() };
    let mut current = Look { mods, choices };
    let mut next_start = 0;
    if changing {
        let record = ACTIONS.store.game(game)?;
        ensure!(
            record.all.is_none() && record.entry(Slot::Character(&character)).is_none(),
            t!("desktop.overlay.outfit.restore")
        );
        ensure!(available.len() == folders.len(), t!("desktop.overlay.outfit.duplicateMod"));
        scope.check()?;
    }
    match action {
        OutfitAction::List => {}
        OutfitAction::Save(label) => {
            let label = label.trim();
            ensure!(!label.is_empty() && label.chars().count() <= 48, t!("desktop.overlay.outfit.badName"));
            ensure!(!current.mods.is_empty(), t!("desktop.overlay.outfit.none"));
            ensure!(!outfits.contains_key(label), t!("desktop.overlay.outfit.duplicate"));
            outfits.insert(label.to_owned(), current.clone());
        }
        OutfitAction::Remove(label) => {
            outfits.remove(label);
        }
        OutfitAction::Wear(label) => {
            let wanted = outfits.get(label).ok_or_else(|| Error::msg(t!("desktop.overlay.outfit.gone")))?;
            let plan = changes(&current.mods, &available, &wanted.mods)?;
            match scope {
                Scope::Efmr => wear_efmr(&character, &plan)?,
                Scope::Spf => next_start = wear_spf(&character, &entry.root, &plan, wanted)?,
            }
            current.clone_from(wanted);
        }
    }
    drop(reserved);
    let list = outfits
        .iter()
        .map(|(name, look)| Outfit {
            name: name.clone(),
            mods: look.mods.iter().cloned().collect(),
            selected: is_worn(look, &current),
            missing: look.mods.difference(&available).cloned().collect(),
        })
        .collect();
    if matches!(action, OutfitAction::Save(_) | OutfitAction::Remove(_)) {
        wardrobe.retain(|_, sets| !sets.is_empty());
        json_store::write_pretty(&file, &wardrobe)?;
    }
    Ok(Outfits { list, next_start })
}

/// A Mod may have got controls since the look was saved, or show fewer of them. They count for nothing.
fn is_worn(look: &Look, current: &Look) -> bool {
    let value = |look: &Look, name: &String, id: &String, entry: &String| {
        // An animation at its own speed is not in the list.
        let values = look.choices.get(name)?.get(id)?;
        values.get(entry).copied().or_else(|| entry.starts_with(SPEED).then_some(1.))
    };
    let agrees = |one: &Look, other: &Look| {
        one.choices.iter().all(|(name, own)| {
            own.iter().all(|(id, values)| {
                let same = |(entry, now): (&String, &f64)| {
                    value(other, name, id, entry).is_none_or(|then| (then - now).abs() < 1e-6)
                };
                values.iter().all(same)
            })
        })
    };
    look.mods == current.mods && agrees(look, current) && agrees(current, look)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_switch_the_difference_and_refuse_incomplete_sets() {
        let current = ["hair", "coat"].map(String::from).into();
        let available = ["hair", "coat", "dress", "hat"].map(String::from).into();
        let wanted = ["hair", "dress", "hat"].map(String::from).into();
        assert_eq!(
            changes(&current, &available, &wanted).unwrap(),
            [("coat".to_owned(), false), ("dress".to_owned(), true), ("hat".to_owned(), true)]
        );
        assert!(changes(&current, &available, &current).unwrap().is_empty());
        assert!(changes(&current, &current, &wanted).is_err());
        assert!(changes(&current, &available, &Selection::new()).is_err());
    }

    #[test]
    fn looks_from_before_choices_are_read_and_written_as_they_were() {
        let old = json!({ "洛茜": { "日常": ["coat", "hair"] } });
        let mut wardrobe: Wardrobe = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(serde_json::to_value(&wardrobe).unwrap(), old);
        let look = wardrobe.get_mut("洛茜").unwrap().get_mut("日常").unwrap();
        let chosen = |value: f64| BTreeMap::from([("coat".to_owned(), Choices::from([("id".into(), [("$a".into(), value)].into())]))]);
        look.choices = chosen(1.);
        let (look, now) = (look.clone(), |value| Look { choices: chosen(value), ..look.clone() });
        assert!(is_worn(&look, &now(1.)) && !is_worn(&look, &now(0.)));
        assert!(is_worn(&look, &Look { choices: BTreeMap::new(), ..look.clone() }));
        let mut faster = now(1.);
        faster.choices.get_mut("coat").unwrap().get_mut("id").unwrap().insert("speed.sway".into(), 2.);
        assert!(!is_worn(&look, &faster) && !is_worn(&faster, &look));
        let saved = serde_json::to_value(&wardrobe).unwrap();
        assert_eq!(saved["洛茜"]["日常"], json!({ "mods": ["coat", "hair"], "choices": { "coat": { "id": { "$a": 1.0 } } } }));
        assert_eq!(serde_json::from_value::<Wardrobe>(saved).unwrap(), wardrobe);
    }
}
