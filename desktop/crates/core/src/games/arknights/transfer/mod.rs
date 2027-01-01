//! Versions to and from AMR on a phone in the same network.
//!
//! AMR is the server, open only while its page for this is on the screen, and describes the
//! exchange in `docs/lan-transfer.md`. Nothing is encrypted and nothing leaves the local network.
//! What comes from the phone goes through the normal import; what goes there is the bundle a
//! version was imported from, or its pictures.

pub mod address;
mod client;
mod compare;
mod discovery;
mod incoming;
mod outgoing;
mod presets;
#[cfg(test)]
mod tests;

use std::{
    fs,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, SystemTime},
};

use super::{layout::ModName, preset_exchange::ImportPlan, service};
use crate::prelude::*;

pub use client::{Connection, Hello, RemoteMod, WRONG_CODE};
pub use compare::{Entry, Side, total_size};
pub use discovery::{PHONES, Phone, Search, search};
pub use incoming::Received;
pub use outgoing::{Sent, write_archive};

/// A transfer begins or ends.
pub static TRANSFERRING: Topic<bool> = Topic::new();

const ADDRESS: &str = "arknights-transfer-address";

/// One transfer at a time. The phone serves one page, and its owner follows one list.
static RUNNING: task::Solo = task::Solo::new();

/// The phone this program talked to last, for a page that is opened again. The code is kept
/// nowhere else.
static LAST: Mutex<Option<Connection>> = Mutex::new(None);

/// Something that was not transferred, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failed {
    pub name: String,
    pub error: String,
}

pub fn is_running() -> bool {
    RUNNING.is_busy()
}

/// The address used last, as text for the field.
pub fn last_address() -> String {
    prefs::get(ADDRESS).unwrap_or_default()
}

/// Connects to an address as it was typed. `code` can be empty when the address has one.
pub fn connect(address: &str, code: &str) -> Result<(Connection, Hello)> {
    let (address, own) = address::parse(address)?;
    let code = address::code(code).or(own);
    let code = code.ok_or_else(|| coded(WRONG_CODE, t!("desktop.ark.transfer.errors.code")))?;
    let (connection, hello) = Connection::open(address, &code)?;
    prefs::set(ADDRESS, address.to_string());
    *last() = Some(connection.clone());
    Ok((connection, hello))
}

/// Talks to the last phone again, when its page is still open.
pub fn reconnect() -> Option<(Connection, Hello)> {
    let connection = last().clone()?;
    match connection.hello() {
        Ok(hello) => Some((connection, hello)),
        Err(_) => {
            *last() = None;
            None
        }
    }
}

pub fn forget_connection() {
    *last() = None;
}

fn last() -> std::sync::MutexGuard<'static, Option<Connection>> {
    LAST.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the phone and this library have, compared.
pub fn compare(connection: &Connection) -> Result<Vec<Entry>> {
    compare::compare(connection.mods()?)
}

/// Gets versions from the phone and imports each. What arrived stays when something fails or the
/// user stops.
pub fn receive(connection: &Connection, wanted: Vec<Arc<RemoteMod>>) -> Result<Received> {
    alone(|folder| incoming::run(connection, wanted, folder))
}

/// Sends versions to the phone, which asks there what to do with them.
pub fn send(connection: &Connection, versions: &[ModName]) -> Result<Sent> {
    alone(|folder| outgoing::run(connection, versions, folder))
}

/// Reads the phone's presets and looks for their versions here. Nothing is saved yet.
pub fn receive_presets(connection: &Connection) -> Result<ImportPlan> {
    presets::receive(connection)
}

/// Adds presets of this library on the phone and returns how many it took.
pub fn send_presets(connection: &Connection, ids: &[String]) -> Result<usize> {
    presets::send(connection, ids)
}

/// Runs one transfer with the folder for what is on its way.
fn alone<T>(work: impl FnOnce(&Path) -> Result<T>) -> Result<T> {
    struct Announced;
    impl Drop for Announced {
        fn drop(&mut self) {
            TRANSFERRING.emit(false);
        }
    }
    // Dropped after the turn has ended, so that whoever hears of it can begin the next one.
    let _announced = Announced;
    let _turn = RUNNING.begin().ok_or_else(|| Error::msg(t!("desktop.ark.transfer.errors.busy")))?;
    TRANSFERRING.emit(true);
    let folder = service::paths().root.join("Transfer");
    fs::create_dir_all(&folder).with_context(|| folder.display().to_string())?;
    remove_abandoned(&folder);
    let result = work(&folder);
    // Parts of a broken transfer stay, so that the next one goes on with them.
    let _ = fs::remove_dir(&folder);
    result
}

fn remove_abandoned(folder: &Path) {
    const KEPT: Duration = Duration::from_secs(24 * 60 * 60);
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let changed = entry.metadata().and_then(|data| data.modified());
        let old = changed.is_ok_and(|time| SystemTime::now().duration_since(time).is_ok_and(|age| age > KEPT));
        if old || entry.path().is_dir() {
            let _ = crate::system::files::remove_path(&entry.path());
        }
    }
}
