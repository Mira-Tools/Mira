//! What the page of a Mod says about its packages and its manifest.

use super::{
    DeployedMod, check::{self, GameMatch},
    contents::{self, Asset, Reading},
    files,
    spf::manifest,
};
use crate::{
    games::definitions::SILVER_PALACE,
    install::component_packages::{Component, active_package},
    prelude::*,
};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PakDetails {
    /// Everything in the packages, once.
    pub assets: Vec<Asset>,
    /// Packages whose contents nobody but the author knows, so that a conflict goes unnoticed.
    pub unreadable: Vec<String>,
    /// Packages that lack a file and stay out of the game.
    pub incomplete: Vec<String>,
    /// Packages of the Mod that replace the same assets, usually versions to choose one of.
    pub doubled: Vec<Doubled>,
    /// Nothing until the game was looked at.
    pub game: Option<GameMatch>,
    /// What SPF will find wrong with the manifest, for the user.
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Doubled {
    pub packages: Vec<String>,
    pub assets: Vec<Asset>,
}

/// `enabled` are the Mods that are on, this one perhaps among them.
pub(super) fn of_mod(folder: &Path, state: &Path, enabled: &[DeployedMod], game_id: &str) -> PakDetails {
    let packages = contents::of_mod(folder);
    let mut assets: Vec<Asset> = packages.iter().flat_map(|(_, contents)| contents.assets.clone()).collect();
    contents::sort(&mut assets);
    assets.dedup_by_key(|asset| asset.id);
    let name = |place: usize| packages[place].0.name.clone();
    let doubled = contents::shared(packages.iter().map(|(_, contents)| &contents.assets)).into_iter();
    let unreadable = packages.iter().filter(|(_, contents)| contents.reading == Reading::Unreadable);
    let incomplete = files::packages(folder).into_iter().filter(|package| !package.complete);
    PakDetails {
        assets,
        unreadable: unreadable.map(|(package, _)| package.name.clone()).collect(),
        incomplete: incomplete.map(|package| package.name).collect(),
        doubled: doubled
            .map(|(places, assets)| Doubled { packages: places.into_iter().map(name).collect(), assets })
            .collect(),
        game: check::of_mod(folder, state),
        notes: if game_id == SILVER_PALACE { notes(folder, enabled) } else { Vec::new() },
    }
}

/// `1.2` and `1.2.0` are the same.
fn is_older(version: &str, wanted: &str) -> bool {
    let parts = |version: &str| {
        let mut numbers = version.trim_start_matches(['v', 'V']).split('.').map(|part| part.parse().unwrap_or(0_u32));
        [0; 3].map(|_| numbers.next().unwrap_or(0))
    };
    parts(version) < parts(wanted)
}

/// The SPF a Mod asks for and the one there is, when that is too old.
pub(super) fn wanted_spf(folder: &Path) -> Option<(String, String)> {
    let wanted = manifest::declared(folder).into_iter().map(|declared| declared.min_spf_version);
    let wanted = wanted.filter(|version| !version.is_empty()).reduce(|left, right| if is_older(&left, &right) { right } else { left })?;
    let (bundle, _) = active_package(Component::Spf).ok()?;
    let held = bundle.manifest.version.unwrap_or_default();
    is_older(&held, &wanted).then_some((wanted, held))
}

fn notes(folder: &Path, enabled: &[DeployedMod]) -> Vec<String> {
    let own = manifest::declared(folder);
    let mut notes: Vec<String> = Vec::new();
    if let Some((wanted, held)) = wanted_spf(folder) {
        notes.push(t!("desktop.pakContents.spf.tooOld", wanted = wanted, held = held));
    }
    if own.is_empty() {
        return notes;
    }
    let others = enabled.iter().filter(|item| !paths::same(&item.path, folder));
    let others: Vec<_> = others
        .flat_map(|item| manifest::declared(&item.path).into_iter().map(move |declared| (declared.id, item.name.as_str())))
        .collect();
    let owner = |id: &str| others.iter().find(|(other, _)| other.eq_ignore_ascii_case(id)).map(|(_, name)| *name);
    let mut note = |text: String| if !notes.contains(&text) { notes.push(text) };
    for (place, declared) in own.iter().enumerate() {
        let is_own = |id: &str| own.iter().any(|declared| declared.id.eq_ignore_ascii_case(id));
        for id in declared.requires.iter().filter(|id| !is_own(id) && owner(id).is_none()) {
            note(t!("desktop.pakContents.spf.requires", id = id));
        }
        for name in declared.conflicts.iter().filter_map(|id| owner(id)) {
            note(t!("desktop.pakContents.spf.conflicts", name = name));
        }
        if let Some(name) = owner(&declared.id).filter(|_| !declared.id.is_empty()) {
            note(t!("desktop.pakContents.spf.sameId", name = name, id = declared.id));
        } else if own[..place].iter().any(|other| other.id.eq_ignore_ascii_case(&declared.id)) {
            note(t!("desktop.pakContents.spf.twice", id = declared.id));
        }
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::{pak::contents::samples, test_files::write};

    #[test]
    fn versions_to_choose_from_and_packages_nobody_can_read_are_named() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        for (name, table) in [
            ("Red_P", samples::table(&["/Game/x/T_Coat", "/Game/x/T_Red"])),
            ("Blue_P", samples::table(&["/Game/x/T_Coat"])),
            ("Hat_P", samples::table(&["/Game/x/T_Hat"])),
            ("Odd_P", b"nothing the engine knows".to_vec()),
        ] {
            write(root, &format!("{name}.utoc"), table);
            write(root, &format!("{name}.ucas"), "");
            write(root, &format!("{name}.pak"), "");
        }
        write(root, "Half_P.ucas", "");
        let found = of_mod(root, root, &[], "neverness-to-everness");
        assert_eq!((found.unreadable, found.incomplete), (vec!["Odd_P".to_owned()], vec!["Half_P".to_owned()]));
        assert_eq!(found.assets.len(), 3);
        let doubled: Vec<_> = found.doubled.iter().map(|item| (item.packages.join(" "), item.assets.len())).collect();
        assert_eq!(doubled, [("Blue_P Red_P".to_owned(), 1)]);
    }

    #[test]
    fn a_manifest_is_held_against_those_that_are_on() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        write(root, "Coat/mod.ini", "[Mod]\nid=Coat\nrequires=Base, coat\nconflicts=Cape\n");
        write(root, "Coat/more/x.spf.ini", "[Mod]\nid=coat\n");
        write(root, "Cape/mod.ini", "[Mod]\nid=cape\n");
        write(root, "Copy/mod.ini", "[Mod]\nid=COAT\n");
        let on = |names: &[&str]| -> Vec<DeployedMod> {
            names.iter().map(|name| DeployedMod { name: (*name).into(), path: root.join(name), ..Default::default() }).collect()
        };
        let notes = |names: &[&str]| notes(&root.join("Coat"), &on(names));
        let of = |key: &str, name: &str, id: &str| t!(format!("desktop.pakContents.spf.{key}"), name = name, id = id);
        assert_eq!(notes(&["Coat"]), [of("requires", "", "Base"), of("twice", "", "coat")]);
        assert_eq!(notes(&["Coat", "Cape", "Copy"]), [
            of("requires", "", "Base"),
            of("conflicts", "Cape", ""),
            of("sameId", "Copy", "Coat"),
            of("sameId", "Copy", "coat"),
        ]);
        assert!(is_older("1.0.6.2", "1.1") && !is_older("1.0.6.2", "1.0.6"));
    }
}
