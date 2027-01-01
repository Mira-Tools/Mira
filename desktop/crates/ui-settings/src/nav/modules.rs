//! Which pages there are and how they are grouped.
//!
//! A game's settings are peer modules: the game itself, its picture and its Mod loaders. Endfield
//! has four loaders. A module that names a `loader` belongs to it and is folded away while the
//! loader is not in use. Page ids are stable, links from other pages use them.

use qaqr_core::{api::games::GameInfo, t};
use qaqr_ui::prelude::Lucide;

#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub id: &'static str,
    pub icon: Lucide,
    pub label: String,
    /// The label, or with the loader's name when the label alone does not say whose page it is.
    pub title: String,
    /// Additional rows specific to this game on a shared page.
    pub search: &'static [&'static str],
    /// Only shown in developer mode.
    pub for_developers: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Module {
    pub id: &'static str,
    pub label: String,
    /// The loader this module belongs to, when the game has others beside it.
    pub loader: Option<&'static str>,
    pub pages: Vec<Page>,
}

fn page(id: &'static str, icon: Lucide, label: impl Into<String>) -> Page {
    let label = label.into();
    Page { id, icon, title: label.clone(), label, search: &[], for_developers: false }
}

fn module(id: &'static str, label: impl Into<String>, pages: Vec<Page>) -> Module {
    Module { id, label: label.into(), loader: None, pages }
}

/// How the manager looks and behaves, then what it keeps and how to look after it.
pub fn general() -> Vec<Module> {
    vec![
        module(
            "app",
            t!("settings.scope.general"),
            vec![
                page("general", Lucide::SlidersHorizontal, t!("settings.categories.basics")),
                page("appearance", Lucide::Palette, t!("settings.categories.appearance")),
                page("shortcuts", Lucide::PictureInPicture2, t!("settings.categories.overlay")),
            ],
        ),
        module(
            "upkeep",
            t!("settings.scope.upkeep"),
            vec![
                page("persist", Lucide::Database, t!("settings.categories.persist")),
                page("capabilities", Lucide::ListChecks, t!("capabilities.title")),
                page("logs", Lucide::ScrollText, t!("settings.logs.title")),
                page("maintenance", Lucide::Wrench, t!("settings.categories.maintenance")),
                page("about", Lucide::Info, t!("settings.categories.about")),
            ],
        ),
    ]
}

/// The importer a game's Mods are made for.
fn importer(game_id: &str) -> Option<&'static str> {
    Some(match game_id {
        "endfield" => "EFMI",
        "genshin-impact" => "GIMI",
        "zzz" => "ZZMI",
        "wuthering-waves" => "WWMI",
        "honkai-star-rail" => "SRMI",
        _ => return None,
    })
}

/// The Mod loader the second module of a game is named after.
pub fn loader_name(game_id: &str) -> String {
    match game_id {
        "azur-promilia" => "APMI".into(),
        "arknights" => "Arknights Loader".into(),
        _ => importer(game_id).map_or_else(|| t!("settings.game.loaderModule"), str::to_owned),
    }
}

