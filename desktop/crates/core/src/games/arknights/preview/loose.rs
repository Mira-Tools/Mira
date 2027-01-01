//! Mods whose files are models and pictures of their own, listed and handed out without the tools.
//!
//! This is what most of a library is made of. The names, kinds and ids are those the tools give,
//! so it makes no difference who read a Mod. Anything that needs the game to be understood is left
//! to the tools: bundles, story portraits with faces, models of which the Mod has only some files.

use std::{collections::BTreeMap, sync::LazyLock};

use regex::Regex;

use super::{service::Stored, *};
use crate::{
    games::arknights::view::spine::{AtlasFiles, ModelFiles, ModelSettings, Page},
    support::hash,
};

macro_rules! pattern {
    ($name:ident, $text:literal) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($text).expect("a valid pattern"));
    };
}

pattern!(ALPHA, r"(?i)(?:\[alph[ae]\]|_alpha)$");
pattern!(PAGE, r"(?i)__page([0-9]+)$");
pattern!(ATLAS, r"(?i)__atlas([0-9]+)$");
pattern!(EXTENSION, r"(?i)\.(?:png|skel|json|atlas)$");

/// A file of a Mod, by the name the game knows it by.
#[derive(Clone, Debug)]
pub(super) struct LooseFile {
    /// Below the Mod, with slashes.
    pub relative: String,
    pub target: String,
    /// The bundle it replaces something of, empty when nobody says.
    pub bundle: String,
}

/// A picture of a Mod and its separate coverage, by their place among the files.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Picture {
    file: usize,
    mask: Option<usize>,
    is_guess: bool,
}

#[derive(Clone, Debug)]
enum Recipe {
    Picture(Picture),
    Model { skeleton: usize, atlases: Vec<(usize, Vec<Picture>)>, role: Role },
    Text(usize),
}

/// What a Mod holds, and how each item is put together.
pub(super) struct Loose {
    pub list: Arc<Stored>,
    files: Vec<LooseFile>,
    recipes: HashMap<String, Recipe>,
}

/// A name as it is compared: the game writes the same outfit with `#`, `@` and `_`.
fn plain(name: &str) -> String {
    name.to_lowercase().replace(['#', '@'], "_")
}

fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

fn identity(parts: &[&str]) -> String {
    hash::sha256(parts.join("\0"))[..16].to_owned()
}

/// A picture of a story by the bundle it lies in, or by its own name.
fn story_category(bundle: &str, name: &str) -> Option<ItemCategory> {
    pattern!(CG, r"^(?:cg_|avg_[0-9]+_[0-9]+|avg_img_|[a-z]*[0-9]+_i[0-9]+)");
    pattern!(PORTRAIT, r"^avg_(?:npc_|(?:char_)?[0-9]+_[a-z])");
    let (place, name) = (bundle.to_lowercase(), name.to_lowercase());
    let name = name.rsplit("__texture_").next().unwrap_or_default();
    let within = |folders: &[&str]| folders.iter().any(|folder| place.starts_with(folder));
    let is_background = name.starts_with("bg_") || name.starts_with("background_");
    if within(&["avg/characters/"]) {
        return Some(ItemCategory::StoryPortrait);
    }
    if within(&["avg/bg/", "avg/backgrounds/"]) || is_background {
        return Some(ItemCategory::Background);
    }
    if within(&["avg/images/", "avg/imgs/"]) || CG.is_match(name) {
        return Some(ItemCategory::Cg);
    }
    PORTRAIT.is_match(name).then_some(ItemCategory::StoryPortrait)
}

