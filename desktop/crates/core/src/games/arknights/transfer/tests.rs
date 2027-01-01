//! The client against a small phone on this computer.

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use super::{
    super::{
        GAME, identity, service,
        testing::Library,
        worker::fake::{self, Tools},
    },
    Side,
    client::{Connection, RemoteMod, WRONG_CODE},
};
use crate::{
    mods::{metadata, store},
    prelude::*,
    support::hash,
};

const CODE: &str = "ABCD2345";
const BUNDLE: &[u8] = b"UnityFS the bundle of a version";

#[derive(Default)]
struct Phone {
    /// Requests for the bundle, with the range each asked for.
    asked: Mutex<Vec<String>>,
    /// The first answers end after this many bytes.
    breaks: AtomicUsize,
    received: Mutex<Vec<(String, Vec<u8>)>>,
    /// The answer to the question for its versions.
    library: Mutex<String>,
}

fn serve(phone: &Phone, connection: TcpStream) -> std::io::Result<()> {
    let (mut input, mut output) = (BufReader::new(connection.try_clone()?), connection);
    let mut head = Vec::new();
    loop {
        let mut line = String::new();
        if input.read_line(&mut line)? == 0 || line.trim().is_empty() {
            break;
        }
        head.push(line.trim().to_owned());
    }
    let header = |name: &str| {
        head.iter().find_map(|line| line.split_once(": ").filter(|(own, _)| own.eq_ignore_ascii_case(name)).map(|(_, value)| value.to_owned()))
    };
    let path = head.first().and_then(|line| line.split(' ').nth(1)).unwrap_or_default().to_owned();
    assert!(!path.contains(CODE), "the code is never part of an address");
    let mut answer = |status: &str, more: &str, body: &[u8]| -> std::io::Result<()> {
        write!(output, "HTTP/1.1 {status}\r\nContent-Length: {}\r\n{more}Connection: close\r\n\r\n", body.len())?;
        output.write_all(body)
    };
    if header("X-AMR-Key").as_deref() != Some(CODE) {
        return answer("401 Unauthorized", "", br#"{"error":"Key needed"}"#);
    }
    match path.as_str() {
        "/v1/hello" => answer("200 OK", "", r#"{"protocol":1,"app":"AMR 1.3.0","device":"手机","mods":1}"#.as_bytes()),
        "/v1/mods" => answer("200 OK", "", phone.library.lock().unwrap().as_bytes()),
        "/v1/mods/a%2F1/file" => {
            let range = header("Range").unwrap_or_default();
            phone.asked.lock().unwrap().push(range.clone());
            let from: usize = range.strip_prefix("bytes=").and_then(|range| range.strip_suffix('-')?.parse().ok()).unwrap_or(0);
            let (rest, all) = (&BUNDLE[from..], BUNDLE.len());
            let status = if range.is_empty() { "200 OK".into() } else { format!("206 Partial Content\r\nContent-Range: bytes {from}-{}/{all}", all - 1) };
            write!(output, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", rest.len())?;
            let most = phone.breaks.swap(0, Ordering::SeqCst);
            output.write_all(if most > 0 { &rest[..most.min(rest.len())] } else { rest })
        }
        path if path.starts_with("/v1/uploads?name=") => {
            if path.contains("large") {
                return answer("507 Insufficient Storage", "", b"{}");
            }
            assert_eq!(header("Expect").as_deref(), Some("100-continue"));
            output.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
            let mut body = vec![0; header("Content-Length").unwrap().parse().unwrap()];
            input.read_exact(&mut body)?;
            assert_eq!(header("X-Content-SHA1").unwrap(), hash::sha1(&body));
            phone.received.lock().unwrap().push((path.to_owned(), body));
            output.write_all(b"HTTP/1.1 201 Created\r\nContent-Length: 2\r\n\r\n{}")
        }
        _ => answer("404 Not Found", "", b"{}"),
    }
}

fn start() -> (Arc<Phone>, SocketAddr) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let phone = Arc::new(Phone::default());
    let own = phone.clone();
    std::thread::spawn(move || {
        for connection in listener.incoming().flatten() {
            let phone = own.clone();
            std::thread::spawn(move || serve(&phone, connection));
        }
    });
    (phone, address)
}

fn version() -> RemoteMod {
    RemoteMod { id: "a/1".into(), size: BUNDLE.len() as u64, sha1: hash::sha1(BUNDLE), ..Default::default() }
}

#[test]
fn a_phone_is_greeted_with_its_code() {
    let (_phone, address) = start();
    let (_, hello) = Connection::open(address, CODE).unwrap();
    assert_eq!((hello.device.as_str(), hello.mods), ("手机", 1));
    let refused = Connection::open(address, "WXYZ2345").map(|_| ()).unwrap_err();
    assert_eq!(error_code(&refused), Some(WRONG_CODE));
    assert!(Connection::open("8.8.8.8:38311".parse().unwrap(), CODE).is_err());
    // Nobody listens there.
    let silent = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let silent = Connection::open(silent, CODE).map(|_| ()).unwrap_err();
    assert_eq!(silent.to_string(), t!("desktop.ark.transfer.errors.silent"));
}

#[test]
fn a_broken_download_goes_on_where_it_stopped() {
    let (phone, address) = start();
    let connection = Connection::open(address, CODE).unwrap().0;
    let folder = tempfile::tempdir().unwrap();
    let (file, cancel) = (folder.path().join("a.part"), CancelToken::new());
    phone.breaks.store(10, Ordering::SeqCst);
    let mut received = 0;
    connection.download(&version(), &file, &mut |more| received += more, &cancel).unwrap();
    assert_eq!(fs::read(&file).unwrap(), BUNDLE);
    assert_eq!(received, BUNDLE.len() as i64);
    assert_eq!(*phone.asked.lock().unwrap(), ["", "bytes=10-"]);

    // The rest of something else is thrown away once, and a file that never fits is refused.
    fs::write(&file, "UnityFX").unwrap();
    connection.download(&version(), &file, &mut |_| {}, &cancel).unwrap();
    assert_eq!(fs::read(&file).unwrap(), BUNDLE);
    let other = RemoteMod { sha1: "0".repeat(40), ..version() };
    let error = connection.download(&other, &file, &mut |_| {}, &cancel).unwrap_err();
    assert_eq!(error.to_string(), t!("desktop.ark.transfer.errors.damagedHere"));
    assert!(!file.exists());
    let gone = RemoteMod { id: "b".into(), ..version() };
    assert!(connection.download(&gone, &file, &mut |_| {}, &cancel).is_err());
}

#[test]
fn a_file_is_sent_only_when_the_phone_takes_it() {
    let (phone, address) = start();
    let connection = Connection::open(address, CODE).unwrap().0;
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("a.ab");
    fs::write(&file, BUNDLE).unwrap();
    let (mut sent, cancel) = (0, CancelToken::new());
    connection.upload("制冰机 1.ab", &file, &mut |more| sent += more, &cancel).unwrap();
    let received = phone.received.lock().unwrap().clone();
    assert_eq!(received, [("/v1/uploads?name=%E5%88%B6%E5%86%B0%E6%9C%BA%201%2Eab".to_owned(), BUNDLE.to_vec())]);
    assert_eq!(sent, BUNDLE.len() as i64);
    let full = connection.upload("large", &file, &mut |_| panic!("nothing is sent"), &cancel).unwrap_err();
    assert_eq!(full.to_string(), t!("desktop.ark.transfer.errors.noRoom"));
}

/// Tools that cannot convert anything: a bundle stays as it came.
struct NoTools;

impl Tools for NoTools {
    fn capabilities(&self) -> Vec<&'static str> {
        Vec::new()
    }
    fn native(&self, _: &[&str]) -> Result<Value> {
        bail!("no tools")
    }
    fn worker(&self, _: &Value) -> Result<Value> {
        bail!("no tools")
    }
    fn process(&self) -> Option<u32> {
        None
    }
    fn runtime(&self, _: &str) -> Result<Value> {
        bail!("no game")
    }
}

#[test]
fn a_version_comes_over_with_what_is_known_about_it_and_goes_back_as_the_same_bundle() {
    let library = Library::new();
    fake::set(Some((Arc::new(NoTools), Arc::new(library.names.clone()))));
    config::update(|config| {
        config.set("arknightsLegacyDataRoot", &library.root);
        config.set("games", json!([{ "id": GAME, "modFolderPath": library.mods }]));
        Ok(())
    })
    .unwrap();
    service::ready().unwrap();
    let (phone, address) = start();
    *phone.library.lock().unwrap() = json!({ "mods": [{
        "id": "a/1", "name": "夏日: 制冰机", "author": "某人", "note": "备注", "tags": ["夏日"], "link": "https://example.org/1",
        "bundle": "skinpack/char_249_mlyss.ab", "parts": ["art:char_249_mlyss_boc#8"], "file": "char_249_mlyss.ab",
        "size": BUNDLE.len(), "sha1": hash::sha1(BUNDLE), "source": "0".repeat(40), "sourceSize": 99, "later": true,
    }] })
    .to_string();
    let connection = Connection::open(address, CODE).unwrap().0;
    let entries = super::compare(&connection).unwrap();
    assert_eq!(entries.iter().map(|entry| (entry.side, entry.size)).collect::<Vec<_>>(), [(Side::Phone, BUNDLE.len() as u64)]);

    let wanted = entries.iter().filter_map(|entry| entry.remote.clone()).collect();
    let received = super::receive(&connection, wanted).unwrap();
    assert_eq!((received.added.len(), received.known, received.failed.as_slice()), (1, 0, [].as_slice()));
    let version = &received.added[0];
    let folder = service::resolve_mod(&version.character_name, &version.mod_name).unwrap();
    let about = metadata::read_mod_metadata(&folder);
    assert_eq!((about.display_name(), about.text("author"), about.notes()), ("夏日: 制冰机", "某人", "备注"));
    assert_eq!((about.tags(), about.text("sourceUrl")), (vec!["夏日".to_owned()], "https://example.org/1"));
    assert!(!library.root.join("Transfer").exists(), "nothing is left on the way");

    // The phone's name for the bundle stays with it, so that both know it is the same.
    let entries = super::compare(&connection).unwrap();
    assert_eq!(entries.iter().map(|entry| entry.side).collect::<Vec<_>>(), [Side::Both]);
    let sent = super::send(&connection, &received.added).unwrap();
    assert_eq!((sent.files, sent.failed.as_slice()), (1, [].as_slice()));
    let (name, file) = phone.received.lock().unwrap().pop().unwrap();
    assert!(name.ends_with("%2Ezip"), "{name}");
    let mut archive = ::zip::ZipArchive::new(std::io::Cursor::new(file)).unwrap();
    assert_eq!(crate::archives::zip::entry_names(&mut archive).unwrap(), ["char_249_mlyss.ab", "说明.txt"]);
    assert_eq!(crate::archives::zip::read(&mut archive, "char_249_mlyss.ab").unwrap(), BUNDLE);

    // Of a package that was converted as a whole a folder is kept. Its bundles go together.
    let kept = library.root.join("OriginalBundles/whole");
    fs::create_dir_all(kept.join("more")).unwrap();
    fs::write(kept.join("a.ab"), BUNDLE).unwrap();
    fs::write(kept.join("说明.txt"), "notes").unwrap();
    let conversion = json!({ "kind": "loose", "original": "OriginalBundles/whole" });
    store::set_json(&store::owner(&folder), "conversion", &conversion).unwrap();
    assert_eq!(identity::source_bundle(&folder), Some(kept.join("a.ab")));
    fs::write(kept.join("more/download"), b"UnityFS\0 under another name").unwrap();
    assert_eq!(identity::source_bundle(&folder), None);
    super::send(&connection, &received.added).unwrap();
    let (_, file) = phone.received.lock().unwrap().pop().unwrap();
    let mut archive = ::zip::ZipArchive::new(std::io::Cursor::new(file)).unwrap();
    assert_eq!(crate::archives::zip::entry_names(&mut archive).unwrap(), ["1/a.ab", "2/download", "说明.txt"]);

    // The same as a file, with a folder for each package.
    let target = library.root.join("手机.zip");
    let mut last = (0, 0);
    let written = super::write_archive(&received.added, &target, &mut |done, total| last = (done, total), &CancelToken::new());
    assert!(written.unwrap().files == 1 && last.0 > 0 && last.0 == last.1);
    let mut archive = crate::archives::zip::open(&target).unwrap();
    let names = crate::archives::zip::entry_names(&mut archive).unwrap();
    assert_eq!(names, ["1/a.ab", "2/download", "说明.txt"].map(|name| format!("夏日_ 制冰机/{name}")));
    assert_eq!(fs::read_dir(&library.root).unwrap().filter(|entry| entry.as_ref().unwrap().file_name().to_string_lossy().contains("export")).count(), 0);
    fake::set(None);
}