pub fn of_game(game_id: &str) -> Vec<Module> {
    let pak = matches!(game_id, "neverness-to-everness" | "silver-palace");
    let endfield = game_id == "endfield";
    let arknights = game_id == "arknights";
    let promilia = game_id == "azur-promilia";
    let overview = |id, loader: &str| Page {
        title: loader.to_owned(),
        ..page(id, Lucide::LayoutGrid, t!("settings.game.overview"))
    };
    let hotkeys = |id, loader: &str| {
        let label = t!("settings.game.hotkeys");
        Page { title: format!("{loader} {label}"), ..page(id, Lucide::Keyboard, label) }
    };
    let mut modules = Vec::new();

    let mut game = vec![page("game-paths", Lucide::Folder, t!("settings.game.pathAndUpdate"))];
    if qaqr_core::api::games::supports_steam_bridge(game_id) {
        game.push(page("steam-bridge", Lucide::Link, t!("settings.game.steamBridge")));
    }
    let mut controllers = page("controllers", Lucide::Gamepad2, t!("desktop.controllers.title"));
    if game_id == "silver-palace" {
        controllers.search = &["desktop.controllers.ds", "desktop.controllers.edge"];
    }
    game.push(controllers);
    modules.push(module("game", t!("settings.game.gameModule"), game));

    // Arknights is 2D: nothing for DLSS to work on, and it has a sharpening of its own. NVIDIA has no
    // profile of Azur Promilia. Asset bundles and Pak files hold no loose textures a loader uploads.
    let mut picture = Vec::new();
    if arknights {
        picture.push(page("arknights-quality", Lucide::Hd, t!("arknights.settings.quality")));
    } else if !promilia {
        picture.push(page("enhance", Lucide::Sparkles, t!("settings.enhance.title")));
    }
    if endfield {
        picture.push(page("endfield-hdr", Lucide::Sun, "HDR"));
    }
    if game_id == "wuthering-waves" {
        picture.push(page("wuwa-tuning", Lucide::Monitor, t!("settings.game.rendering")));
    }
    if !arknights && !pak {
        picture.push(page("texture-memory", Lucide::MemoryStick, t!("settings.textures.page")));
    }
    if !picture.is_empty() {
        modules.push(module("picture", t!("settings.game.pictureModule"), picture));
    }

    if endfield {
        modules.push(Module {
            loader: Some("efmr"),
            ..module(
                "efmr",
                "EFMR",
                vec![
                    overview("efmr", "EFMR"),
                    page("efmr-native", Lucide::Shirt, t!("settings.efmr.pages.mods")),
                    page("efmr-view", Lucide::Monitor, t!("settings.efmr.pages.view")),
                    page("efmr-characters", Lucide::UserRound, t!("desktop.efmr.characters.page")),
                    page("efmr-camera", Lucide::Camera, t!("settings.efmr.pages.camera")),
                    page("efmr-motion", Lucide::Music, t!("desktop.efmr.motion.page")),
                    page("efmr-controllers", Lucide::Gamepad2, t!("desktop.controllers.title")),
                    hotkeys("efmr-hotkeys", "EFMR"),
                    page("efmr-diagnostics", Lucide::Activity, t!("desktop.efmr.diagnostics.title")),
                ],
            )
        });
    }
    if game_id == "silver-palace" {
        let spf = |id, icon, name: &str| page(id, icon, t!(format!("desktop.spf.pages.{name}")));
        modules.push(module(
            "pak",
            t!("desktop.spf.module"),
            vec![
                overview("pak", "Pak"),
                spf("spf-view", Lucide::Monitor, "view"),
                spf("spf-camera", Lucide::Camera, "camera"),
                spf("spf-motion", Lucide::Music, "motion"),
                spf("spf-world", Lucide::CloudSun, "world"),
                spf("spf-squad", Lucide::Users, "squad"),
                spf("spf-skins", Lucide::Shirt, "skins"),
                spf("spf-stage", Lucide::Theater, "stage"),
                hotkeys("spf-hotkeys", "SPF"),
                spf("spf-panel", Lucide::PanelsTopLeft, "panel"),
                spf("spf-diagnostics", Lucide::Activity, "diagnostics"),
                Page { for_developers: true, ..spf("spf-inspect", Lucide::ScanSearch, "inspect") },
            ],
        ));
    } else if pak {
        modules.push(module("pak", "Pak", vec![overview("pak", "Pak")]));
    } else if promilia {
        let resources = page("engine-resources", Lucide::Layers, t!("desktop.engine.pages.resources"));
        let matches = page("engine-matches", Lucide::SearchCheck, t!("desktop.engine.pages.matches"));
        let keys = hotkeys("loader-hotkeys", "APMI");
        modules.push(module("apmi", "APMI", vec![overview("apmi", "APMI"), resources, matches, keys]));
    } else {
        let name = loader_name(game_id);
        let engine = |id, icon, name: &str| page(id, icon, t!(format!("desktop.engine.pages.{name}")));
        let mut loader = vec![overview("loader-overview", &name)];
        if importer(game_id).is_some() {
            loader.push(page("loader-components", Lucide::Package, t!("settings.game.components")));
            if game_id == "wuthering-waves" {
                loader.push(engine("engine-view", Lucide::Palette, "view"));
                loader.push(engine("engine-game", Lucide::CloudSun, "game"));
                loader.push(engine("engine-camera", Lucide::Camera, "camera"));
                loader.push(engine("engine-motion", Lucide::Music, "motion"));
            }
            loader.push(engine("engine-resources", Lucide::Layers, "resources"));
            loader.push(engine("engine-matches", Lucide::SearchCheck, "matches"));
            loader.push(hotkeys("loader-hotkeys", &name));
        }
        if game_id == "genshin-impact" {
            loader.push(page("genshin-anticrash", Lucide::Shield, t!("settings.game.antiError")));
            loader.push(page("genshin-compatibility", Lucide::Activity, t!("settings.game.compatibility")));
        }
        if arknights {
            loader.push(hotkeys("arknights-hotkeys", &name));
            loader.push(page("arknights-input", Lucide::MousePointer2, t!("arknights.settings.input")));
        }
        modules.push(Module { loader: endfield.then_some("efmi"), ..module("loader", name, loader) });
    }
    if endfield {
        modules.push(Module {
            loader: Some("eff"),
            ..module("eff", "EFF", vec![overview("eff", "EFF"), hotkeys("eff-hotkeys", "EFF")])
        });
        modules.push(Module {
            loader: Some("be"),
            ..module("be", "BEM", vec![overview("be", "BEM")])
        });
    }
    modules
}

/// The modules without the pages that only developers see.
pub fn for_players(mut modules: Vec<Module>) -> Vec<Module> {
    modules.iter_mut().for_each(|module| module.pages.retain(|page| !page.for_developers));
    modules
}

