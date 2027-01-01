//! HDR on Direct3D 12: the RenoDX add-on of the organization, in the ReShade that carries `wwmi-dx12`. It finds the
//! shaders of the game by itself and leaves the picture alone until it has them, which takes one start after each
//! update of the game.
//!
//! One file goes into the game's folder. `installed.json` in the data folder has its digest: another one of the same
//! name is the user's and is never replaced or removed.

use std::{
    fs,
    sync::{Mutex, TryLockError},
};

use super::{
    Dx12Paths, ForkBuild, Host, System, addon_folder,
    components::{assert_plain, digest},
    decode, ini_setting, read,
};
use crate::{
    games::{
        definitions::WUTHERING_WAVES,
        endfield::hdr_windows::{self, with_auto_hdr},
        genshin::diagnostics::same_path,
        wuwa::CLIENT,
    },
    install::{
        component_packages::{Component, component_package},
        component_updates::{ComponentPackage, PackageUpdates},
        mi_forks::{Bundle, write_atomic},
        xxmi::{COMPONENTS_CHANGED, ComponentSource, ComponentsChanged},
    },
    json_store,
    prelude::*,
    support::hash::sha256,
};

const ADDON: &str = "renodx-wutheringwaves.addon64";
/// Where the add-on keeps what it found out, in `ReShade.ini`.
const SECTION: &str = "MIRA_WUWA_HDR";

macro_rules! text {
    ($name:literal $(, $key:ident = $value:expr)*) => {
        t!(concat!("desktop.engine.hdr.errors.", $name) $(, $key = $value)*)
    };
}

/// How far the add-on is with this version of the game.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShaderSearch {
    /// It looks for the shaders while the game runs, and the picture is the game's own.
    #[default]
    Watching,
    /// HDR, beginning with the start after they were found.
    Ready,
    /// This version draws in a way it does not know.
    Unsupported,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WuwaHdrStatus {
    /// The game starts on Direct3D 12. Nothing else here matters without it.
    pub dx12: bool,
    /// The add-on is in the game's folder.
    pub enabled: bool,
    /// Another one is there that the manager did not put there.
    pub foreign: bool,
    /// ReShade was told to leave it out.
    pub switched_off: bool,
    pub search: ShaderSearch,
    /// Whether Windows shows a screen in HDR. Nothing when it does not say.
    pub windows_hdr: Option<bool>,
    /// Windows would make HDR of the game's picture as well.
    pub auto_hdr: bool,
    /// The build in the game's folder.
    pub installed: Option<ForkBuild>,
    /// The build that an installation takes.
    pub available: Option<ForkBuild>,
    pub fork_updates: PackageUpdates,
    pub folder: Option<PathBuf>,
}

/// What [`update_fork`] did.
#[derive(Clone, Debug, PartialEq)]
pub struct WuwaHdrUpdate {
    pub status: WuwaHdrStatus,
    pub version: String,
    /// The add-on in the game's folder was replaced with it.
    pub applied: bool,
}

/// The file the manager installed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Installed {
    file: PathBuf,
    sha256: String,
    version: String,
    build: String,
}

/// The game's folder as the add-on finds it.
struct Place {
    addon: PathBuf,
    client: PathBuf,
    /// The text of `ReShade.ini`.
    settings: String,
}

impl Place {
    fn search(&self) -> ShaderSearch {
        let saved = |key| ini_setting(&self.settings, SECTION, key);
        // The answer is about one build of the game. Another one is asked about anew.
        let is_current = build_stamp(&self.client).is_some_and(|stamp| saved("Game").starts_with(&format!("{stamp}-")));
        match saved("State").as_str() {
            "1" if is_current => ShaderSearch::Ready,
            "2" if is_current => ShaderSearch::Unsupported,
            _ => ShaderSearch::Watching,
        }
    }
}

/// What the add-on knows a build of the game by: when it was linked, and its size in memory.
fn build_stamp(program: &Path) -> Option<String> {
    use std::io::Read as _;
    let mut head = Vec::new();
    fs::File::open(program).ok()?.take(4096).read_to_end(&mut head).ok()?;
    let number = |at: usize| Some(u32::from_le_bytes(head.get(at..at + 4)?.try_into().ok()?));
    let header = number(60)? as usize;
    (head.get(header..header + 4)? == b"PE\0\0").then_some(())?;
    Some(format!("{:08X}{:08X}", number(header + 8)?, number(header + 80)?))
}

