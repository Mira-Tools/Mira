//! Mods that are not used, or not whole, with the reason. Whatever found it out: reading the
//! library, a build, a patch, the check after a game update, or an import.

use std::{
    collections::{BTreeMap, HashMap},
    fs,
};

use super::{
    causes::{self, Cause},
    files, filing,
    layout::{self, ModName, write_new},
    plan::Plan,
    service::{self, SkippedMod},
    skeletons,
    upkeep::{DISPLACED, Displaced},
};
use crate::{mods::store, prelude::*};

/// How many Mods need attention, after that may have changed.
pub static PROBLEMS_CHANGED: Topic<usize> = Topic::new();

/// Why an import could not be converted, or how much of it was left out.
pub(super) const IMPORT_ISSUE: &str = "arknights-import-issue";
/// How long the list says that a version was switched off for another one.
const DISPLACED_DAYS: i64 = 7;
/// What builds and checks said, in the data folder.
const FINDINGS: &str = "mod-findings.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProblemKind {
    /// The folder or its list of resources cannot be read.
    Unreadable,
    /// It still holds the author's game bundle.
    Unconverted,
    /// Nothing in it that the game could load.
    Empty,
    /// Two of its files are for one resource.
    Collision,
    /// The tools could not read one of its files.
    Damaged,
    /// The game has no place for it, or several.
    NoPlace,
    /// Another enabled Mod replaces the same with something else.
    Rival,
    /// Used, but for a bundle whose original in the game is damaged.
    GameFile,
    /// Something of the package was not converted.
    Import,
    /// Used, with the game's own pictures for effects that an update took out. For information.
    Adapted,
    /// Used, with animations that are not those the game plays. For information.
    Animations,
}

/// What helps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProblemAction {
    /// Look at its page and choose another version.
    Open,
    /// The analysis, which can write a repaired or converted copy.
    Tools,
    /// The launcher of the game repairs its files.
    OfficialLauncher,
    None,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    pub version: ModName,
    pub kind: ProblemKind,
    pub reason: String,
    /// What helps, in words. Empty where the reason says it.
    pub step: String,
    pub files: Vec<String>,
    pub action: ProblemAction,
    pub enabled: bool,
}

impl ProblemKind {
    pub fn needs_attention(self) -> bool {
        !matches!(self, Self::Adapted | Self::Animations)
    }

    /// Switching it off helps: it is not used anyway, or in the way of another.
    pub fn is_of_the_mod(self) -> bool {
        self.needs_attention() && self != Self::GameFile
    }

    fn of_cause(code: &str) -> Self {
        match code {
            causes::UNBOUND | causes::AMBIGUOUS => Self::NoPlace,
            causes::CONFLICT => Self::Rival,
            causes::GAME_FILE_DAMAGED => Self::GameFile,
            _ => Self::Damaged,
        }
    }

    fn action(self) -> ProblemAction {
        match self {
            Self::Unreadable | Self::Empty | Self::NoPlace | Self::Rival => ProblemAction::Open,
            Self::GameFile => ProblemAction::OfficialLauncher,
            Self::Unconverted | Self::Collision | Self::Damaged | Self::Import => ProblemAction::Tools,
            Self::Adapted | Self::Animations => ProblemAction::None,
        }
    }

    fn of_code(code: Option<&str>) -> Self {
        match code {
            Some(files::UNCONVERTED) => Self::Unconverted,
            Some(files::NO_RESOURCES) => Self::Empty,
            Some(files::COLLISION) => Self::Collision,
            _ => Self::Unreadable,
        }
    }
}

/// What the tools said about one Mod, as long as its files stay as they were then.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Finding {
    /// Nothing for a Mod that only does without some effects.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    code: Option<String>,
    names: Vec<String>,
    /// The digests of what it supplied.
    shares: BTreeMap<String, String>,
}

impl Finding {
    /// Kind, reason and step.
    fn describe(&self) -> (ProblemKind, String, String) {
        match &self.code {
            Some(code) => {
                let cause = Cause::of_value(&json!({ "code": code }));
                let cause = Cause { names: self.names.clone(), ..cause };
                (ProblemKind::of_cause(cause.code), cause.reason(), cause.step())
            }
            None => {
                let names = self.names.join(&t!("common.listSeparator"));
                (ProblemKind::Adapted, t!("desktop.arknights.problems.adapted", files = names), String::new())
            }
        }
    }
}

fn texts(value: Option<&Value>) -> Vec<String> {
    value.and_then(|value| Vec::deserialize(value).ok()).unwrap_or_default()
}

type Findings = BTreeMap<String, Finding>;

