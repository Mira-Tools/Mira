//! Every version in one list: its search, its filters and its order.

use std::{collections::HashMap, sync::Arc};

use super::listed::Tab;
use crate::{
    games::arknights::{
        appearance::LibraryMod,
        facts::{AllFacts, Facts},
        layout::{self, ModName},
        storage,
    },
    prelude::*,
    support::collate,
    view::search::{Searchable, normalize},
};

/// One version as a row.
#[derive(Clone, Debug)]
pub struct Row {
    pub owner: ModName,
    pub title: String,
    /// What it is of: the operator or the thing, and the part.
    pub place: String,
    pub package: String,
    pub tab: Tab,
    pub enabled: bool,
    /// The thing its small picture is asked for by.
    pub subject: String,
    /// The first part it holds, empty for one that holds none.
    pub part: String,
    /// How many parts it holds.
    pub parts: usize,
    /// Nothing until they were read.
    pub facts: Option<Arc<Facts>>,
    names: [Searchable; 2],
    other: String,
}

impl Row {
    pub fn new(game_mod: &LibraryMod, facts: Option<Arc<Facts>>) -> Self {
        let owner = ModName::new(&game_mod.character_name, &game_mod.mod_name);
        let title = match game_mod.display_name.as_str() {
            "" => layout::version_label(&owner.mod_name),
            name => name,
        };
        let part = layout::part_label(&owner.mod_name);
        // The folder of a category says only what its tab says.
        let place = if layout::is_category_folder(&owner.character_name) {
            part.clone()
        } else if part.is_empty() {
            owner.character_name.clone()
        } else {
            format!("{} · {part}", owner.character_name)
        };
        let package = game_mod.package_name.clone().unwrap_or_default();
        let other = [&place, &part, &package].map(|text| normalize(text)).join("\n");
        Self {
            names: [Searchable::new(&owner.character_name, []), Searchable::new(title, [])],
            title: title.to_owned(),
            tab: Tab::of_folder(&owner.character_name),
            enabled: game_mod.enabled,
            subject: game_mod.subjects.first().map(|subject| subject.key.clone()).unwrap_or_default(),
            part: game_mod.bundles.first().map(|part| part.key.clone()).unwrap_or_default(),
            parts: game_mod.bundles.len(),
            place,
            package,
            facts,
            owner,
            other,
        }
    }

    fn facts(&self) -> &Facts {
        static NONE: Facts = Facts {
            tags: Vec::new(),
            notes: String::new(),
            author: String::new(),
            source_url: String::new(),
            added_at: 0,
            used_at: None,
            size: 0,
            import: None,
            pinned: false,
        };
        self.facts.as_deref().unwrap_or(&NONE)
    }

    fn has(&self, text: &str) -> bool {
        let facts = self.facts();
        self.names.iter().any(|name| name.matches(text))
            || self.other.contains(text)
            || facts.tags.iter().any(|tag| normalize(tag).contains(text))
            || normalize(&facts.notes).contains(text)
            || normalize(&facts.author).contains(text)
    }
}

/// How a version is, as the search names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    InUse,
    NotInUse,
    /// Not in use, and never was as far as is known.
    Never,
    /// Not in use, and not for a long time.
    Idle,
    Problem,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Wanted {
    Text(String),
    Tag(String),
    Author(String),
    Source(String),
    Notes(String),
    Import(String),
    State(State),
}

/// What is typed into the search: words that all have to be found, with `-` before one that must
/// not be, and a field's name with a colon to look only there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    terms: Vec<(Wanted, bool)>,
}

