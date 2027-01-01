//! Talking to AMR: plain HTTP with the code in a header, one request to a connection.

use std::{
    fs,
    io::{self, BufRead, BufReader, Read as _, Write as _},
    net::{SocketAddr, TcpStream},
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};

use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use reqwest::{StatusCode, blocking::Client, redirect::Policy};

use super::{super::identity, address::is_local};
use crate::{
    net::{self, Fetch, Response, errors},
    prelude::*,
};

/// The version of the exchange this manager speaks.
const PROTOCOL: u32 = 1;
const KEY: &str = "X-AMR-Key";
const CONNECT: Duration = Duration::from_secs(6);
/// How long the phone may keep silent in the middle of something.
const STALL: Duration = Duration::from_secs(30);
/// How long a broken transfer waits for the page on the phone to come back.
#[cfg(not(test))]
const PATIENCE: Duration = Duration::from_secs(60);
#[cfg(test)]
const PATIENCE: Duration = Duration::from_secs(2);
const LARGEST_LIST: u64 = 64 << 20;
const LARGEST_PRESETS: u64 = 4 << 20;
const LARGEST_PICTURE: u64 = 16 << 20;

/// The code does not fit, or another one is needed by now.
pub const WRONG_CODE: &str = "transferCode";
/// The phone does not have what it was asked for.
const GONE: &str = "transferGone";
/// The phone answered that it does not take or give this. Asking again changes nothing.
const REFUSED: &str = "transferRefused";

/// An address and its code, which the phone has accepted.
#[derive(Clone)]
pub struct Connection {
    address: SocketAddr,
    code: Arc<str>,
}

/// What the phone says about itself.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Hello {
    pub protocol: u32,
    pub app: String,
    pub device: String,
    /// How many versions its library has.
    pub mods: usize,
    pub game_version: String,
}

/// A version of the phone's library.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteMod {
    pub id: String,
    pub name: String,
    pub author: String,
    pub note: String,
    pub tags: Vec<String>,
    pub link: String,
    /// The game's path of the bundle; empty while the phone does not know it.
    pub bundle: String,
    /// `kind:subject`; empty for a file that has none.
    pub parts: Vec<String>,
    pub file: String,
    pub size: u64,
    pub sha1: String,
    /// The bundle as it was imported there, before its part was cut out.
    pub source: String,
    pub source_size: u64,
    pub imported_at: i64,
    pub in_use: bool,
    pub previews: usize,
}

/// The phone did not answer, or stopped.
fn silent() -> Error {
    Error::msg(t!("desktop.ark.transfer.errors.silent"))
}

fn refusal(status: u16) -> Error {
    let text = |name: &str| t!(&format!("desktop.ark.transfer.errors.{name}"));
    match status {
        401 => coded(WRONG_CODE, text("code")),
        429 => coded(WRONG_CODE, text("tooMany")),
        404 => coded(GONE, text("gone")),
        413 => coded(REFUSED, text("tooLarge")),
        422 => coded(REFUSED, text("damaged")),
        507 => coded(REFUSED, text("noRoom")),
        // Something went wrong there. It can go well the next time.
        500 => Error::msg(text("failed")),
        status => coded(REFUSED, t!("desktop.ark.transfer.errors.status", status = status)),
    }
}

/// The phone is in the same network, so no proxy of the system has a part in this.
fn client() -> &'static Client {
    static CLIENT: LazyLock<Client> = LazyLock::new(|| {
        let builder = Client::builder().user_agent(net::user_agent()).no_proxy().redirect(Policy::none());
        let builder = builder.connect_timeout(CONNECT).timeout(Duration::from_secs(60 * 60)).pool_max_idle_per_host(0);
        builder.build().expect("a client without special settings")
    });
    &CLIENT
}

impl Connection {
    /// Says hello. Fails with [`WRONG_CODE`] when the phone wants another code.
    pub fn open(address: SocketAddr, code: &str) -> Result<(Self, Hello)> {
        ensure!(is_local(address.ip()), t!("desktop.ark.transfer.errors.notLocal"));
        let connection = Self { address, code: code.into() };
        let hello = connection.hello()?;
        Ok((connection, hello))
    }

