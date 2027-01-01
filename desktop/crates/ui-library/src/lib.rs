//! Characters, their Mods, imports and presets.
//!
//! What other crates use: [`library::LibraryExt::library`] with the characters and the loader
//! filter of the current game, [`imports::start`] to import files, [`characters`] with the list of
//! characters and [`characters::pick`] to choose one, [`overview::LibraryTools`] for what can be
//! done to a character, and [`overview::cover::crop`] to cut a picture. [`restart`] starts a game again for Mods that it
//! reads only then, and [`spf`] shows what is wrong with those of Silver Palace.

pub mod characters;
pub mod imports;
pub mod library;
pub mod mods;
pub mod overview;
mod page;
pub mod presets;
pub mod restart;
pub mod spf;

pub use page::{LibraryPage, move_mod, open_character};
pub use presets::PresetsPage;