impl Query {
    pub fn parse(text: &str) -> Self {
        let terms = words(text).into_iter().filter_map(|word| {
            let (word, not) = match word.strip_prefix(['-', '－']) {
                Some(rest) if !rest.is_empty() => (rest, true),
                _ => (word.as_str(), false),
            };
            Some((wanted(word)?, not))
        });
        Self { terms: terms.collect() }
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    /// The import whose versions are asked for.
    pub fn import(&self) -> Option<&str> {
        self.terms.iter().find_map(|(wanted, not)| match wanted {
            Wanted::Import(id) if !not => Some(id.as_str()),
            _ => None,
        })
    }

    fn allows(&self, row: &Row, has_problem: &impl Fn(&ModName) -> bool) -> bool {
        let facts = row.facts();
        self.terms.iter().all(|(wanted, not)| {
            let found = match wanted {
                Wanted::Text(text) => row.has(text),
                Wanted::Tag(tag) => facts.tags.iter().any(|own| normalize(own).contains(tag)),
                Wanted::Author(text) => normalize(&facts.author).contains(text),
                Wanted::Source(text) => {
                    facts.source_url.to_lowercase().contains(text) || row.package.to_lowercase().contains(text)
                }
                Wanted::Notes(text) => normalize(&facts.notes).contains(text),
                Wanted::Import(id) => facts.import.as_deref() == Some(id),
                Wanted::State(State::InUse) => row.enabled,
                Wanted::State(State::NotInUse) => !row.enabled,
                Wanted::State(State::Never) => !row.enabled && facts.used_at.is_none(),
                Wanted::State(State::Idle) => !row.enabled && facts.used_at.is_some_and(|time| time < storage::long_ago()),
                Wanted::State(State::Problem) => has_problem(&row.owner),
            };
            found != *not
        })
    }
}

/// Splits at spaces, apart from those within quotation marks.
fn words(text: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut quoted = false;
    for letter in text.chars() {
        match letter {
            '"' | '“' | '”' => quoted = !quoted,
            letter if letter.is_whitespace() && !quoted => words.push(String::new()),
            letter => words.last_mut().expect("one is always there").push(letter),
        }
    }
    words.retain(|word| !word.is_empty());
    words
}

fn wanted(word: &str) -> Option<Wanted> {
    let field = word.split_once([':', '：']).filter(|(_, value)| !value.is_empty());
    if let Some((field, value)) = field {
        let plain = || normalize(value);
        let found = match field.to_lowercase().as_str() {
            "标签" | "tag" => Wanted::Tag(plain()),
            "作者" | "author" => Wanted::Author(plain()),
            "来源" | "source" => Wanted::Source(value.to_lowercase()),
            "备注" | "note" | "notes" => Wanted::Notes(plain()),
            "导入" | "import" => Wanted::Import(value.to_owned()),
            "是" | "is" => Wanted::State(match value {
                "使用中" | "used" => State::InUse,
                "未使用" | "unused" => State::NotInUse,
                "从未使用" | "never" => State::Never,
                "很久没用" | "idle" => State::Idle,
                "有问题" | "problem" => State::Problem,
                _ => return None,
            }),
            // A colon of a name.
            _ => Wanted::Text(normalize(word)),
        };
        return Some(found);
    }
    let text = normalize(word);
    (!text.is_empty()).then_some(Wanted::Text(text))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Order {
    #[default]
    Added,
    Used,
    Name,
    Size,
}

impl Order {
    pub const ALL: [Self; 4] = [Self::Added, Self::Used, Self::Name, Self::Size];
}

/// Which versions are listed, apart from the search.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    pub tab: Tab,
    pub state: Option<State>,
    pub tag: Option<String>,
}

/// The rows of the library. The facts come later and are given again then.
pub fn rows(mods: &[Arc<LibraryMod>], facts: &HashMap<ModName, Arc<Facts>>) -> Vec<Arc<Row>> {
    let make = |game_mod: &Arc<LibraryMod>| {
        let facts = facts.get(&ModName::new(&game_mod.character_name, &game_mod.mod_name)).cloned();
        Arc::new(Row::new(game_mod, facts))
    };
    mods.iter().map(make).collect()
}

/// Shares what was read, so that rows can be made again cheaply.
pub fn shared(facts: AllFacts) -> HashMap<ModName, Arc<Facts>> {
    facts.into_iter().map(|(name, facts)| (name, Arc::new(facts))).collect()
}

/// The positions of the rows to show, in their order.
pub fn listing(
    rows: &[Arc<Row>],
    query: &Query,
    filter: &Filter,
    order: Order,
    has_problem: impl Fn(&ModName) -> bool,
) -> Vec<usize> {
    let state = Query { terms: filter.state.map(|state| (Wanted::State(state), false)).into_iter().collect() };
    let is_listed = |row: &Row| {
        (filter.tab == Tab::All || row.tab == filter.tab)
            && filter.tag.as_ref().is_none_or(|tag| row.facts().tags.contains(tag))
            && state.allows(row, &has_problem)
            && query.allows(row, &has_problem)
    };
    let mut found: Vec<usize> = (0..rows.len()).filter(|at| is_listed(&rows[*at])).collect();
    let by_name = |left: &Row, right: &Row| {
        collate::compare_natural(&left.place, &right.place).then_with(|| collate::compare_natural(&left.title, &right.title))
    };
    found.sort_by(|left, right| {
        let (left, right) = (&*rows[*left], &*rows[*right]);
        let pinned = right.facts().pinned.cmp(&left.facts().pinned);
        pinned.then_with(|| match order {
            Order::Added => right.facts().added_at.cmp(&left.facts().added_at).then_with(|| by_name(left, right)),
            // What is in use was used last.
            Order::Used => (right.enabled, right.facts().used_at)
                .cmp(&(left.enabled, left.facts().used_at))
                .then_with(|| by_name(left, right)),
            Order::Size => right.facts().size.cmp(&left.facts().size).then_with(|| by_name(left, right)),
            Order::Name => by_name(left, right),
        })
    });
    found
}

/// Every tag in use with how many versions have it, the most used first.
pub fn tags(rows: &[Arc<Row>]) -> Vec<(String, usize)> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for tag in rows.iter().flat_map(|row| &row.facts().tags) {
        *counts.entry(tag).or_default() += 1;
    }
    let mut tags: Vec<_> = counts.into_iter().map(|(tag, count)| (tag.to_owned(), count)).collect();
    tags.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| collate::compare(&left.0, &right.0)));
    tags
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library() -> Vec<Arc<Row>> {
        let row = |character: &str, name: &str, enabled: bool, facts: Facts| {
            let game_mod = LibraryMod {
                character_name: character.into(),
                mod_name: name.into(),
                display_name: layout::version_label(name).into(),
                package_name: Some("合集 Vol.1".into()),
                enabled,
                ..Default::default()
            };
            Arc::new(Row::new(&game_mod, Some(Arc::new(facts))))
        };
        let tags = |tags: &[&str]| tags.iter().map(|tag| (*tag).to_owned()).collect::<Vec<_>>();
        vec![
            row("陈", "夏日 · 立绘›泳装 A", true, Facts { tags: tags(&["夏日"]), added_at: 1, size: 5, used_at: Some(9), ..Default::default() }),
            row("陈", "原皮 · 立绘›礼服", false, Facts { author: "制冰机".into(), added_at: 3, size: 9, ..Default::default() }),
            row("名片", "决意›蓝色", false, Facts { tags: tags(&["夏日", "蓝"]), notes: "旧的".into(), added_at: 2, used_at: Some(4), ..Default::default() }),
        ]
    }

    #[test]
    fn a_search_takes_words_fields_and_exclusions() {
        let rows = library();
        let found = |text: &str| {
            listing(&rows, &Query::parse(text), &Filter::default(), Order::Added, |name| name.character_name == "名片")
        };
        assert_eq!(found(""), [1, 2, 0]);
        assert_eq!(found("chen"), [1, 0]);
        assert_eq!(found("陈 -礼服"), [0]);
        assert_eq!(found("标签:夏日"), [2, 0]);
        assert_eq!(found("标签：夏日 -标签:蓝"), [0]);
        assert_eq!(found("作者:制冰"), [1]);
        assert_eq!(found("备注:旧"), [2]);
        assert_eq!(found("是:从未使用"), [1]);
        assert_eq!(found("是:有问题 来源:vol.1"), [2]);
        assert_eq!(found("\"泳装 A\""), [0]);
        assert_eq!(found("泳装 立绘 不存在"), Vec::<usize>::new());
        assert_eq!(Query::parse("导入:abc x").import(), Some("abc"));
    }

    #[test]
    fn filters_narrow_and_the_order_can_be_chosen() {
        let rows = library();
        let list = |filter: Filter, order| listing(&rows, &Query::default(), &filter, order, |_| false);
        assert_eq!(list(Filter { tab: Tab::Operators, ..Default::default() }, Order::Size), [1, 0]);
        assert_eq!(list(Filter { state: Some(State::NotInUse), ..Default::default() }, Order::Used), [2, 1]);
        assert_eq!(list(Filter { tag: Some("蓝".into()), ..Default::default() }, Order::Name), [2]);
        assert_eq!(tags(&rows), [("夏日".to_owned(), 2), ("蓝".to_owned(), 1)]);
    }
}
