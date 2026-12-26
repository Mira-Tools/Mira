//! Recognise a package before checking names in a loader's library.

use std::{fs::File, io::Read};

use super::folder::Folder;
use crate::{
    games::{
        definitions::ENDFIELD,
        endfield::{better, eff},
    },
    prelude::*,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Framework {
    #[default]
    Unknown,
    Efmr,
    Efmi,
    Eff,
    Bem,
    /// Only split automatically when every non-empty folder is a recognisable package.
    Mixed { separate: bool },
}

impl Framework {
    pub fn loader(self) -> &'static str {
        match self {
            Self::Unknown | Self::Mixed { .. } => "",
            Self::Efmr => "efmr",
            Self::Efmi => "efmi",
            Self::Eff => "eff",
            Self::Bem => better::ID,
        }
    }

    pub(super) fn single_loader(self) -> Result<&'static str> {
        ensure!(!matches!(self, Self::Mixed { .. }), t!("desktop.import.mixedPackage"));
        Ok(self.loader())
    }

    fn merge(self, other: Self) -> Self {
        match (self, other) {
            (Self::Unknown, found) | (found, Self::Unknown) => found,
            (a, b) if a == b => a,
            _ => Self::Mixed { separate: false },
        }
    }

    pub(super) fn detect(game_id: &str, folder: &Folder) -> Self {
        if game_id != ENDFIELD {
            return Self::Unknown;
        }
        if folder.path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("bem")) && folder.path.is_file() {
            return Self::Bem;
        }
        Self::endfield(folder, false)
    }

    fn endfield(folder: &Folder, native: bool) -> Self {
        let mut here = Self::Unknown;
        let mut legacy = false;
        for name in folder.files().iter().filter(|name| !name.starts_with('.')) {
            let ext = Path::new(name).extension().unwrap_or_default();
            if name.eq_ignore_ascii_case("ef-vulkan.mod")
                || ["efvk", "vkini", "efpart"].iter().any(|kind| ext.eq_ignore_ascii_case(kind))
            {
                here = here.merge(Self::Efmr);
            } else if ext.eq_ignore_ascii_case("bem") {
                // The BEM service checks the header, resources and package conflicts before adoption.
                here = here.merge(Self::Bem);
            } else {
                let manifest = eff::is_manifest_name(name);
                if !manifest && (native || legacy || here != Self::Unknown || !ext.eq_ignore_ascii_case("ini")) {
                    continue;
                }
                let script = script_type(&folder.path.join(name), manifest);
                if script == Self::Eff {
                    here = here.merge(script);
                }
                legacy |= script == Self::Efmi;
            }
        }
        // A native package can ship fallback INIs beside its entries or in subfolders.
        // Only independent sibling packages are candidates for splitting.
        let native = native || here == Self::Efmr;
        let mut separate = here == Self::Unknown && !legacy;
        let mut children = Self::Unknown;
        for child in folder.visible_folders() {
            if child.name().eq_ignore_ascii_case("__MACOSX") {
                separate = false;
                continue;
            }
            let found = Self::endfield(child, native);
            if found.loader().is_empty() && child.has_files() {
                separate = false;
            }
            children = children.merge(found);
        }
        let found = here.merge(children);
        match found {
            Self::Mixed { .. } => Self::Mixed { separate },
            Self::Unknown if legacy && !native => Self::Efmi,
            Self::Eff | Self::Bem if legacy && !native && here == Self::Unknown => Self::Mixed { separate: false },
            _ => found,
        }
    }
}

/// Read only the leading script declarations. Ordinary settings and shared [Present] or
/// [Constants] sections alone cannot distinguish the two primary loaders.
fn script_type(path: &Path, manifest: bool) -> Framework {
    let mut bytes = Vec::new();
    let Ok(file) = File::open(path) else { return Framework::Unknown };
    if file.take(64 * 1024).read_to_end(&mut bytes).is_err() {
        return Framework::Unknown;
    }
    let text = String::from_utf8_lossy(&bytes);
    if manifest && eff::parse_mod_ini(&text).format.is_some() {
        return Framework::Eff;
    }
    let text = text.to_ascii_lowercase();
    for line in text.trim_start_matches('\u{feff}').lines() {
        let code = line.split([';', '#']).next().unwrap_or_default().trim();
        if code.contains(r"\efmi\")
            || code.contains(r"\efmiv1\")
            || code.split_once('=').is_some_and(|(key, value)| {
                key.trim() == "namespace" && matches!(value.trim(), "efmi" | "efmiv1")
            })
            || code.strip_prefix('[').and_then(|s| s.strip_suffix(']')).is_some_and(|section| {
                ["textureoverride", "shaderoverride", "shaderregex"].iter().any(|prefix| section.starts_with(prefix))
            })
        {
            return Framework::Efmi;
        }
    }
    Framework::Unknown
}