struct Hdr<'a> {
    host: &'a dyn Host,
    package: &'a dyn ComponentPackage,
    /// `installed.json`
    record: PathBuf,
}

fn build_of(bundle: &Bundle) -> ForkBuild {
    ForkBuild { version: bundle.manifest.version.clone().unwrap_or_default(), build: bundle.manifest.build() }
}

impl Hdr<'_> {
    fn place(&self) -> Result<Option<Place>> {
        let Dx12Paths { win64: Some(win64), .. } = self.host.paths()? else { return Ok(None) };
        let ini = read(&win64.join("ReShade.ini")).and_then(|bytes| decode(bytes.as_deref()))?;
        let addon = paths::resolve(addon_folder(&win64, &ini.text).join(ADDON));
        Ok(Some(Place { addon, client: win64.join(CLIENT), settings: ini.text }))
    }

    /// The manager's file at this place, while it is as it was installed.
    fn installed(&self, file: &Path, digest: Option<&String>) -> Option<Installed> {
        let record: Installed = json_store::read(&self.record).ok()?;
        (same_path(&record.file, file) && digest == Some(&record.sha256)).then_some(record)
    }

    fn status(&self) -> Result<WuwaHdrStatus> {
        let available = self.package.active().ok().map(|bundle| build_of(&bundle));
        let mut status = WuwaHdrStatus {
            dx12: self.host.enabled(),
            fork_updates: self.package.state(available.as_ref().map(|build| build.version.as_str())),
            available,
            ..Default::default()
        };
        if let Some(place) = self.place()? {
            let found = digest(&place.addon)?;
            let own = self.installed(&place.addon, found.as_ref());
            status.enabled = own.is_some();
            status.foreign = found.is_some() && own.is_none();
            status.installed = own.map(|own| ForkBuild { version: own.version, build: own.build });
            status.switched_off =
                ini_setting(&place.settings, "ADDON", "DisabledAddons").to_lowercase().contains("renodx-wutheringwaves");
            status.search = place.search();
            status.folder = place.addon.parent().map(Path::to_path_buf);
        }
        Ok(status)
    }

    fn install(&self) -> Result<()> {
        let place = self.place()?.with_context(|| t!("backend.wuwaDx12Components.gameExecutableRequired"))?;
        let found = digest(&place.addon)?;
        let is_free = found.is_none() || self.installed(&place.addon, found.as_ref()).is_some();
        ensure!(is_free, text!("foreign", file = ADDON));
        assert_plain(&place.addon)?;
        let bundle = self.package.active().map_err(|_| Error::msg(text!("bundleMissing")))?;
        let contents = bundle.read(ADDON).with_context(|| text!("bundleMissing"))?;
        let ForkBuild { version, build } = build_of(&bundle);
        let record = Installed { file: place.addon.clone(), sha256: sha256(&contents), version, build };
        if found.as_ref() == Some(&record.sha256) {
            return Ok(json_store::write(&self.record, &record)?);
        }
        write_atomic(&place.addon, Some(&contents))?;
        // Without the record the file would pass for the user's own.
        json_store::write(&self.record, &record).inspect_err(|_| drop(fs::remove_file(&place.addon)))?;
        Ok(())
    }

    fn remove(&self) -> Result<()> {
        if let Some(place) = self.place()?
            && let Some(own) = self.installed(&place.addon, digest(&place.addon)?.as_ref())
        {
            fs::remove_file(own.file)?;
        }
        write_atomic(&self.record, None)
    }

    fn set_enabled(&self, enabled: bool) -> Result<()> {
        self.host.assert_stopped()?;
        if !enabled {
            return self.remove();
        }
        ensure!(self.host.enabled(), text!("needsDx12"));
        self.install()
    }

    /// The file in the game's folder follows the package the manager has.
    fn refresh(&self) -> Result<()> {
        let Some(place) = self.place()? else { return Ok(()) };
        let Some(own) = self.installed(&place.addon, digest(&place.addon)?.as_ref()) else { return Ok(()) };
        let newest = self.package.active()?.manifest.files.get(ADDON).cloned();
        if newest.is_some_and(|newest| newest != own.sha256) { self.set_enabled(true) } else { Ok(()) }
    }

    /// The game has to be closed before anything is downloaded for a file it uses.
    fn update_fork(&self) -> Result<(String, bool)> {
        let status = self.status()?;
        if status.enabled {
            self.host.assert_stopped()?;
        }
        let version = self.package.update(status.available.as_ref().map(|build| build.version.as_str()))?.version;
        if status.enabled {
            self.install()?;
        }
        Ok((version, status.enabled))
    }
}