fn category(name: &str) -> ItemCategory {
    pattern!(DYNAMIC, r"^(?:sp_|entry_)?dyn_(?:illust|portrait|entrance)_");
    pattern!(SIDED, r"^(?:front|back|build)_(?:char|token|trap)_");
    pattern!(FIGURE, r"^char_[0-9]+_[a-z0-9]+(?:_[a-z0-9]+_?[0-9]*)?$");
    pattern!(ART, r"^(?:(?:sp_)?illust_)?char_");
    let name = plain(name);
    if name.contains("__texture_") {
        ItemCategory::Effect
    } else if DYNAMIC.is_match(&name) {
        ItemCategory::Dynamic
    } else if SIDED.is_match(&name) || FIGURE.is_match(&name) {
        ItemCategory::Chibi
    } else if name.contains("enemy_") {
        ItemCategory::Enemy
    } else if name.starts_with("token_") || name.starts_with("trap_") {
        ItemCategory::Summon
    } else if ART.is_match(&name) {
        ItemCategory::Illustration
    } else if name.starts_with("avg_") {
        ItemCategory::StoryPortrait
    } else {
        ItemCategory::Other
    }
}

fn role(name: &str) -> Role {
    pattern!(START, r"_start(?:_[0-9]+)?$");
    pattern!(BATTLE, r"^char_[0-9]+_[a-z0-9]+(?:_|$)");
    let name = plain(name);
    let is_dynamic = ["dyn_", "sp_dyn_", "entry_dyn_"].iter().any(|start| name.starts_with(start));
    if name.starts_with("dyn_entrance_") || (is_dynamic && START.is_match(&name)) {
        Role::Entrance
    } else if name.starts_with("dyn_portrait_") {
        Role::Portrait
    } else if is_dynamic {
        Role::Dynamic
    } else if name.starts_with("build_") {
        Role::Build
    } else if name.starts_with("front_") {
        Role::Front
    } else if name.starts_with("back_") {
        Role::Back
    } else if BATTLE.is_match(&name) {
        // Some operators have one skeleton for both sides.
        Role::Battle
    } else {
        Role::Other
    }
}

/// The outfit a file belongs to, in the spelling of the game.
fn subject(name: &str) -> String {
    pattern!(KIND, r"(?i)^(?:front_|back_|build_|(?:sp_|entry_)?dyn_(?:illust|portrait|entrance)_|(?:sp_)?illust_)");
    pattern!(ENTRANCE, r"(?i)_start([#@]|$)");
    pattern!(SPECIAL, r"(?i)_spb?$");
    let name = EXTENSION.replace(name, "");
    let name = KIND.replace(&name, "");
    let name = ENTRANCE.replace(&name, "$1");
    SPECIAL.replace(&name, "").into_owned()
}

/// Of a page of a model, the model's name.
fn model_of(page: &str) -> String {
    ATLAS.replace(&PAGE.replace(page, ""), "").into_owned()
}

fn number(pattern: &Regex, name: &str) -> u32 {
    pattern.captures(name).and_then(|found| found[1].parse().ok()).unwrap_or_default()
}

/// Whether a texture is a page whose skeleton and atlas the game has.
fn is_borrowing(name: &str, bundle: &str) -> bool {
    pattern!(OPERATOR, r"^char_[0-9]+_[a-z0-9]+$");
    pattern!(EXTRA, r"(?i)^(char_[0-9]+_[a-z0-9]+)__texture_(char_[0-9]+_[a-z0-9]+)(?:[_@][a-z0-9]+[#_][0-9]+)?(?:__binding_[a-f0-9]+)?$");
    let bundle = bundle.to_lowercase();
    if !["chararts/", "skinpack/", "charpack/", "arts/dynchars/"].iter().any(|folder| bundle.starts_with(folder)) {
        return false;
    }
    let name = ALPHA.replace(name, "");
    let model = plain(&model_of(&name));
    matches!(role(&model), Role::Front | Role::Back | Role::Build | Role::Dynamic | Role::Portrait | Role::Entrance)
        || OPERATOR.is_match(&model)
        || EXTRA.captures(&name).is_some_and(|found| found[1].eq_ignore_ascii_case(&found[2]))
}

