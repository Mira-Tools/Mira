//! What the running game loaded last, as things with a page of their own.

use super::{
    listed::{self, OperatorNames, Section, Tab, pattern},
    stories::StoryBook,
};
use crate::games::arknights::{resource_groups::logical_key, runtime::LoadedBundle};

/// Where the page of a thing is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// By the name its character is shown under.
    Operator(String),
    /// By its id.
    Story(String),
    /// By its bundle.
    Item(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Recent {
    pub place: Place,
    pub title: String,
    /// What kind of thing it is, or which picture of a story.
    pub note: String,
    /// The bundle that was loaded last.
    pub bundle: String,
    /// The game still holds it, which is close to being on screen.
    pub alive: bool,
    /// A Mod was in it.
    pub replaced: bool,
    /// Milliseconds since 1970.
    pub last: i64,
}

/// Things of these kinds are worth a line even without a Mod. The rest of the interface and of
/// the sounds is loaded all the time.
fn is_thing(section: Option<Section>) -> bool {
    use Section::*;
    matches!(section, Some(Namecards | Themes | HomeBackgrounds | Music | Voice | Summons | Devices | Enemies))
}

/// The newest first, each thing once. `loaded` is newest first too.
pub fn arrange(loaded: &[LoadedBundle], book: &StoryBook, operators: &OperatorNames, most: usize) -> Vec<Recent> {
    let (names, refs) = (&book.catalogue.names, &book.catalogue.refs);
    let mut found: Vec<Recent> = Vec::new();
    for entry in loaded {
        let Some(key) = logical_key(&entry.bundle) else { continue };
        let tab = listed::file_tab(&key, None, Some(refs));
        let section = listed::item_section(&key, tab);
        let own = pattern_operator(&key).and_then(|id| operators.get(id));
        let shown = refs.get(&key);
        let (place, title, note) = match tab {
            Tab::Operators => match own {
                Some(name) => (Place::Operator(name.clone()), name.clone(), Tab::Operators.name()),
                None => continue,
            },
            Tab::Story => {
                let portrait = shown.and_then(|shown| shown.operator_id.as_deref());
                if let Some(name) = portrait.and_then(|id| operators.get(id)) {
                    (Place::Operator(name.clone()), name.clone(), listed::portrait_title(&key, operators, portrait))
                } else {
                    let story = shown.and_then(|shown| shown.story_ids.first()).and_then(|id| book.story(id));
                    let Some(story) = story else { continue };
                    (Place::Story(story.id.clone()), story.title.clone(), listed::picture_bundle_title(&key))
                }
            }
            _ if entry.replaced || is_thing(section) => {
                let note = section.map_or_else(String::new, Section::name);
                (Place::Item(key.clone()), listed::item_title(Some(names), &key), note)
            }
            _ => continue,
        };
        // An operator's page is one place for all of its bundles.
        if let Some(known) = found.iter_mut().find(|known| known.place == place) {
            known.alive |= entry.alive;
            known.replaced |= entry.replaced;
        } else if found.len() < most {
            let LoadedBundle { alive, replaced, last, .. } = *entry;
            found.push(Recent { place, title, note, bundle: key, alive, replaced, last });
        }
    }
    found
}

fn pattern_operator(key: &str) -> Option<&str> {
    pattern!(r"char_[0-9]+_[a-z0-9]+").find(key).map(|id| id.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::arknights::story_index::StoryCatalogue;
    use serde_json::json;
    use std::sync::Arc;

    #[test]
    fn bundles_of_one_operator_are_one_line_and_the_interface_is_left_out() {
        let catalogue: StoryCatalogue = serde_json::from_value(json!({
            "stories": { "main_1": { "id": "main_1", "title": "序章", "kind": "main" } },
            "refs": { "avg/imgs/avg_img_1_0.ab": { "storyIds": ["main_1"] } },
        }))
        .unwrap();
        let book = StoryBook::new(Arc::new(catalogue));
        let operators = OperatorNames::from_iter([("char_002_amiya".to_owned(), "阿米娅".to_owned())]);
        let bundle = |bundle: &str, last, alive, replaced| LoadedBundle {
            bundle: bundle.into(),
            last,
            alive,
            replaced,
            ..Default::default()
        };
        let loaded = [
            bundle("skinpack/char_002_amiya.0a1b2c.ab", 9, false, true),
            bundle("ui/common_hub.ab", 8, true, false),
            bundle("avg/imgs/avg_img_1_0.ab", 7, false, false),
            bundle("chararts/char_002_amiya.ab", 6, true, false),
            bundle("chararts/char_999_nobody.ab", 5, true, false),
            bundle("ui/with_mod.ab", 4, false, true),
        ];
        let found = arrange(&loaded, &book, &operators, 10);
        let places: Vec<_> = found.iter().map(|it| it.place.clone()).collect();
        assert_eq!(
            places,
            [Place::Operator("阿米娅".into()), Place::Story("main_1".into()), Place::Item("ui/with_mod.ab".into())]
        );
        assert!(found[0].alive && found[0].replaced && found[0].last == 9);
    }
}
