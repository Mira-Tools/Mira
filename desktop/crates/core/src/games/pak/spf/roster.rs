//! Who can be dressed and called to the stage, with the names and pictures of this program. Only the running game knows
//! its characters and their outfits, so they are kept for when it is closed.

use std::sync::{Mutex, PoisonError};

use super::{
    looks::{self, Cast, CastMember, CastOutfit, VoiceState},
    pipe::Answer,
};
use crate::{
    characters::{
        catalog,
        images::{CoverLookup, ImageSource},
        skins::{self, AppearanceSection},
    },
    games::{definitions::SILVER_PALACE, endfield::control_pipe::Control},
    json_store,
    prelude::*,
};

/// A longer description is no name.
const LONGEST_NAME: usize = 24;

/// What the game said the last time it ran.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Known {
    pub cast: Vec<CastMember>,
    /// The voice languages that are installed.
    pub languages: Vec<String>,
}

/// As the file has it, so that an answer that says nothing new costs no reading.
static KNOWN: Mutex<Option<(PathBuf, Known)>> = Mutex::new(None);

fn file(root: &Path) -> PathBuf {
    root.with_file_name("SilverPalace").join("spf-roster.json")
}

fn change(root: &Path, change: impl FnOnce(&mut Known)) -> Known {
    let file = file(root);
    let mut kept = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let before = match kept.take() {
        Some((place, known)) if place == file => known,
        _ if file.is_file() => json_store::read(&file).unwrap_or_default(),
        _ => Known::default(),
    };
    let mut known = before.clone();
    change(&mut known);
    if known != before {
        let write = || {
            std::fs::create_dir_all(file.parent().unwrap_or(root))?;
            json_store::write_pretty(&file, &known)
        };
        if let Err(error) = write() {
            warn!("[SPF] The roster is not kept: {error:#}");
        }
    }
    *kept = Some((file, known.clone()));
    known
}

pub fn known(root: &Path) -> Known {
    change(root, |_| {})
}

/// What of a cast does not belong to this moment alone.
fn lasting(member: &CastMember) -> CastMember {
    CastMember { team: false, ..member.clone() }
}

/// The voices of the running game, which are kept.
pub fn voice(root: &Path, control: &Control) -> Answer<VoiceState> {
    let state = looks::voice(control)?;
    if !state.languages.is_empty() {
        change(root, |known| known.languages.clone_from(&state.languages));
    }
    Ok(state)
}

/// An outfit as the player chooses it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outfit {
    pub id: i64,
    pub name: String,
    /// The one every player has.
    pub is_own: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Performer {
    pub pawn: i64,
    /// The name in resource paths, by which SPF tells whom the player moves.
    pub code: Option<String>,
    pub name: String,
    pub cover: Option<ImageSource>,
    pub in_team: bool,
    pub outfits: Vec<Outfit>,
}