/// The pictures by their compared names, each with its mask, and the masks nothing belongs to.
fn pair(files: &[LooseFile], textures: &[usize]) -> (BTreeMap<String, Picture>, Vec<usize>) {
    pattern!(ART_MASK, r"^(char_[0-9]+_[a-z0-9]+)__texture_(char_[0-9]+_[a-z0-9]+)(_.+)$");
    let (mut pictures, mut masks) = (BTreeMap::new(), BTreeMap::new());
    for &file in textures {
        let name = stem(&files[file].target);
        let bare = ALPHA.replace(name, "");
        if bare == name {
            pictures.insert(plain(name), Picture { file, mask: None, is_guess: false });
        } else {
            masks.insert(plain(&bare), file);
        }
    }
    for (name, picture) in &mut pictures {
        picture.mask = masks.remove(name);
    }
    // Imports named the coverage of an illustration after the operator's bundle.
    masks.retain(|name, mask| {
        let Some(found) = ART_MASK.captures(name).filter(|found| found[1] == found[2]) else { return true };
        let Some(art) = pictures.get_mut(&format!("illust_{}{}", &found[2], &found[3])) else { return true };
        let (own, other) = (&files[art.file], &files[*mask]);
        let folder = |file: &LooseFile| file.relative.rsplit_once('/').map(|(folder, _)| folder.to_owned());
        if art.mask.is_some() || own.bundle != other.bundle || (own.bundle.is_empty() && folder(own) != folder(other)) {
            return true;
        }
        (art.mask, art.is_guess) = (Some(*mask), true);
        false
    });
    (pictures, masks.into_values().collect())
}

/// How good a cover an item makes, the best first. Nothing for what is never one.
fn rank(item: &PreviewItem) -> Option<u8> {
    pattern!(EXPRESSION, r"^[0-9]+(?:\$[0-9]+)?$");
    match (item.kind, item.role) {
        (ItemKind::Spine, Some(Role::Dynamic)) => Some(0),
        (ItemKind::Spine, Some(Role::Front | Role::Battle)) => Some(4),
        (ItemKind::Spine, Some(Role::Build)) => Some(5),
        (ItemKind::Spine, Some(Role::Other)) => Some(6),
        (ItemKind::Spine, Some(Role::Back)) => Some(7),
        (ItemKind::Image, _) => {
            let name = stem(&item.name).to_lowercase();
            let name = name.rsplit("__texture_").next().unwrap_or_default();
            if ALPHA.is_match(name) || PAGE.is_match(name) || name == "alpha" || EXPRESSION.is_match(name) {
                return None;
            }
            match item.category {
                Some(ItemCategory::Illustration) => Some(1),
                Some(ItemCategory::StoryPortrait | ItemCategory::Cg) => Some(2),
                Some(ItemCategory::Background) => Some(3),
                Some(ItemCategory::Other) => Some(8),
                _ => None,
            }
        }
        _ => None,
    }
}

fn card_items(items: &[PreviewItem]) -> Vec<String> {
    let mut ranked: Vec<_> = items.iter().filter_map(|item| Some((rank(item)?, &item.id))).collect();
    ranked.sort_by_key(|(rank, _)| *rank);
    let has_model = items.iter().any(|item| item.kind == ItemKind::Spine);
    let has_better = has_model || ranked.iter().any(|(rank, _)| *rank < 8);
    ranked.into_iter().filter(|(rank, _)| !has_better || *rank < 8).map(|(_, id)| id.clone()).collect()
}

