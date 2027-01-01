//! What the folders and characters EFMR reports are called here: whose Mod it is, its name and the part of it, and the
//! character behind a name in the game's files.

use crate::{characters::shelves, i18n, prelude::*};

/// Every operator by the name in the game's files, then in the library and in English. EFF and Better Endfield have the
/// same pairs from the game's own tables. One that is missing shows under the name of the files.
#[rustfmt::skip]
const CHARACTERS: [(&str, &str, &str); 38] = [
    ("chr_0003_endminf", "女管理员", "Endministrator (female)"), ("chr_0002_endminm", "男管理员", "Endministrator (male)"),
    ("chr_0004_pelica", "佩丽卡", "Perlica"), ("chr_0005_chen", "陈千语", "Chen Qianyu"),
    ("chr_0006_wolfgd", "狼卫", "Wulfgard"), ("chr_0007_ikut", "弧光", "Arclight"), ("chr_0009_azrila", "余烬", "Ember"),
    ("chr_0011_seraph", "赛希", "Xaihi"), ("chr_0012_avywen", "艾维文娜", "Avywenna"),
    ("chr_0013_aglina", "洁尔佩塔", "Gilberta"), ("chr_0014_aurora", "昼雪", "Snowshine"),
    ("chr_0015_lifeng", "黎风", "Lifeng"), ("chr_0016_laevat", "莱万汀", "Laevatain"), ("chr_0017_yvonne", "伊冯", "Yvonne"),
    ("chr_0018_dapan", "大潘", "Da Pan"), ("chr_0019_karin", "秋栗", "Akekuri"), ("chr_0020_meurs", "卡契尔", "Catcher"),
    ("chr_0021_whiten", "埃特拉", "Estella"), ("chr_0022_bounda", "萤石", "Fluorite"), ("chr_0023_antal", "安塔尔", "Antal"),
    ("chr_0024_deepfin", "阿列什", "Alesh"), ("chr_0025_ardelia", "艾尔黛拉", "Ardelia"),
    ("chr_0026_lastrite", "别礼", "Last Rite"), ("chr_0027_tangtang", "汤汤", "Tangtang"), ("chr_0028_wulfa", "洛茜", "Rossi"),
    ("chr_0029_pograni", "骏卫", "Pogranichnik"), ("chr_0030_zhuangfy", "庄方宜", "Zhuang Fangyi"),
    ("chr_0031_mifu", "弭弗", "Mi Fu"), ("chr_0032_lizhiyan", "诀", "Arcane"), ("chr_0033_camille", "卡繆", "Camille"),
    ("chr_0034_typhoea", "提弗洛斯", "Typhoeus"), ("chr_0035_liino", "梨诺", "Liino"), ("chr_0036_jsspsi", "祀", "Si"),
    ("chr_0037_minghe", "明河", "Argent Flow"), ("chr_0038_purrche", "噗切娜", "Purrchena"),
    ("chr_0039_mimino", "米米诺", "Mimino"), ("chr_0040_sweetpie", "小刻", "Kay"), ("chr_9000_endmin", "管理员", "Endministrator"),
];
/// Stands for either administrator and is nobody by itself.
const EITHER: &str = "chr_9000_endmin";

const fn called(character: &(&'static str, &'static str, &'static str), english: bool) -> &'static str {
    if english { character.2 } else { character.1 }
}

fn is_english() -> bool {
    i18n::language() != i18n::DEFAULT_LANGUAGE
}

/// Who a name in the game's files stands for, also that of one of the character's models.
pub fn character_name(name: &str) -> Option<&'static str> {
    // The number belongs to one character alone.
    let character = CHARACTERS.iter().find(|(known, ..)| name.starts_with(known))?;
    Some(called(character, is_english()))
}

/// Everybody who can be chosen, by the name in the files and here.
pub fn characters() -> impl Iterator<Item = (&'static str, &'static str)> {
    let english = is_english();
    CHARACTERS.iter().filter(|(name, ..)| *name != EITHER).map(move |character| (character.0, called(character, english)))
}

/// The place of a folder with scripts.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct ModName {
    /// The character or what else the Mod is for. Empty for a script that lies in the library by itself.
    pub item: String,
    pub name: String,
    /// The folder inside of the Mod, for one of several. Usually empty.
    pub part: String,
}

