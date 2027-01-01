//! The Arknights library: operators by part, stories, name cards, previews.
//!
//! The manager shows [`ArknightsPage::new`], the window in the game the same pages in one column
//! with [`ArknightsPage::compact`]. Both draw from [`ArknightsLibrary`]. Call [`host_reviews`]
//! once for the main window, so that imports can ask there.

mod about;
mod actions;
mod compare;
mod export;
mod library;
mod notices;
mod page;
mod part;
mod places;
mod preview;
pub mod problems;
mod recent;
mod round;
mod sound;
mod thumb;
mod tools;

pub use actions::{Operations, reload_text, say_reload};
pub use compare::host_reviews;
pub use library::{ArknightsEvent, ArknightsLibrary, Directory};
pub use notices::host_notices;
pub use page::{ArknightsPage, CompactOptions, Focus, Links, Target, WornSets, open};
pub use places::Place;
pub use part::{PartScope, PartView, QualitySwitch, Related};
pub use preview::{PreviewEvent, PreviewOptions, Previewer, open_file, stop_sounds};
pub use thumb::{Subject, Thumb};