/// Says which elite stage a picture is of, sets cropped copies aside and takes the kinds of story
/// pictures from their bundles.
fn finish(items: Vec<PreviewItem>) -> Option<(Vec<PreviewItem>, Vec<PreviewItem>)> {
    pattern!(STAGED, r"(?i)^(char_[0-9]+_[a-z0-9]+)_(1\+?|2)$");
    pattern!(SPECIAL, r"(?i)^sp_|_spb?(?:\.png)?$");
    pattern!(OWNER, r"(?i)char_[0-9]+_[a-z0-9]+");
    let mut owners = HashSet::new();
    let mut items = items;
    for item in &mut items {
        let place = if item.bundle.is_empty() { &item.source } else { &item.bundle };
        if item.kind == ItemKind::Image
            && let Some(kind) = story_category(place, &item.name)
        {
            item.category = Some(kind);
            if let Some((_, name)) = item.name.rsplit_once("__texture_") {
                item.name = name.to_owned();
                item.subject = subject(&item.name);
            }
        }
        let named = if item.subject.is_empty() { place } else { &item.subject };
        owners.extend(OWNER.find(named).map(|owner| owner.as_str().to_lowercase()));
        let story = matches!(item.category, Some(ItemCategory::StoryPortrait | ItemCategory::Cg | ItemCategory::Background));
        if !story {
            let stage = STAGED.captures(&item.subject).filter(|_| item.kind == ItemKind::Image);
            item.stage = stage.and_then(|found| Stage::parse(&found[2]));
            item.special = SPECIAL.is_match(&item.name);
        }
    }
    // Whether several operators are the forms of one is in the game's tables.
    if owners.len() > 1 {
        return None;
    }
    let bare = |item: &PreviewItem| plain(item.name.strip_suffix(".png").unwrap_or(&item.name));
    let is_art = |item: &PreviewItem| item.category == Some(ItemCategory::Illustration);
    let plates: HashMap<String, String> = items.iter().filter(|item| is_art(item)).map(|item| (bare(item), item.id.clone())).collect();
    let (mut shown, mut companions) = (Vec::with_capacity(items.len()), Vec::new());
    for item in items {
        let plate = bare(&item).strip_suffix('b').and_then(|name| plates.get(name)).filter(|_| is_art(&item)).cloned();
        match plate {
            Some(plate) => companions.push(PreviewItem { companion_of: plate, ..item }),
            None => shown.push(item),
        }
    }
    Some((shown, companions))
}

