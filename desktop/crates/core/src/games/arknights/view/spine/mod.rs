//! Plays the Spine 3.8 models of the game: posing, animation, framing and the triangles to draw.
//!
//! ```ignore
//! let model = SpineModel::open(&files)?; // on a worker
//! let pages = model.pages.iter().map(Page::load); // textures
//! let mut player = SpinePlayer::new(model);
//! player.pass(time, seconds);
//! let geometry = player.frame();
//! ```

mod atlas;
mod binary;
mod constraints;
mod data;
pub mod export;
pub mod facts;
mod file;
mod mixing;
mod pages;
mod player;
mod raster;
mod skeleton;
mod source;
#[cfg(test)]
mod tests;

pub use data::Blend;
pub use pages::{Blocks, Page, PageImage, PageTexture};
pub use player::{
    AnimationInfo, Bounds, Camera, Draw, DrawKind, Geometry, SlotInfo, SpineModel, SpinePlayer, Vertex,
};
pub use raster::{draw_model, shrink};
pub use source::{AtlasFiles, ModelFiles, ModelSettings};