fn read_findings() -> Findings {
    let file = service::paths().root.join(FINDINGS);
    fs::read(file).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

/// Keeps what a build, a patch or a check said. `whole` answers cover every Mod of the plan and
/// replace what was known; a patch only adds.
pub(super) fn record(plan: &Plan, skipped: &[SkippedMod], adapted: &Value, whole: bool) {
    let before = read_findings();
    let mut said = Findings::new();
    let mut add = |id: &str, code: Option<&str>, names: Vec<String>| {
        let Some(supply) = plan.supply(id) else { return };
        let damaged = code == Some(causes::GAME_FILE_DAMAGED);
        match said.get_mut(id) {
            // A row for each bundle.
            Some(known) if damaged && known.code.as_deref() == code => known.names.extend(names),
            // What keeps the whole Mod out says more.
            Some(known) if damaged && known.code.is_some() => {}
            _ => {
                let code = code.map(str::to_owned);
                said.insert(id.to_owned(), Finding { code, names, shares: supply.shares.clone() });
            }
        }
    };
    for item in adapted.as_array().into_iter().flatten() {
        add(item["mod"].as_str().unwrap_or_default(), None, texts(item.get("left")));
    }
    for item in skipped {
        let Cause { code, names } = item.cause();
        add(&item.r#mod, Some(code), names);
    }
    let mut findings = if whole { Findings::new() } else { before.clone() };
    findings.extend(said);
    if findings != before {
        for item in skipped {
            causes::log(&json!(item));
        }
        let file = service::paths().root.join(FINDINGS);
        let saved = serde_json::to_string(&findings).map_err(Error::from).and_then(|text| write_new(&file, &text));
        if let Err(error) = saved {
            warn!("Arknights findings: {error:#}");
        }
        announce();
    }
}

/// Counts again on a thread of its own and tells whoever shows the number.
pub(super) fn announce() {
    task::detach("arknights-problems", || {
        PROBLEMS_CHANGED.emit(needing_attention(&list()));
    });
}

/// How many of them are more than information.
pub fn needing_attention(problems: &[Problem]) -> usize {
    problems.iter().filter(|problem| problem.kind.needs_attention()).count()
}

/// Everything there is to say now, what needs attention first.
pub fn list() -> Vec<Problem> {
    let library = service::paths().library;
    let mut found = Vec::new();
    let mut add = |folder: &Path, kind: ProblemKind, files: Vec<String>, (reason, step): (String, String), enabled| {
        if let Some(own) = layout::identify(&library, folder) {
            found.push(Problem { version: own.name, kind, reason, step, files, action: kind.action(), enabled });
        }
    };
    if let Ok(plan) = service::current_plan() {
        for refused in &plan.refused {
            add(
                &refused.entry.path,
                ProblemKind::of_code(refused.code),
                Vec::new(),
                (refused.reason.clone(), String::new()),
                true,
            );
        }
        let findings = read_findings();
        for supply in &plan.mods {
            // A Mod whose files changed since is looked at again by the next build.
            if let Some(finding) = findings.get(&supply.id).filter(|finding| finding.shares == supply.shares) {
                let (kind, reason, step) = finding.describe();
                add(&supply.entry.path, kind, finding.names.clone(), (reason, step), true);
            }
        }
        for (id, differences) in skeletons::differences(&plan) {
            if let Some(supply) = plan.supply(&id) {
                add(
                    &supply.entry.path,
                    ProblemKind::Animations,
                    Vec::new(),
                    (differences.join("\n"), String::new()),
                    true,
                );
            }
        }
    }
    let issues = filing::all_values(IMPORT_ISSUE).unwrap_or_default();
    let displaced = filing::all_values(DISPLACED).unwrap_or_default();
    if !issues.is_empty() || !displaced.is_empty() {
        let since = chrono::Utc::now().timestamp_millis() - DISPLACED_DAYS * 86_400_000;
        let versions = layout::all_versions(&library).unwrap_or_default();
        for version in versions {
            if let Some(issue) = issues.get(&store::owner(&version.path)).filter(|issue| !issue.is_empty()) {
                add(&version.path, ProblemKind::Import, Vec::new(), (issue.clone(), String::new()), version.enabled);
            }
            let known = displaced.get(&store::owner(&version.path)).filter(|_| !version.enabled);
            let known = known.and_then(|known| serde_json::from_str::<Displaced>(known).ok());
            if let Some(known) = known.filter(|known| known.at > since) {
                let reason = t!("desktop.arknights.problems.displaced", name = known.by);
                add(&version.path, ProblemKind::Rival, Vec::new(), (reason, String::new()), false);
            }
        }
    }
    // The same Mod once, by what weighs most.
    found.sort_by(|left, right| (left.kind, left.version.id()).cmp(&(right.kind, right.version.id())));
    let mut seen = std::collections::HashSet::new();
    found.retain(|problem| seen.insert(problem.version.id()));
    found.sort_by_key(|problem| (!problem.kind.needs_attention(), !problem.enabled));
    found
}

/// The names of Mods by their ids in builds.
pub(super) fn names(plan: &Plan) -> HashMap<&str, &str> {
    let mods = plan.mods.iter().map(|supply| (supply.id.as_str(), supply.entry.name.as_str()));
    mods.chain(plan.refused.iter().map(|refused| (refused.id.as_str(), refused.entry.name.as_str()))).collect()
}