impl Performer {
    pub fn has_choice(&self) -> bool {
        self.outfits.len() > 1
    }
    pub fn outfit(&self, id: i64) -> Option<&Outfit> {
        self.outfits.iter().find(|outfit| outfit.id == id)
    }
    /// The player moves this one, by the name in `active`.
    pub fn is_called(&self, code: &str) -> bool {
        self.code.as_deref().is_some_and(|own| own.eq_ignore_ascii_case(code))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Roster {
    /// The team comes first, then the order of the library.
    pub performers: Vec<Performer>,
    /// The game is still being searched. Ask again.
    pub scanning: bool,
    /// It comes from the running game.
    pub live: bool,
}

impl Roster {
    pub fn find(&self, pawn: i64) -> Option<&Performer> {
        self.performers.iter().find(|performer| performer.pawn == pawn)
    }
    pub fn called(&self, code: &str) -> Option<&Performer> {
        self.performers.iter().find(|performer| performer.is_called(code))
    }
}

/// An outfit with its name in the catalogue, if it is there, or the best one of the game's files.
fn outfit(skin: &CastOutfit, own: Option<i64>, official: &[AppearanceSection]) -> Outfit {
    let id = format!("silver-palace-{}", skin.id);
    let listed = official.iter().find(|section| section.skin_id.as_deref() == Some(&id));
    let is_own = own == Some(skin.id);
    let named = [&skin.label, &skin.name].into_iter().map(|name| name.trim());
    let named = named.filter(|name| !name.is_empty() && name.chars().count() <= LONGEST_NAME).map(str::to_owned).next();
    let name = match listed {
        Some(section) => section.name.clone(),
        None if is_own => t!("desktop.spf.skins.own"),
        None => named.unwrap_or_else(|| skin.id.to_string()),
    };
    Outfit { id: skin.id, name, is_own }
}

/// Two that would look the same get their numbers.
fn tell_apart<T>(items: &mut [T], name: impl Fn(&mut T) -> (&mut String, i64)) {
    let names: Vec<String> = items.iter_mut().map(|item| name(item).0.clone()).collect();
    for item in items {
        let (own, number) = name(item);
        if names.iter().filter(|other| *other == own).count() > 1 {
            *own = format!("{own} · {number}");
        }
    }
}

fn arrange(
    cast: Vec<CastMember>,
    order: &[String],
    name_of: impl Fn(&str) -> Option<String>,
    dress: impl Fn(&str) -> (Option<ImageSource>, Vec<AppearanceSection>),
) -> Vec<Performer> {
    let performer = |member: CastMember| {
        let known = member.code.as_deref().and_then(&name_of).or_else(|| name_of(&member.name));
        let (cover, official) = known.as_deref().map(&dress).unwrap_or_default();
        let named = [Some(member.name.as_str()), member.code.as_deref()].into_iter().flatten().find(|name| !name.is_empty());
        let name = known.or_else(|| named.map(str::to_owned)).unwrap_or_else(|| member.pawn.to_string());
        let mut outfits: Vec<Outfit> = member.skins.iter().map(|skin| outfit(skin, member.own, &official)).collect();
        outfits.sort_by_key(|outfit| !outfit.is_own);
        tell_apart(&mut outfits, |outfit| (&mut outfit.name, outfit.id));
        Performer { pawn: member.pawn, code: member.code, name, cover, in_team: member.team, outfits }
    };
    let mut performers: Vec<Performer> = cast.into_iter().map(performer).collect();
    let place = |name: &String| order.iter().position(|known| known == name).unwrap_or(order.len());
    performers.sort_by_cached_key(|one| (!one.in_team, place(&one.name), one.name.clone(), one.pawn));
    tell_apart(&mut performers, |one| (&mut one.name, one.pawn));
    performers
}

/// Everybody, from the running game or as it was the last time.
pub fn read(root: &Path, control: &Control, is_served: bool) -> Roster {
    let live = is_served.then(|| looks::cast(control)).and_then(|cast| {
        cast.inspect_err(|error| debug!("[SPF] the characters come from the last run: {error}")).ok()
    });
    let (cast, scanning, live) = match live {
        Some(Cast { scanning, characters }) if !characters.is_empty() => {
            if !scanning {
                let lasting: Vec<CastMember> = characters.iter().map(lasting).collect();
                change(root, |known| known.cast = lasting);
            }
            (characters, scanning, true)
        }
        found => (known(root).cast, found.is_some_and(|cast| cast.scanning), false),
    };
    let covers = CoverLookup::new(SILVER_PALACE, None);
    let dress = |name: &str| {
        let aliases = catalog::alias_candidates(name, SILVER_PALACE, None);
        (covers.cover(name, &aliases, || None), skins::official_sections(name, SILVER_PALACE))
    };
    let name_of = |code: &str| catalog::mapping_entry(code, SILVER_PALACE).map(|entry| entry.display_name);
    let performers = arrange(cast, &catalog::default_characters(SILVER_PALACE), name_of, dress);
    Roster { performers, scanning, live }
}

#[cfg(test)]
mod tests {
    use super::{
        super::{control::SPEC, pipe::tests::serve},
        *,
    };

    fn member(pawn: i64, code: Option<&str>, name: &str, skins: &[(i64, &str, &str)]) -> CastMember {
        let skins = skins.iter().map(|(id, name, label)| CastOutfit { id: *id, name: (*name).into(), label: (*label).into() });
        CastMember { pawn, code: code.map(Into::into), name: name.into(), own: Some(1), skins: skins.collect(), ..Default::default() }
    }

    #[test]
    fn everybody_has_the_name_of_the_library_and_outfits_their_best_one() {
        let long = "这是一段不能当名字用的说明文字，它比任何皮肤的名字都要长得多，所以不显示";
        let mut mia = member(1002, Some("Mia"), "SK_Mia", &[(1, "Default", ""), (9, "Gala", "晚宴"), (8, "Gala2", "晚宴")]);
        mia.team = true;
        let cast = vec![
            member(1003, None, "Guard", &[(1, "Default", "")]),
            member(1004, Some("Alf"), "Trial", &[(7, "", long)]),
            member(1001, Some("Alf"), "Alf", &[(5, "Night", long), (1, "Default", ""), (6, "Show", "")]),
            mia,
        ];
        let name_of = |code: &str| match code {
            "Alf" => Some("阿芙".to_owned()),
            "Mia" => Some("米娅".to_owned()),
            _ => None,
        };
        let listed = AppearanceSection { skin_id: Some("silver-palace-6".into()), name: "魔法一夜".into(), ..Default::default() };
        let found = arrange(cast, &["阿芙".into(), "米娅".into()], name_of, |_| (None, vec![listed.clone()]));
        let names = |performer: &Performer| performer.outfits.iter().map(|outfit| outfit.name.clone()).collect::<Vec<_>>();
        assert_eq!(found.iter().map(|one| one.name.as_str()).collect::<Vec<_>>(), ["米娅", "阿芙 · 1001", "阿芙 · 1004", "Guard"]);
        assert_eq!(names(&found[0]), ["默认", "晚宴 · 9", "晚宴 · 8"]);
        assert_eq!(names(&found[1]), ["默认", "Night", "魔法一夜"]);
        assert_eq!(names(&found[2]), ["7"]);
        assert!(found[1].has_choice() && !found[3].has_choice());
    }

    #[test]
    fn what_the_game_said_is_there_without_it() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("SPF");
        let pipe = serve(&[
            ("stage cast", json!({ "scanning": false, "characters": [{ "pawn": 9001, "code": "Nobody", "name": "Nobody", "team": true,
                "default": 1, "skins": [{ "id": 1, "name": "Default" }, { "id": 2, "name": "Gala" }] }] })),
            ("voice state", json!({ "languages": ["Chinese", "Japanese"] })),
        ]);
        let control = pipe.control(&SPEC);
        let live = read(&root, &control, true);
        assert!(live.live && live.find(9001).unwrap().in_team && live.called("nobody").is_some());
        voice(&root, &control).unwrap();
        *KNOWN.lock().unwrap() = None;
        let kept = read(&root, &control, false);
        let performer = kept.find(9001).unwrap();
        assert!(!kept.live && !performer.in_team && performer.has_choice());
        assert_eq!(known(&root).languages, ["Chinese", "Japanese"]);
    }
}