fn hdr() -> Hdr<'static> {
    Hdr {
        host: &System,
        package: component_package(Component::WuwaHdr),
        record: paths::data_root().join("RenoDX").join("WutheringWaves").join("installed.json"),
    }
}

/// One change at a time; another one is refused meanwhile. The pages are told when it is over.
fn change<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    static CHANGING: Mutex<()> = Mutex::new(());
    let _changing = match CHANGING.try_lock() {
        Ok(guard) => guard,
        Err(TryLockError::Poisoned(guard)) => guard.into_inner(),
        Err(TryLockError::WouldBlock) => bail!(t!("backend.wuwaDx12.operationInProgress")),
    };
    let result = work();
    COMPONENTS_CHANGED.emit(ComponentsChanged { game_id: WUTHERING_WAVES.into(), source: Some(ComponentSource::Hdr) });
    result
}

/// The program that draws, which is the one Windows has preferences for.
fn client() -> Option<PathBuf> {
    Some(System.paths().ok()?.win64?.join(CLIENT))
}

pub fn status() -> Result<WuwaHdrStatus> {
    let auto_hdr = client().and_then(|client| hdr_windows::read(&client).ok()).is_some_and(|preferences| preferences.auto_hdr());
    Ok(WuwaHdrStatus { windows_hdr: hdr_windows::is_on(), auto_hdr, ..hdr().status()? })
}

/// Takes effect when the game starts next. Fails while it runs. Auto HDR of Windows is switched off for the game, as
/// Endfield's HDR does it: both at once would brighten the picture twice.
pub fn set_enabled(enabled: bool) -> Result<WuwaHdrStatus> {
    change(|| {
        hdr().set_enabled(enabled)?;
        if enabled && let Some(client) = client() {
            let before = hdr_windows::read(&client)?;
            if before.auto_hdr() {
                hdr_windows::write(&client, Some(&with_auto_hdr(before.app.as_deref(), false)))?;
            }
        }
        status()
    })
}

/// Asks the fork for a newer build. A failure is part of the status.
pub fn check_updates(force: bool) -> Result<WuwaHdrStatus> {
    hdr().package.check(force);
    status()
}

/// Takes the build the fork released last.
pub fn update_fork() -> Result<WuwaHdrUpdate> {
    change(|| {
        let (version, applied) = hdr().update_fork()?;
        Ok(WuwaHdrUpdate { status: status()?, version, applied })
    })
}