/// Lists a Mod from its files, or says that the tools have to do it.
pub(super) fn read(files: &[LooseFile]) -> Option<Loose> {
    let (mut skeletons, mut atlases) = (BTreeMap::new(), BTreeMap::new());
    let (mut textures, mut texts) = (Vec::new(), Vec::new());
    for (at, file) in files.iter().enumerate() {
        let (name, extension) = file.target.rsplit_once('.')?;
        match extension.to_lowercase().as_str() {
            "skel" => drop(skeletons.insert(plain(name), at)),
            "json" if role(name) != Role::Other => drop(skeletons.insert(plain(name), at)),
            "atlas" => drop(atlases.insert(plain(name), at)),
            "png" if file.relative.to_lowercase().ends_with(".png") => textures.push(at),
            // Values of objects are for the build. There is nothing to see of them.
            "json" if name.to_lowercase().ends_with(".objects") => {}
            "txt" | "json" | "ini" => texts.push(at),
            _ => return None,
        }
    }
    if textures.iter().any(|at| files[*at].bundle.to_lowercase().starts_with("avg/characters/")) {
        return None;
    }
    let models: HashSet<String> = skeletons.keys().cloned().chain(atlases.keys().map(|name| ATLAS.replace(name, "").into_owned())).collect();
    let is_page = |name: &str| models.contains(&plain(&model_of(&ALPHA.replace(name, ""))));
    if textures.iter().any(|at| !is_page(stem(&files[*at].target)) && is_borrowing(stem(&files[*at].target), &files[*at].bundle)) {
        return None;
    }
    let (pictures, leftover) = pair(files, &textures);
    let source = |at: usize| files[at].relative.clone();
    let (mut items, mut recipes, mut used) = (Vec::new(), HashMap::new(), HashSet::new());
    let mut atlas_files: Vec<String> = leftover.iter().map(|at| source(*at)).collect();
    let mut models: Vec<String> = models.into_iter().collect();
    models.sort();
    for name in models {
        let skeleton = *skeletons.get(&name)?;
        let mut own: Vec<_> = atlases.iter().filter(|(atlas, _)| ATLAS.replace(atlas, "") == name).collect();
        own.sort_by_key(|(atlas, _)| number(&ATLAS, atlas));
        let mut sheets = Vec::new();
        for (atlas, at) in own {
            let mut pages: Vec<_> = pictures.iter().filter(|(page, _)| PAGE.replace(page, "") == *atlas).collect();
            pages.sort_by_key(|(page, _)| number(&PAGE, page));
            used.extend(pages.iter().map(|(page, _)| (*page).clone()));
            sheets.push((*at, pages.into_iter().map(|(_, picture)| *picture).collect::<Vec<_>>()));
        }
        if sheets.is_empty() || sheets.iter().any(|(_, pages)| pages.is_empty()) {
            return None;
        }
        let pages = sheets.iter().flat_map(|(_, pages)| pages);
        atlas_files.extend(pages.flat_map(|page| [Some(page.file), page.mask]).flatten().map(source));
        let label = stem(&files[skeleton].target).to_owned();
        let bundle = std::iter::once(skeleton).chain(sheets.iter().map(|(atlas, _)| *atlas)).map(|at| &files[at].bundle);
        let item = PreviewItem {
            id: identity(&["spine", &format!("loose:{name}")]),
            kind: ItemKind::Spine,
            category: Some(category(&label)),
            role: Some(role(&label)),
            subject: subject(&label),
            source: source(skeleton),
            bundle: bundle.into_iter().find(|bundle| !bundle.is_empty()).cloned().unwrap_or_default(),
            name: label,
            ..Default::default()
        };
        let role = item.role.unwrap_or(Role::Other);
        recipes.insert(item.id.clone(), Recipe::Model { skeleton, atlases: sheets, role });
        items.push(item);
    }
    for (name, picture) in &pictures {
        if used.contains(name) {
            continue;
        }
        pattern!(EXTRA_ART, r"(?i)^(char_[0-9]+_[a-z0-9]+)__texture_((char_[0-9]+_[a-z0-9]+)[_@][a-z0-9]+[#_][0-9]+_spb?\.png)$");
        let file = &files[picture.file];
        let art = EXTRA_ART.captures(&file.target).filter(|found| found[1].eq_ignore_ascii_case(&found[3]));
        let target = art.as_ref().map_or(file.target.as_str(), |found| found.get(2).map_or("", |name| name.as_str()));
        if art.is_none() && name.contains("__texture_") && story_category(&file.bundle, target).is_none() {
            atlas_files.push(file.relative.clone());
        }
        let item = PreviewItem {
            id: identity(&["image", &file.relative, target]),
            kind: ItemKind::Image,
            name: target.to_owned(),
            category: Some(category(target)),
            subject: subject(target),
            source: file.relative.clone(),
            bundle: file.bundle.clone(),
            ..Default::default()
        };
        recipes.insert(item.id.clone(), Recipe::Picture(*picture));
        items.push(item);
    }
    for at in texts {
        let file = &files[at];
        let id = identity(&["text", &file.relative]);
        recipes.insert(id.clone(), Recipe::Text(at));
        items.push(PreviewItem { id, kind: ItemKind::Text, name: file.target.clone(), source: file.relative.clone(), ..Default::default() });
    }
    atlas_files.sort();
    atlas_files.dedup();
    let (items, companions) = finish(items)?;
    let card_items = Some(card_items(&items));
    let list = Stored { items, bundles: Vec::new(), atlas_files, warnings: Vec::new(), card_items, companions };
    Some(Loose { list: Arc::new(list), files: files.to_vec(), recipes })
}

impl Loose {
    fn page(&self, folder: &Path, picture: Picture, is_page: bool) -> Page {
        let path = |at: usize| folder.join(self.files[at].relative.replace('/', "\\"));
        let (file, mask) = (path(picture.file), picture.mask.map(path));
        let from = json!({ "file": file, "mask": mask, "inferred": picture.is_guess });
        let target = self.files[picture.file].target.clone();
        Page { path: file, mask, mask_is_guess: picture.is_guess, is_page, target, from: Some(from) }
    }

