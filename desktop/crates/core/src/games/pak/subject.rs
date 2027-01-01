//! Who a Mod is for, as the paths of the assets in its packages say. Silver Palace keeps a character's outfits in
//! `ArtRes/CharRes/Hero/<code>/<outfit>/`; the codes are names or aliases of the character list.

use std::collections::BTreeMap;

use super::contents::{self, AssetKind};
use crate::{characters::catalog, games::definitions::is_pak_game, prelude::*};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Subject {
    /// The character, or the group that things of no character go to.
    pub character_name: String,
    /// The character's name in the paths, empty for a group.
    pub code: String,
    /// The folder of the outfit when only one is replaced.
    pub outfit: Option<String>,
}

/// The folder of the outfit a character comes with.
pub const DEFAULT_OUTFIT: &str = "Default";

/// Nothing when the paths are not there, name nobody or name several characters.
pub fn of_mod(folder: &Path, game_id: &str) -> Option<Subject> {
    if !is_pak_game(game_id) {
        return None;
    }
    let packages = contents::of_mod(folder);
    let assets = packages.iter().flat_map(|(_, contents)| &contents.assets);
    let assets = assets.filter(|asset| asset.kind != AssetKind::Unnamed);
    let known = |code: &str| catalog::mapping_entry(code, game_id).map(|entry| entry.display_name);
    find(assets.map(|asset| (asset.path.as_str(), asset.kind)), known)
}

fn find<'a>(
    assets: impl Iterator<Item = (&'a str, AssetKind)>,
    known: impl Fn(&str) -> Option<String>,
) -> Option<Subject> {
    // Characters by name with their code and the outfits that are replaced, and those only mentioned elsewhere.
    let mut worn: BTreeMap<String, (&str, Vec<&str>)> = BTreeMap::new();
    let mut mentioned: BTreeMap<String, (&str, Vec<&str>)> = BTreeMap::new();
    let mut groups: BTreeMap<&str, usize> = BTreeMap::new();
    let mut count = 0;
    for (path, kind) in assets {
        count += 1;
        let parts: Vec<&str> = path.split('/').collect();
        let Some((name, folders)) = parts.split_last() else { continue };
        let after = |folder: &str| {
            let place = folders.iter().position(|part| part.eq_ignore_ascii_case(folder))?;
            folders.get(place + 1..)
        };
        let outfit = after("CharRes").filter(|rest| rest.first().is_some_and(|part| part.eq_ignore_ascii_case("Hero")));
        if let Some([_, code, rest @ ..]) = outfit
            && let Some(character) = known(code)
        {
            let (_, outfits) = worn.entry(character).or_insert((code, Vec::new()));
            outfits.extend(rest.first().filter(|outfit| !outfits.contains(outfit)));
            continue;
        }
        let above = ["Hero", "InstanceCharacterData"].map(|folder| after(folder)?.first().copied());
        let avatar = name.strip_prefix("CDA_PawnAvatar_").and_then(|rest| rest.split('_').next());
        let codes = above.into_iter().chain([avatar]).flatten();
        if let Some((character, code)) = codes.into_iter().find_map(|code| Some((known(code)?, code))) {
            mentioned.entry(character).or_insert((code, Vec::new()));
            continue;
        }
        let is_in = |names: &[&str]| folders.iter().any(|part| names.iter().any(|name| part.eq_ignore_ascii_case(name)));
        let group = match kind {
            _ if after("CharRes").is_some() && is_in(&["NPC"]) => "NPC",
            _ if is_in(&["Weapon", "Weapons", "WeaponRes"]) => "武器",
            _ if is_in(&["Vehicle", "Vehicles", "VehicleRes"]) => "载具",
            AssetKind::Interface => "UI",
            _ if folders.get(2).is_some_and(|part| *part == "UI") => "UI",
            _ => continue,
        };
        *groups.entry(group).or_default() += 1;
    }
    let characters = if worn.is_empty() { mentioned } else { worn };
    if characters.len() > 1 {
        return None;
    }
    if let Some((character_name, (code, outfits))) = characters.into_iter().next() {
        let outfit = if let [outfit] = outfits.as_slice() { Some((*outfit).to_owned()) } else { None };
        return Some(Subject { character_name, code: code.to_owned(), outfit });
    }
    // A panel or a sword that comes along with something else says little.
    let (group, _) = groups.into_iter().find(|(_, found)| found * 2 > count)?;
    Some(Subject { character_name: group.to_owned(), ..Default::default() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn subject(paths: &[(&str, AssetKind)]) -> Option<(String, Option<String>)> {
        let known = |code: &str| match code {
            "Alf" => Some("阿芙".to_owned()),
            "Ashley" => Some("厄什栗".to_owned()),
            _ => None,
        };
        find(paths.iter().copied(), known).map(|subject| (subject.character_name, subject.outfit))
    }

    #[test]
    fn a_mod_belongs_to_the_one_character_whose_outfit_it_replaces() {
        use AssetKind::*;
        const BODY: &str = "/Game/ArtRes/CharRes/Hero/Alf/Default/Role/Meshes/Combat/SK_AlfDefault_C_Body01";
        let alf = |outfit: Option<&str>| Some(("阿芙".to_owned(), outfit.map(str::to_owned)));
        let gacha = ("/Game/ArtRes/GaCha/4Star/Hero/Ashley/Level/GaCha_Ashley_Role", Other);
        // Another character in a scene of the first one does not count.
        assert_eq!(subject(&[(BODY, Mesh), gacha, ("/Game/ModHub/Configs/ABP_Bridge", Animation)]), alf(Some("Default")));
        let assistant = "/Game/ArtRes/CharRes/Hero/Ashley/Assistant/Role/Textures/T_A";
        assert_eq!(subject(&[(assistant, Texture)]), Some(("厄什栗".into(), Some("Assistant".into()))));
        assert_eq!(subject(&[(BODY, Mesh), (assistant, Texture)]), None, "a pack for two");
        let summer = "/Game/ArtRes/CharRes/Hero/Alf/Summer/Role/Textures/T_A";
        assert_eq!(subject(&[(BODY, Mesh), (summer, Texture)]), alf(None));
        let data = "/Game/LogicRes/Configs/SPCharacterDataDriven/InstanceCharacterData/x/CDA_PawnAvatar_Alf";
        assert_eq!(subject(&[(data, Blueprint)]), alf(None));
        assert_eq!(subject(&[("/Game/ArtRes/CharRes/Hero/New/Default/SK_New", Mesh)]), None);
    }

    #[test]
    fn what_is_of_no_character_goes_to_the_group_that_most_of_it_is_of() {
        use AssetKind::*;
        let group = |paths: &[(&str, AssetKind)]| subject(paths).map(|(name, _)| name);
        assert_eq!(group(&[("/Game/ArtRes/CharRes/NPC/Class_S/Dealer/SK_Dealer", Mesh)]).as_deref(), Some("NPC"));
        assert_eq!(group(&[("/Game/UI/Common/T_Frame", Texture), ("/Game/Mine/WBP_A", Interface)]).as_deref(), Some("UI"));
        assert_eq!(group(&[("/Game/ArtRes/Weapon/Sword/SM_Sword", Mesh)]).as_deref(), Some("武器"));
        assert_eq!(group(&[("/Game/Mine/WBP_A", Interface), ("/Game/Mine/x", Other), ("/Game/Mine/y", Other)]), None);
    }
}