/// Where the content of a page that became part of another one went. A remembered or linked id
/// still opens it.
pub fn resolve(id: &str) -> &str {
    match id {
        "steam" => "steam-bridge",
        "game-updates" => "game-paths",
        "efmi-vulkan" | "wuwa-dx12" => "loader-components",
        "efmi-native" => "efmr-native",
        "eff-components" => "eff",
        "arknights-tools" => "loader-overview",
        id => id,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoaderState {
    Enabled,
    Disabled,
    Missing,
}

impl LoaderState {
    /// Whether the loader of a module is in use. `None` for a module that is not about one of
    /// several loaders; a loader the game does not list is not installed.
    pub fn of(game: Option<&GameInfo>, module: &Module) -> Option<Self> {
        let id = module.loader?;
        let loader = game.and_then(|game| game.mod_loaders.iter().find(|loader| loader.id == id));
        Some(match loader {
            Some(loader) if loader.enabled => Self::Enabled,
            Some(_) => Self::Disabled,
            None => Self::Missing,
        })
    }

    pub fn label(self) -> String {
        t!(match self {
            Self::Enabled => "settings.loaders.states.enabled",
            Self::Disabled => "settings.loaders.states.disabled",
            Self::Missing => "settings.loaders.states.missing",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAMES: [&str; 9] = [
        "endfield",
        "arknights",
        "genshin-impact",
        "zzz",
        "wuthering-waves",
        "honkai-star-rail",
        "neverness-to-everness",
        "silver-palace",
        "azur-promilia",
    ];

    fn ids(modules: &[Module]) -> Vec<&'static str> {
        modules.iter().flat_map(|module| module.pages.iter().map(|page| page.id)).collect()
    }

    #[test]
    fn every_page_is_listed_once_and_has_a_name() {
        for game in GAMES {
            let modules = of_game(game);
            let mut seen = ids(&modules);
            let count = seen.len();
            seen.sort_unstable();
            seen.dedup();
            assert_eq!(seen.len(), count, "{game}");
            for page in modules.iter().flat_map(|module| &module.pages) {
                assert!(!page.label.contains('.'), "{game}: {}", page.label);
            }
        }
        assert_eq!(ids(&general()).len(), 8);
    }

    #[test]
    fn games_have_the_pages_that_fit_them() {
        for id in GAMES {
            assert!(ids(&of_game(id)).contains(&"steam-bridge"), "{id}");
            assert!(ids(&of_game(id)).contains(&"controllers"), "{id}");
        }
        assert!(ids(&of_game("custom")).contains(&"controllers"));
        assert_eq!(
            ids(&of_game("endfield")),
            [
                "game-paths",
                "steam-bridge",
                "controllers",
                "enhance",
                "endfield-hdr",
                "texture-memory",
                "efmr",
                "efmr-native",
                "efmr-view",
                "efmr-characters",
                "efmr-camera",
                "efmr-motion",
                "efmr-controllers",
                "efmr-hotkeys",
                "efmr-diagnostics",
                "loader-overview",
                "loader-components",
                "engine-resources",
                "engine-matches",
                "loader-hotkeys",
                "eff",
                "eff-hotkeys",
                "be",
            ]
        );
        assert_eq!(
            ids(&of_game("arknights")),
            [
                "game-paths",
                "steam-bridge",
                "controllers",
                "arknights-quality",
                "loader-overview",
                "arknights-hotkeys",
                "arknights-input"
            ]
        );
        let own = [
            "game-paths",
            "steam-bridge",
            "controllers",
            "enhance",
            "pak",
            "spf-view",
            "spf-camera",
            "spf-motion",
            "spf-world",
            "spf-squad",
            "spf-skins",
            "spf-stage",
            "spf-hotkeys",
            "spf-panel",
            "spf-diagnostics",
        ];
        assert_eq!(ids(&for_players(of_game("silver-palace"))), own);
        assert_eq!(ids(&of_game("silver-palace"))[own.len()..], ["spf-inspect"]);
        assert_eq!(ids(&of_game("neverness-to-everness")).last(), Some(&"pak"));
        assert_eq!(ids(&of_game("azur-promilia")), [
            "game-paths",
            "steam-bridge",
            "controllers",
            "texture-memory",
            "apmi",
            "engine-resources",
            "engine-matches",
            "loader-hotkeys",
        ]);
        let of_wuwa = ids(&of_game("wuthering-waves"));
        let own = [
            "loader-components",
            "engine-view",
            "engine-game",
            "engine-camera",
            "engine-motion",
            "engine-resources",
            "engine-matches",
            "loader-hotkeys",
        ];
        assert!(of_wuwa.ends_with(&own) && !ids(&of_game("zzz")).contains(&"engine-view"));
        for old in ["efmi-vulkan", "efmi-native", "eff-components", "game-updates"] {
            assert!(ids(&of_game("endfield")).contains(&resolve(old)));
        }
    }
}