/// The library as it was when this was made.
#[derive(Clone, Debug, Default)]
pub struct ModNames {
    sorted: bool,
    /// Where the items are, relative to the library in lower case, and their names.
    items: Vec<(String, String)>,
}

impl ModNames {
    /// `root` is EFMR's folder.
    pub fn new(root: &Path) -> Self {
        let library = root.join("Mods");
        let place = |path: &Path| path.strip_prefix(&library).unwrap_or(path).to_string_lossy().to_lowercase();
        let items = shelves::items(&library).unwrap_or_default();
        Self { sorted: shelves::is_sorted(&library), items: items.into_iter().map(|item| (place(&item.root), item.name)).collect() }
    }

    /// Nothing for a folder outside of the library, which belongs to EFMR itself.
    pub fn of(&self, path: &str) -> Option<ModName> {
        let levels: Vec<&str> = path.split(['\\', '/']).filter(|level| !level.is_empty()).collect();
        let (first, levels) = levels.split_first()?;
        if !first.eq_ignore_ascii_case("mods") {
            return None;
        }
        let depth = shelves::mod_depth(levels, self.sorted);
        if levels.len() < depth {
            // A script without a place, or an item that is one Mod itself.
            let (name, above) = levels.split_last()?;
            return Some(ModName { item: above.last().map(|item| (*item).to_owned()).unwrap_or_default(), name: (*name).to_owned(), part: String::new() });
        }
        let place = levels[..depth - 1].join("\\").to_lowercase();
        let known = self.items.iter().find(|(known, _)| *known == place).map(|(_, name)| name.clone());
        Some(ModName {
            item: known.unwrap_or_else(|| levels[depth - 2].to_owned()),
            name: levels[depth - 1].to_owned(),
            part: levels[depth..].join(" / "),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn characters_are_called_as_in_the_library() {
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../runtime-resources/games/endfield/character-config.json");
        let config: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        let roster: Vec<&str> = config["defaultCharacters"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        for (name, called) in characters().skip(2) {
            assert!(roster.contains(&called), "{name} {called}");
        }
        let missing = roster.iter().filter(|name| !characters().any(|(_, known)| known == **name));
        assert_eq!(missing.copied().collect::<Vec<_>>(), ["男主", "女主", "NPC", "大世界", "UI", "功能", "武器"]);
        for (name, expected) in [
            ("chr_0005_chen_postmodel", Some("陈千语")),
            ("chr_0003_endminfink_postmodel", Some("女管理员")),
            ("chr_9000_endmin", Some("管理员")),
            ("npc_guide", None),
        ] {
            assert_eq!(character_name(name), expected, "{name}");
        }
    }

    #[test]
    fn folders_are_named_as_the_library_does() {
        let folder = tempfile::tempdir().unwrap();
        for path in ["Mods/角色/黎风/Red Coat/Shoes", "Mods/_武器_/剑/宏愿/Ink"] {
            std::fs::create_dir_all(folder.path().join(path)).unwrap();
        }
        let named = |names: &ModNames, path: &str| names.of(path).map(|name| [name.item, name.name, name.part].join("|"));
        let flat = ModNames { sorted: false, items: Vec::new() };
        assert_eq!(named(&flat, "Mods\\黎风\\Red Coat").as_deref(), Some("黎风|Red Coat|"));
        std::fs::write(folder.path().join("Mods/.qaqr-layout.json"), r#"{"version":3}"#).unwrap();
        let names = ModNames::new(folder.path());
        for (path, expected) in [
            ("Mods\\角色\\黎风\\Red Coat", Some("黎风|Red Coat|")),
            ("Mods\\角色\\黎风\\Red Coat\\Shoes\\High", Some("黎风|Red Coat|Shoes / High")),
            ("mods/_武器_/剑/宏愿/Ink", Some("宏愿|Ink|")),
            ("Mods\\gone\\who\\Coat", Some("who|Coat|")),
            ("Mods\\alone.ini", Some("|alone.ini|")),
            ("Core\\EFMI", None),
        ] {
            assert_eq!(named(&names, path).as_deref(), expected, "{path}");
        }
    }
}
