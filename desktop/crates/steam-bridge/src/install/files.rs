//! The first backup belongs to the installation. A refresh uses temporary snapshots
//! of just the files it replaces, leaving that backup intact for a later restore.
use std::{
    fs::{self, File},
    io::{self, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use uuid::Uuid;
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

pub(super) fn remove_file(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => Ok(result?),
    }
}

pub(super) fn no_links(path: &Path) -> Result<()> {
    for part in path.ancestors() {
        let attrs = match fs::symlink_metadata(part) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            other => other?.file_attributes(),
        };
        ensure!(
            attrs & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "桥接路径包含链接，已停止修改：{}",
            part.display()
        );
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Changes {
    files: Vec<(PathBuf, Option<PathBuf>)>,
    directories: Vec<PathBuf>,
    committed: bool,
}

impl Changes {
    pub(super) fn directory(&mut self, path: &Path) -> Result<()> {
        if !path.is_dir() {
            self.directory(path.parent().context("找不到桥接目录")?)?;
            fs::create_dir(path)?;
            self.directories.push(path.into());
        }
        Ok(())
    }

    pub(super) fn copy(&mut self, from: &Path, to: &Path) -> Result<()> {
        self.put(to, |file| {
            io::copy(&mut File::open(from)?, file)?;
            Ok(())
        })
    }

    pub(super) fn write(&mut self, path: &Path, data: &[u8]) -> Result<()> {
        self.put(path, |file| file.write_all(data))
    }

    fn put(&mut self, path: &Path, fill: impl FnOnce(&mut File) -> io::Result<()>) -> Result<()> {
        let folder = path.parent().context("桥接文件路径无效")?;
        self.directory(folder)?;
        let temp = || folder.join(format!(".steam-bridge-{}.tmp", Uuid::new_v4()));
        let next = temp();
        let mut file = File::create_new(&next)?;
        let result = (|| -> Result<()> {
            fill(&mut file)?;
            drop(file);
            let before = if path.try_exists()? {
                let backup = temp();
                let mut output = File::create_new(&backup)?;
                if let Err(err) =
                    File::open(path).and_then(|mut input| io::copy(&mut input, &mut output))
                {
                    drop(output);
                    let _ = fs::remove_file(backup);
                    return Err(err.into());
                }
                Some(backup)
            } else {
                None
            };
            if let Err(err) = fs::rename(&next, path) {
                if let Some(backup) = before {
                    let _ = fs::remove_file(backup);
                }
                return Err(err.into());
            }
            self.files.push((path.into(), before));
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(next);
        }
        result.with_context(|| format!("无法写入 {}", path.display()))
    }

    pub(super) fn commit(mut self) {
        self.committed = true;
    }
}

impl Drop for Changes {
    fn drop(&mut self) {
        for (path, before) in self.files.iter().rev() {
            if self.committed {
                if let Some(backup) = before {
                    let _ = fs::remove_file(backup);
                }
            } else if let Some(backup) = before {
                // A busy file can prevent rollback. Keep its snapshot alongside it then.
                let _ = fs::rename(backup, path);
            } else {
                let _ = fs::remove_file(path);
            }
        }
        if !self.committed {
            for path in self.directories.iter().rev() {
                let _ = fs::remove_dir(path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_refresh_rolls_back_every_replacement() -> Result<()> {
        let folder = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))?;
        let state = folder.path().join("installation.json");
        let target = folder.path().join("game/start.exe");
        fs::write(&state, "old")?;
        {
            let mut changes = Changes::default();
            changes.write(&state, b"prepared")?;
            changes.write(&state, b"enabled")?;
            changes.write(&target, b"client")?;
            assert!(
                changes
                    .copy(&folder.path().join("missing"), &state)
                    .is_err()
            );
        }
        assert_eq!(fs::read(&state)?, b"old");
        assert_eq!(fs::read_dir(folder.path())?.count(), 1);
        Ok(())
    }
}