    pub fn hello(&self) -> Result<Hello> {
        let foreign = || Error::msg(t!("desktop.ark.transfer.errors.foreign"));
        let answer = self.bytes("hello", LARGEST_PRESETS).map_err(|error| {
            if error_code(&error) == Some(GONE) { foreign() } else { error }
        })?;
        let hello: Hello = serde_json::from_slice(&answer).map_err(|_| foreign())?;
        ensure!(hello.protocol > 0, foreign());
        ensure!(hello.protocol <= PROTOCOL, t!("desktop.ark.transfer.errors.newer"));
        Ok(hello)
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    fn request(&self, method: net::Method, path: &str) -> Fetch {
        let url = format!("http://{}/v1/{path}", self.address);
        net::fetch(method, url).client(client()).header(KEY, &self.code).timeout(STALL)
    }

    fn send(&self, request: &Fetch) -> Result<Response> {
        let response = request.send().map_err(|error| if is_canceled(&error) { error } else { silent() })?;
        let status = response.status();
        if status.is_success() || status == StatusCode::RANGE_NOT_SATISFIABLE {
            return Ok(response);
        }
        Err(refusal(status.as_u16()))
    }

    fn bytes(&self, path: &str, limit: u64) -> Result<Vec<u8>> {
        let response = self.send(&self.request(net::Method::GET, path))?;
        let mut body = Vec::new();
        let options = net::DownloadOptions::default().limit(limit).stall(STALL);
        net::save_body(response, &mut body, &options, |_, _| {}, &CancelToken::new()).map_err(|_| silent())?;
        Ok(body)
    }

    /// Every version the phone has.
    pub fn mods(&self) -> Result<Vec<RemoteMod>> {
        #[derive(Deserialize)]
        struct Library {
            mods: Vec<RemoteMod>,
        }
        let library: Library = serde_json::from_slice(&self.bytes("mods", LARGEST_LIST)?).map_err(|_| silent())?;
        Ok(library.mods)
    }

    /// A picture of a version, from 0.
    pub fn preview(&self, id: &str, index: usize) -> Result<Vec<u8>> {
        self.bytes(&format!("mods/{}/previews/{index}", utf8_percent_encode(id, NON_ALPHANUMERIC)), LARGEST_PICTURE)
    }

    /// The presets of the phone, in the exchange form.
    pub fn presets(&self) -> Result<String> {
        String::from_utf8(self.bytes("presets", LARGEST_PRESETS)?).map_err(|_| silent())
    }

    /// Adds presets on the phone and returns how many it took.
    pub fn send_presets(&self, document: &Value) -> Result<usize> {
        let request = self.request(net::Method::POST, "presets").header("Content-Type", "application/json");
        let response = self.send(&request.body(serde_json::to_vec(document)?))?;
        let answer: Value = serde_json::from_slice(&response.bytes().map_err(|_| silent())?).unwrap_or_default();
        Ok(answer["added"].as_u64().unwrap_or_default() as usize)
    }

    /// Gets the bundle of a version. What `target` has of it already, from an earlier try, is
    /// kept, and a break is waited out. `received` gets how much more there is, or less after a
    /// try that was of no use.
    pub fn download(
        &self,
        wanted: &RemoteMod,
        target: &Path,
        received: &mut dyn FnMut(i64),
        cancel: &CancelToken,
    ) -> Result<()> {
        let path = format!("mods/{}/file", utf8_percent_encode(&wanted.id, NON_ALPHANUMERIC));
        let length = || fs::metadata(target).map_or(0, |data| data.len());
        received(length() as i64);
        let (mut heard, mut damaged) = (Instant::now(), false);
        loop {
            cancel.check()?;
            let had = length();
            if had < wanted.size || (had == 0 && wanted.size == 0) {
                match self.continue_download(&path, wanted.size, target, received, cancel) {
                    Ok(()) => {}
                    // Stopped, refused, or the disk of this computer failed.
                    Err(error) if error_code(&error).is_some() || error.downcast_ref::<io::Error>().is_some() => {
                        return Err(error);
                    }
                    Err(error) => {
                        if length() > had {
                            heard = Instant::now();
                        }
                        ensure!(heard.elapsed() < PATIENCE, error);
                        cancel.sleep(Duration::from_secs(2).min(PATIENCE / 4));
                        continue;
                    }
                }
            }
            if wanted.sha1.is_empty() || identity::hash_file(target)?.eq_ignore_ascii_case(&wanted.sha1) {
                return Ok(());
            }
            // The remains of another file, perhaps. Once more from its start.
            received(-(length() as i64));
            fs::remove_file(target)?;
            ensure!(!std::mem::replace(&mut damaged, true), t!("desktop.ark.transfer.errors.damagedHere"));
        }
    }

    fn continue_download(
        &self,
        path: &str,
        size: u64,
        target: &Path,
        received: &mut dyn FnMut(i64),
        cancel: &CancelToken,
    ) -> Result<()> {
        let mut file = fs::OpenOptions::new().create(true).append(true).open(target)?;
        let had = file.metadata()?.len();
        let mut request = self.request(net::Method::GET, path).cancel(cancel);
        if had > 0 {
            request = request.header("Range", format!("bytes={had}-"));
        }
        let response = self.send(&request)?;
        let start = response.headers().get("content-range").and_then(|range| range.to_str().ok());
        let start = start.and_then(|range| range.strip_prefix("bytes ")?.split('-').next()?.parse::<u64>().ok());
        let goes_on = response.status() == StatusCode::PARTIAL_CONTENT && start == Some(had);
        if had > 0 && !goes_on {
            file.set_len(0)?;
            received(-(had as i64));
            // Nothing of the answer fits: it is asked for from the start next time.
            ensure!(response.status() == StatusCode::OK, silent());
        }
        net::copy_body(response, STALL, cancel, |chunk| {
            file.write_all(chunk)?;
            received(chunk.len() as i64);
            Ok(())
        })
        .map_err(|error| if errors::is_network_failure(&error) { silent() } else { error })?;
        ensure!(size == 0 || file.metadata()?.len() >= size, silent());
        Ok(())
    }

    /// Sends a file. The phone asks there what to call it. It is asked first whether it takes
    /// one of this size, so that a refusal comes before the file.
    pub fn upload(&self, name: &str, file: &Path, sent: &mut dyn FnMut(i64), cancel: &CancelToken) -> Result<()> {
        cancel.check()?;
        let digest = identity::hash_file(file)?;
        let mut input = fs::File::open(file)?;
        let size = input.metadata()?.len();
        let stream = TcpStream::connect_timeout(&self.address, CONNECT).map_err(|_| silent())?;
        let result = (|| -> Result<u16> {
            stream.set_nodelay(true)?;
            stream.set_read_timeout(Some(STALL))?;
            stream.set_write_timeout(Some(STALL))?;
            let (mut output, mut answers) = (&stream, BufReader::new(&stream));
            let head = format!(
                "POST /v1/uploads?name={} HTTP/1.1\r\nHost: {}\r\n{KEY}: {}\r\nContent-Length: {size}\r\n\
                 X-Content-SHA1: {digest}\r\nExpect: 100-continue\r\nConnection: close\r\n\r\n",
                utf8_percent_encode(name, NON_ALPHANUMERIC),
                self.address,
                self.code,
            );
            output.write_all(head.as_bytes())?;
            let status = read_status(&mut answers)?;
            if status != 100 {
                return Ok(status);
            }
            let mut buffer = vec![0; 1 << 18];
            loop {
                cancel.check()?;
                let read = input.read(&mut buffer)?;
                if read == 0 {
                    return read_status(&mut answers);
                }
                output.write_all(&buffer[..read])?;
                sent(read as i64);
            }
        })();
        match result {
            Ok(201) => Ok(()),
            Ok(status) => Err(refusal(status)),
            Err(error) if is_canceled(&error) => Err(error),
            Err(_) => Err(silent()),
        }
    }
}

/// The status of an answer, whose head is read to its end.
fn read_status(answers: &mut impl BufRead) -> Result<u16> {
    let mut line = || -> io::Result<String> {
        let mut line = String::new();
        answers.by_ref().take(8192).read_line(&mut line)?;
        Ok(line)
    };
    let first = line()?;
    let status = first.strip_prefix("HTTP/1.").and_then(|rest| rest.split(' ').nth(1)?.trim().parse().ok());
    let status = status.context("not HTTP")?;
    for _ in 0..100 {
        if line()?.trim().is_empty() {
            break;
        }
    }
    Ok(status)
}