    /// The bundle and the name in the game a model's settings are kept under.
    pub fn model(&self, id: &str) -> Option<(&str, &str, Role)> {
        let Recipe::Model { skeleton, role, .. } = self.recipes.get(id)? else { return None };
        let item = self.list.items.iter().find(|item| item.id == id)?;
        Some((&item.bundle, stem(&self.files[*skeleton].target), *role))
    }

    /// The files of an item where they lie now.
    pub fn files(&self, folder: &Path, id: &str, settings: ModelSettings) -> Option<ItemFiles> {
        Some(match self.recipes.get(id)? {
            Recipe::Text(at) => {
                let path = folder.join(self.files[*at].relative.replace('/', "\\"));
                let size = std::fs::metadata(&path).map_or(0, |stat| stat.len());
                ItemFiles { text: Some(path.to_string_lossy().into_owned()), size, ..Default::default() }
            }
            Recipe::Picture(picture) => ItemFiles { page: Some(self.page(folder, *picture, false)), ..Default::default() },
            Recipe::Model { skeleton, atlases, role } => {
                let path = |at: usize| folder.join(self.files[at].relative.replace('/', "\\"));
                let atlases = atlases.iter().map(|(atlas, pages)| AtlasFiles {
                    file: path(*atlas),
                    pages: pages.iter().map(|page| self.page(folder, *page, true)).collect(),
                });
                let parts = ModelFiles { skeleton: path(*skeleton), atlases: atlases.collect(), role: Some(*role), settings };
                ItemFiles { parts: Some(Arc::new(parts)), ..Default::default() }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Compares lists with those the tools gave for the same files. `QAQR_LISTINGS` names a file
    /// with one answer in each line: `files` beside the fields of `preview-index`.
    #[test]
    #[ignore = "needs answers of the tools"]
    fn lists_are_those_of_the_tools() {
        let text = std::fs::read_to_string(std::env::var("QAQR_LISTINGS").unwrap()).unwrap();
        let (mut same, mut left, mut other) = (0, 0, 0);
        for (line, answer) in text.lines().enumerate() {
            let answer: Value = serde_json::from_str(answer).unwrap();
            let file = |file: &Value| LooseFile {
                relative: file["relative"].as_str().unwrap().into(),
                target: file["target"].as_str().unwrap().into(),
                bundle: file["bundle"].as_str().unwrap().into(),
            };
            let files: Vec<_> = answer["files"].as_array().unwrap().iter().map(file).collect();
            let Some(own) = read(&files) else {
                left += 1;
                continue;
            };
            let plain = |item: &PreviewItem| {
                json!([item.id, item.kind, item.name, item.category, item.role, item.subject, item.source, item.bundle, item.stage, item.special, item.companion_of])
            };
            let items = |list: &Value| -> Vec<Value> {
                let list: Vec<PreviewItem> = serde_json::from_value(list.clone()).unwrap_or_default();
                list.iter().map(plain).collect()
            };
            let ours = (own.list.items.iter().map(plain).collect::<Vec<_>>(), own.list.companions.iter().map(plain).collect::<Vec<_>>());
            let theirs = (items(&answer["items"]), items(&answer["companions"]));
            let extra = (json!(own.list.atlas_files), json!(own.list.card_items));
            if ours == theirs && extra == (answer["atlasFiles"].clone(), answer["cardItems"].clone()) {
                same += 1;
            } else {
                other += 1;
                if other <= 5 {
                    let first = ours.0.iter().zip(&theirs.0).find(|(a, b)| a != b);
                    println!("line {line}: {} and {} items, first difference {first:?}, {extra:?} {} {}", ours.0.len(), theirs.0.len(), answer["atlasFiles"], answer["cardItems"]);
                }
            }
        }
        println!("{same} the same, {other} other, {left} left to the tools");
        assert_eq!(other, 0);
    }
}