/// Before a start. An older build still works, so a failure only goes to the log.
pub(super) fn refresh() {
    if let Err(error) = hdr().refresh() {
        warn!("[HDR] {error:#}");
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::Fixture, *};
    use crate::{
        games::genshin::diagnostics::tests::library,
        install::{component_updates::InstalledPackage, mi_forks::Manifest},
    };

    /// The package, which an update turns into the next one.
    struct Packages(Mutex<Vec<Bundle>>);

    impl ComponentPackage for Packages {
        fn active(&self) -> Result<Bundle> {
            self.0.lock().unwrap().first().cloned().context("none")
        }
        fn check(&self, _: bool) {}
        fn state(&self, _: Option<&str>) -> PackageUpdates {
            PackageUpdates::default()
        }
        fn update(&self, _: Option<&str>) -> Result<InstalledPackage> {
            let mut packages = self.0.lock().unwrap();
            ensure!(packages.len() > 1, "nothing newer");
            packages.remove(0);
            Ok(InstalledPackage { version: packages[0].manifest.version.clone().unwrap(), source_commit: String::new() })
        }
    }

    fn bundle(fixture: &Fixture, version: &str) -> Bundle {
        let contents = library(version);
        let file = fixture.write(&format!("{version}/{ADDON}"), &contents);
        let manifest = Manifest {
            source_commit: "a".repeat(40),
            version: Some(version.into()),
            files: [(ADDON.to_owned(), sha256(&contents))].into(),
            ..Default::default()
        };
        Bundle { manifest, files: [(ADDON.to_owned(), file)].into(), ..Default::default() }
    }

    #[test]
    fn the_add_on_comes_and_goes_with_its_switch_and_follows_the_package() {
        let fixture = Fixture::new();
        let packages = Packages(Mutex::new(vec![bundle(&fixture, "0.1.0.14"), bundle(&fixture, "0.1.0.15")]));
        let hdr = Hdr { host: fixture.host(), package: &packages, record: fixture.path("data/installed.json") };
        let file = fixture.win64(ADDON);
        // Direct3D 11 has no use for it.
        assert!(hdr.set_enabled(true).is_err() && !file.exists());
        fixture.set_dx12(true);
        hdr.set_enabled(true).unwrap();
        let status = hdr.status().unwrap();
        assert!(status.enabled && !status.foreign && status.search == ShaderSearch::Watching);
        assert_eq!(status.installed.unwrap().version, "0.1.0.14");
        fixture.set_running(true);
        assert!(hdr.update_fork().is_err() && hdr.set_enabled(false).is_err());
        fixture.set_running(false);
        assert_eq!(hdr.update_fork().unwrap(), ("0.1.0.15".into(), true));
        assert!(fs::read(&file).unwrap() == library("0.1.0.15"));
        // A manager that came with a newer package puts it in place before a start.
        packages.0.lock().unwrap().insert(0, bundle(&fixture, "0.1.0.16"));
        hdr.refresh().unwrap();
        assert!(fs::read(&file).unwrap() == library("0.1.0.16"));
        hdr.set_enabled(false).unwrap();
        assert!(!file.exists() && !hdr.record.exists() && !hdr.status().unwrap().enabled);

        fs::write(&file, library("mine")).unwrap();
        let status = hdr.status().unwrap();
        assert!(status.foreign && !status.enabled && hdr.set_enabled(true).is_err());
        hdr.refresh().unwrap();
        hdr.set_enabled(false).unwrap();
        assert!(fs::read(&file).unwrap() == library("mine"));
    }

    #[test]
    fn what_it_found_out_counts_for_the_build_of_the_game_it_was_found_in() {
        let fixture = Fixture::new();
        let mut client = library("game");
        client[128 + 8..128 + 12].copy_from_slice(&0x6789_abcd_u32.to_le_bytes());
        client[128 + 80..128 + 84].copy_from_slice(&0x1234_5000_u32.to_le_bytes());
        fs::write(fixture.win64(CLIENT), &client).unwrap();
        assert_eq!(build_stamp(&fixture.win64(CLIENT)).as_deref(), Some("6789ABCD12345000"));
        let packages = Packages(Mutex::new(Vec::new()));
        let hdr = Hdr { host: fixture.host(), package: &packages, record: fixture.path("data/installed.json") };
        let cases = [
            ("6789ABCD12345000-0BADF00D", 0, ShaderSearch::Watching),
            ("6789ABCD12345000-0BADF00D", 1, ShaderSearch::Ready),
            ("6789ABCD12345000-0BADF00D", 2, ShaderSearch::Unsupported),
            ("1111111112345000-0BADF00D", 1, ShaderSearch::Watching),
        ];
        for (game, state, expected) in cases {
            let ini = format!("[ADDON]\r\nAddonPath=.\\Own\r\n\r\n[{SECTION}]\r\nGame={game}\r\nState={state}\r\n");
            fs::write(fixture.win64("ReShade.ini"), ini).unwrap();
            let status = hdr.status().unwrap();
            assert_eq!((status.search, status.folder), (expected, Some(fixture.win64("Own"))), "{game} {state}");
        }
    }
}
