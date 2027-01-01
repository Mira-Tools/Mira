//! The small pictures lists show of parts.

use std::{
    fs,
    sync::{
        Condvar, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::UNIX_EPOCH,
};

use image::RgbaImage;

use super::{
    items,
    service::{Host, Opening, Previews, touch},
    *,
};
use crate::{
    games::arknights::{
        art, covers, files, stat, storage,
        view::spine,
    },
    support::{hash, js},
};

/// The longer side of the picture of a part.
const SIDE: u32 = 320;
/// The longer side of the copy of a picture.
const THUMBNAIL: u32 = 240;
/// What the pictures may take on disk, in bytes.
const LIMIT: u64 = 300 << 20;
/// Pictures read and drawn at the same time.
const LOADING: usize = 6;

/// Lets a few callers work at once.
struct Gate {
    inside: Mutex<usize>,
    left: Condvar,
}

struct Pass<'a>(&'a Gate);

impl Gate {
    fn enter(&self, limit: usize) -> Pass<'_> {
        let inside = self.inside.lock().unwrap_or_else(PoisonError::into_inner);
        let mut inside = self.left.wait_while(inside, |inside| *inside >= limit).unwrap_or_else(PoisonError::into_inner);
        *inside += 1;
        Pass(self)
    }
}

impl Drop for Pass<'_> {
    fn drop(&mut self) {
        *self.0.inside.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        self.0.left.notify_one();
    }
}

static LOADS: Gate = Gate { inside: Mutex::new(0), left: Condvar::new() };

/// The picture with a version that changes when it is drawn again.
fn image(file: &Path) -> Option<ImageSource> {
    let modified = fs::metadata(file).and_then(|stat| stat.modified()).ok()?;
    let version = modified.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis().to_string();
    Some(ImageSource::File { path: file.to_owned(), version })
}

impl<H: Host> Previews<H> {
    /// Where the picture of a part is kept: under the name of what it is drawn from, apart from
    /// the unpacked files, which are large and cleared soon.
    fn still_file(&self, key: &str, part: &str) -> PathBuf {
        let prefer = if art::home_theme_id(part).is_some() { "theme-emblem" } else { "" };
        let name = hash::sha256(js::stringify(&json!([part, prefer])));
        self.root().join("stills").join(key).join(format!("{}.webp", &name[..24]))
    }

    /// Nothing for a part without a picture. Giving up is an error, never an answer about the part.
    pub fn still(&self, source: &PreviewSource, part: &str, cancel: &task::CancelToken) -> Result<Option<ImageSource>> {
        if part.is_empty() || part.len() > 400 {
            bail!(t!("arknights.preview.errors.invalid"));
        }
        // A list that is scrolled past does not leave its rows waiting for the tools.
        let _pass = LOADS.enter(LOADING);
        cancel.check()?;
        let resolved = self.resolve(source)?;
        let file = self.still_file(&resolved.key, part);
        if let Some(image) = image(&file) {
            touch(file.parent().unwrap_or(&file));
            return Ok(Some(image));
        }
        files::assert_outside_game(&file, self.host.paths().game.as_deref())?;
        let opening = Opening { priority: Priority::Prefetch, ..Default::default() };
        let listing = self.open_resolved(source, &resolved, opening)?;
        let Some(item) = items::representative(&listing, part) else { return Ok(None) };
        cancel.check()?;
        let mut request = ExtractRequest::new(source.clone(), listing.key.clone(), vec![item.id.clone()]);
        request.priority = Priority::Prefetch;
        let files = self.extract_with(&request, Some(&resolved))?.remove(&item.id).unwrap_or_default();
        if files.error.is_some() {
            return Ok(None);
        }
        cancel.check()?;
        let Some(picture) = files.draw(SIDE, false)? else { return Ok(None) };
        // What the picture shows may have been changed or switched meanwhile. Whoever asked is told of that and asks
        // again.
        if self.resolve(source)?.key != resolved.key || self.still_file(&resolved.key, part) != file {
            return Err(crate::error::canceled());
        }
        self.keep_still(&file, &picture)?;
        Ok(image(&file))
    }

    /// A small copy of a picture, under a name that changes with it.
    pub fn thumbnail(&self, picture: &Path) -> Result<ImageSource> {
        files::assert_no_links(picture)?;
        let stat = stat::read(picture)?.with_context(|| picture.display().to_string())?;
        let identity = json!([picture.to_string_lossy(), stat.size, stat.modified_ns.to_string(), stat.changed_ns.to_string()]);
        let folder = self.root().join("stills").join(&hash::sha256(js::stringify(&identity))[..24]);
        let file = folder.join("thumbnail.webp");
        if let Some(image) = image(&file) {
            touch(&folder);
            return Ok(image);
        }
        files::assert_outside_game(&file, self.host.paths().game.as_deref())?;
        self.keep_still(&file, &spine::shrink(&Page::picture(picture.to_owned()), THUMBNAIL)?)?;
        image(&file).with_context(|| file.display().to_string())
    }

    fn keep_still(&self, file: &Path, picture: &RgbaImage) -> Result<()> {
        /// Written since the folders were last looked at. The first picture of a run looks at them.
        static WRITTEN: AtomicU64 = AtomicU64::new(LIMIT);
        let bytes = covers::encode(picture);
        fs::create_dir_all(file.parent().unwrap_or(file))?;
        fs::write(file, &bytes)?;
        if WRITTEN.fetch_add(bytes.len() as u64, Ordering::Relaxed) >= LIMIT / 10 {
            WRITTEN.store(0, Ordering::Relaxed);
            let folder = self.root().join("stills");
            task::detach("arknights-stills", move || prune(&folder, LIMIT));
        }
        Ok(())
    }
}

/// Removes the folders used least, until the others take no more than `limit`.
fn prune(folder: &Path, limit: u64) {
    let used = |path: &Path| fs::metadata(path).and_then(|stat| stat.modified()).ok();
    let entries = fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path());
    let mut dated: Vec<_> = entries.filter_map(|path| Some((used(&path)?, storage::size(&path), path))).collect();
    dated.sort();
    let mut excess = dated.iter().map(|(_, bytes, _)| bytes).sum::<u64>().saturating_sub(limit);
    for (time, bytes, path) in dated {
        if excess == 0 {
            break;
        }
        // A list may have come back to it.
        if used(&path) == Some(time) && fs::remove_dir_all(path).is_ok() {
            excess = excess.saturating_sub(bytes);
        }
    }
}
