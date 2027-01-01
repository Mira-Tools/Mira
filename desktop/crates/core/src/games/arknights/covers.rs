//! The covers the manager drew, as they are kept in the store: WebP, about a seventh of the PNG
//! files earlier versions wrote. Those are encoded again in the background, a few at a time.
//! Pictures the user chose stay as they came.

use std::{
    io::Cursor,
    sync::{
        LazyLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use image::{ImageFormat, ImageReader, RgbaImage};

use super::{
    GAME, service,
    storage::{Amount, Owners},
    thumbnails::MARK,
};
use crate::{
    mods::store::{self, StoreValue},
    prelude::*,
    system::cache_buckets::is_game_running,
};

/// A new encoding waits here until it was read back.
const NEXT: &str = "image-next";
const QUALITY: f32 = 88.;
/// Covers encoded in a row, and the time the disk then has for others.
const STEP: usize = 24;
const PAUSE: Duration = Duration::from_millis(1500);
/// How long the start of the program goes first, and how long a game or a build is waited for.
const LATER: Duration = Duration::from_secs(25);
const PATIENCE: Duration = Duration::from_secs(20);

/// How many covers are still to be encoded, after every few of them.
pub static COVERS_LEFT: Topic<usize> = Topic::new();

static LEFT: AtomicUsize = AtomicUsize::new(0);
static STOP: LazyLock<task::CancelToken> = LazyLock::new(task::CancelToken::new);

pub fn encode(picture: &RgbaImage) -> Vec<u8> {
    webp::Encoder::from_rgba(picture, picture.width(), picture.height()).encode(QUALITY).to_vec()
}

/// How many covers are still to be encoded, as far as this run of the program knows.
pub fn left() -> usize {
    LEFT.load(Ordering::Relaxed)
}

/// The PNG an owner has for a cover the manager drew.
fn drawn(owner: &str) -> Result<Option<Vec<u8>>> {
    let is_drawn = store::get(owner, MARK)?.is_some_and(|mark| mark.as_number().is_some());
    if !is_drawn || store::text(owner, "mime")?.as_deref() != Some("png") {
        return Ok(None);
    }
    Ok(store::get(owner, "image")?.and_then(StoreValue::into_bytes))
}

fn size(bytes: &[u8], format: ImageFormat) -> Result<(u32, u32)> {
    let picture = ImageReader::with_format(Cursor::new(bytes), format).decode()?;
    Ok((picture.width(), picture.height()))
}

/// Puts a new encoding in the place of `before`. It is written beside it and read back first; the
/// old picture goes only in the same step in which the new one takes its name.
fn replace(owner: &str, before: &[u8], dimensions: (u32, u32), next: Vec<u8>) -> Result<()> {
    let length = next.len();
    store::set(owner, NEXT, next)?;
    let take_over = || {
        let kept = store::get(owner, NEXT)?.and_then(StoreValue::into_bytes).unwrap_or_default();
        ensure!(kept.len() == length, "the new cover was cut short");
        ensure!(size(&kept, ImageFormat::WebP)? == dimensions, "the new cover has another size");
        store::transaction(|| {
            // A picture may have been chosen or drawn meanwhile.
            if drawn(owner)?.as_deref() != Some(before) {
                return Ok(());
            }
            store::with(|database| {
                database.execute("DELETE FROM preferences WHERE owner=? AND field='image'", [owner])?;
                database.execute("UPDATE preferences SET field='image' WHERE owner=? AND field=?", [owner, NEXT])?;
                Ok(())
            })?;
            store::set(owner, "mime", "webp")
        })
    };
    let done = take_over();
    store::set(owner, NEXT, StoreValue::Null)?;
    done
}

fn convert(owner: &str) -> Result<()> {
    let Some(before) = drawn(owner)? else { return Ok(()) };
    let picture = ImageReader::with_format(Cursor::new(&before), ImageFormat::Png).decode()?.into_rgba8();
    replace(owner, &before, picture.dimensions(), encode(&picture))
}

/// The owners of covers that are still PNG files.
fn waiting() -> Result<Vec<String>> {
    store::with(|database| {
        let query = "SELECT mark.owner FROM preferences mark JOIN preferences kind \
            ON kind.owner=mark.owner AND kind.field='mime' AND kind.value='png' \
            WHERE mark.field=? AND typeof(mark.value) IN ('real','integer')";
        let mut query = database.prepare(query)?;
        Ok(query.query_map([MARK], |row| row.get(0))?.collect::<rusqlite::Result<_>>()?)
    })
}

/// Waits while the computer has something better to do. False when the program ends.
fn rest() -> bool {
    while service::is_busy() || is_game_running() != Some(false) {
        if !STOP.sleep(PATIENCE) {
            return false;
        }
    }
    !STOP.is_canceled()
}

fn convert_all() -> Result<()> {
    store::index_fields()?;
    store::with(|database| Ok(database.execute("DELETE FROM preferences WHERE field=?", [NEXT])?))?;
    let owners = waiting()?;
    let note = |left: usize| {
        LEFT.store(left, Ordering::Relaxed);
        COVERS_LEFT.emit(left);
    };
    for (step, some) in owners.chunks(STEP).enumerate() {
        note(owners.len() - step * STEP);
        if !rest() {
            return Ok(());
        }
        for owner in some {
            // Each one is complete by itself: the program can end between any two.
            if STOP.is_canceled() {
                return Ok(());
            }
            if let Err(error) = convert(owner) {
                warn!("cover of {owner}: {error:#}");
            }
        }
        STOP.sleep(PAUSE);
    }
    note(0);
    Ok(())
}

/// Brings the covers of earlier versions into the smaller form, in the background and without
/// hurry. What is left when the program ends is done the next time.
pub fn tend() {
    static WORK: task::Solo = task::Solo::new();
    task::detach("arknights-cover-store", || {
        let Some(_work) = WORK.begin() else { return };
        if STOP.sleep(LATER)
            && let Err(error) = convert_all()
        {
            warn!("covers in the store: {error:#}");
        }
    });
}

pub fn stop() {
    STOP.cancel();
}

/// What all pictures in the store take.
pub fn amount() -> Result<Amount> {
    store::with(|database| {
        let query = "SELECT count(*), coalesce(sum(length(value)),0) FROM preferences WHERE field='image'";
        let read = |row: &rusqlite::Row<'_>| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?));
        let (count, bytes) = database.query_row(query, [], read)?;
        Ok(Amount { count: count as usize, bytes: bytes as u64 })
    })
}

/// The owners of drawn covers nobody can see any more, with the size of each: of versions that
/// are gone, and of packages as they were before they were cut into parts.
fn orphans() -> Result<Vec<(String, u64)>> {
    let owners = Owners::read()?;
    let covers: Vec<(String, i64)> = store::with(|database| {
        let query = "SELECT mark.owner, length(picture.value) FROM preferences mark JOIN preferences picture \
            ON picture.owner=mark.owner AND picture.field='image' \
            WHERE mark.field=? AND typeof(mark.value) IN ('real','integer')";
        let mut query = database.prepare(query)?;
        Ok(query.query_map([MARK], |row| Ok((row.get(0)?, row.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
    })?;
    Ok(covers.into_iter().filter(|(owner, _)| owners.is_gone(owner)).map(|(owner, bytes)| (owner, bytes as u64)).collect())
}

pub fn orphaned() -> Result<Amount> {
    Ok(Amount::of(orphans()?.into_iter().map(|(_, bytes)| bytes)))
}

/// Forgets the covers of [`orphaned`]. A version that comes back gets its own drawn again.
pub fn clear_orphaned(cancel: &task::CancelToken) -> Result<Amount> {
    let orphans = orphans()?;
    // Short steps, so that nobody waits long for the database.
    for some in orphans.chunks(100) {
        cancel.check()?;
        store::transaction(|| {
            for (owner, _) in some {
                for field in ["image", "mime", "selection", MARK] {
                    store::set(owner, field, StoreValue::Null)?;
                }
            }
            Ok(())
        })?;
    }
    info!("{GAME}: {} covers of versions that are gone were removed", orphans.len());
    Ok(Amount::of(orphans.into_iter().map(|(_, bytes)| bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::preview_gallery as gallery;

    fn cover() -> RgbaImage {
        RgbaImage::from_fn(64, 48, |x, y| image::Rgba([x as u8 * 4, y as u8 * 5, 90, if x < 8 { 0 } else { 255 }]))
    }

    fn png(picture: &RgbaImage) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        picture.write_to(&mut bytes, ImageFormat::Png).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn a_cover_is_only_replaced_by_one_that_can_be_read_back() {
        let folder = tempfile::tempdir().unwrap();
        let (root, before) = (folder.path().join("Art"), png(&cover()));
        let owner = store::owner(&root);
        let kept = || gallery::stored_image(&owner).unwrap().unwrap();
        gallery::set_custom_image(&root, &before, "png", Some(5.)).unwrap();
        let other = encode(&RgbaImage::new(8, 8));
        for broken in [b"no picture".to_vec(), Vec::new(), other] {
            assert!(replace(&owner, &before, (64, 48), broken).is_err());
            assert_eq!((kept().format.as_str(), kept().bytes), ("png", before.clone()));
            assert_eq!(store::get(&owner, NEXT).unwrap(), None);
        }
        assert!(waiting().unwrap().contains(&owner));
        convert(&owner).unwrap();
        assert_eq!(kept().format, "webp");
        assert_eq!(size(&kept().bytes, ImageFormat::WebP).unwrap(), (64, 48));
        assert_eq!(store::get(&owner, MARK).unwrap(), Some(StoreValue::Number(5.)));
        assert!(!waiting().unwrap().contains(&owner));
    }

    #[test]
    fn a_picture_the_user_chose_is_never_encoded_again() {
        let folder = tempfile::tempdir().unwrap();
        let (root, before) = (folder.path().join("Art"), png(&cover()));
        let owner = store::owner(&root);
        gallery::set_custom_image(&root, &before, "png", None).unwrap();
        convert(&owner).unwrap();
        // Chosen while the drawn one was being encoded.
        let drawn = png(&RgbaImage::new(64, 48));
        replace(&owner, &drawn, (64, 48), encode(&cover())).unwrap();
        let kept = gallery::stored_image(&owner).unwrap().unwrap();
        assert_eq!((kept.format.as_str(), kept.bytes), ("png", before));
        assert!(!waiting().unwrap().contains(&owner));
    }
}
