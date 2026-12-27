//! Steam's AppInfo cache. Skip the records for other games, and limit each binary
//! KeyValues read to the indexed record or key table it belongs to.
use std::{
    collections::BTreeMap,
    fs::File,
    io::{BufRead, BufReader, ErrorKind, Read, Seek, SeekFrom},
    path::Path,
};

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Map, Value};

use crate::model::{Metadata, Profile};

trait Binary: BufRead {
    fn word(&mut self) -> Result<u32> {
        let mut bytes = [0; 4];
        self.read_exact(&mut bytes)?;
        Ok(u32::from_le_bytes(bytes))
    }

    fn wide(&mut self) -> Result<u64> {
        let mut bytes = [0; 8];
        self.read_exact(&mut bytes)?;
        Ok(u64::from_le_bytes(bytes))
    }

    fn string(&mut self) -> Result<String> {
        let mut bytes = Vec::new();
        self.take(1_048_577).read_until(0, &mut bytes)?;
        ensure!(bytes.pop() == Some(0), "Steam 缓存中的字符串不完整或过长。");
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn object(&mut self, keys: Option<&[String]>, depth: u8) -> Result<Value> {
        ensure!(depth <= 64, "Steam 缓存数据嵌套过深。");
        let mut fields = Map::new();
        loop {
            let mut tag = [0];
            self.read_exact(&mut tag)?;
            if tag[0] == 8 {
                return Ok(Value::Object(fields));
            }
            let key = match keys {
                Some(table) => table
                    .get(self.word()? as usize)
                    .context("Steam 缓存中的字符串索引无效。")?
                    .clone(),
                None => self.string()?.to_ascii_lowercase(),
            };
            let value = match tag[0] {
                0 => self.object(keys, depth + 1)?,
                1 => Value::String(self.string()?),
                2 | 4 | 6 => Value::String(self.word()?.to_string()),
                3 => Value::String(f32::from_bits(self.word()?).to_string()),
                7 | 10 => Value::String(self.wide()?.to_string()),
                other => bail!("不支持的 Steam 缓存数据类型 {other}。"),
            };
            fields.insert(key, value);
        }
    }
}

impl<R: BufRead> Binary for R {}

fn table(reader: &mut impl BufRead, size: u64, count: u32) -> Result<Vec<String>> {
    ensure!(
        count <= 2_000_000 && u64::from(count) <= size,
        "Steam 缓存中的字符串表无效。"
    );
    let mut data = reader.take(size);
    (0..count)
        .map(|_| Ok(data.string()?.to_ascii_lowercase()))
        .collect()
}

fn record(data: &mut impl BufRead, keys: Option<&[String]>, profile: Profile) -> Result<Metadata> {
    let root = data.object(keys, 0)?;
    let info = &root["appinfo"];
    let depots = &info["depots"];
    let build = depots["branches"]["public"]["buildid"]
        .as_str()
        .unwrap_or_default();
    let exe = info["config"]["launch"]["0"]["executable"]
        .as_str()
        .unwrap_or_default();
    ensure!(
        build.parse::<u32>().is_ok_and(|number| number > 0) && !exe.is_empty(),
        "Steam 缓存缺少游戏启动或版本信息，请打开游戏库页面后重试。"
    );
    let mut packages = BTreeMap::new();
    for (key, depot) in depots.as_object().context("Steam 缓存缺少游戏文件信息。")? {
        if key.parse::<u32>().is_ok()
            && let Some(gid) = depot["manifests"]["public"]["gid"].as_str()
            && gid.parse::<u64>().is_ok_and(|id| id > 0)
        {
            packages.insert(key.clone(), gid.to_owned());
        }
    }
    ensure!(
        !packages.is_empty(),
        "Steam 缓存缺少公开版本的游戏文件信息。"
    );
    Ok(Metadata {
        build: build.to_owned(),
        executable: profile.validate_executable(exe)?,
        depots: packages,
    })
}

// Version 42 indexes each AppID by the low byte of MurmurHash3's fmix32.
fn shard(id: u32) -> u32 {
    let hash = (id ^ (id >> 16)).wrapping_mul(0x85ebca6b);
    let hash = (hash ^ (hash >> 13)).wrapping_mul(0xc2b2ae35);
    (hash ^ (hash >> 16)) & 255
}

fn sharded(mut reader: BufReader<File>, length: u64, profile: Profile) -> Result<Option<Metadata>> {
    let index = reader.word()?;
    let shards = reader.word()?;
    let count = reader.word()?;
    let index_size = u64::from(reader.word()?);
    let key_count = reader.word()?;
    let key_size = u64::from(reader.word()?);
    let data_size = u64::from(reader.word()?);
    reader.wide()?;
    let keys_start = reader.stream_position()? + index_size;
    let data_start = keys_start + key_size;
    ensure!(
        index == shard(profile.app_id) && shards == 256 && data_start + data_size <= length,
        "Steam 缓存分片头无效。"
    );
    for _ in 0..count {
        ensure!(
            reader.stream_position()? + 16 <= keys_start,
            "Steam 缓存分片索引不完整。"
        );
        let id = reader.word()?;
        let offset = u64::from(reader.word()?);
        let size = u64::from(reader.word()?);
        let extra = u64::from(reader.word()?);
        ensure!(
            reader.stream_position()? + extra <= keys_start,
            "Steam 缓存分片索引无效。"
        );
        if id == profile.app_id {
            ensure!(
                size > 20 && offset + size <= data_size,
                "Steam 缓存分片记录无效。"
            );
            reader.seek(SeekFrom::Start(keys_start))?;
            let keys = table(&mut reader, key_size, key_count)?;
            // The record starts with a 20-byte digest.
            reader.seek(SeekFrom::Start(data_start + offset + 20))?;
            return record(&mut reader.take(size - 20), Some(&keys), profile).map(Some);
        }
        reader.seek_relative(extra as i64)?;
    }
    Ok(None)
}

fn legacy(
    mut reader: BufReader<File>,
    length: u64,
    profile: Profile,
    magic: u32,
) -> Result<Option<Metadata>> {
    let mut limit = length;
    let keys = if magic == 0x07564429 {
        limit = reader.wide()?;
        ensure!(
            (16..length).contains(&limit),
            "Steam 缓存中的字符串表无效。"
        );
        reader.seek(SeekFrom::Start(limit))?;
        let count = reader.word()?;
        let keys = table(&mut reader, length - limit - 4, count)?;
        reader.seek(SeekFrom::Start(16))?;
        Some(keys)
    } else {
        None
    };
    let header = if magic == 0x07564427 { 40 } else { 60 };
    while reader.stream_position()? + 8 <= limit {
        let id = reader.word()?;
        if id == 0 {
            break;
        }
        let size = u64::from(reader.word()?);
        ensure!(
            size >= header && reader.stream_position()? + size <= limit,
            "Steam 缓存记录无效。"
        );
        if id == profile.app_id {
            reader.seek_relative(header as i64)?;
            return record(&mut reader.take(size - header), keys.as_deref(), profile).map(Some);
        }
        reader.seek_relative(size as i64)?;
    }
    Ok(None)
}

/// Steam can temporarily remove its cache during a rebuild. A corrupt shard must not
/// silently cause a downgrade to stale data from the legacy file.
pub fn find_metadata(steam: &Path, profile: Profile) -> Result<Option<Metadata>> {
    if steam.as_os_str().is_empty() {
        return Ok(None);
    }
    let cache = steam.join("appcache");
    let path = cache
        .join("appinfo")
        .join(format!("appinfo_{:02x}.vdf", shard(profile.app_id)));
    let file = match File::open(path).or_else(|error| {
        if error.kind() == ErrorKind::NotFound {
            File::open(cache.join("appinfo.vdf"))
        } else {
            Err(error)
        }
    }) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    let length = file.metadata()?.len();
    let mut reader = BufReader::new(file);
    let magic = reader.word()?;
    reader.word()?;
    match magic {
        0x0756442a => sharded(reader, length, profile),
        0x07564427..=0x07564429 => legacy(reader, length, profile, magic),
        _ => bail!("暂不支持此 Steam 缓存格式，请更新 Mira。"),
    }
}

pub fn metadata(steam: &Path, profile: Profile) -> Result<Metadata> {
    find_metadata(steam, profile)?
        .context("未找到游戏版本信息，请将游戏添加到 Steam 库并打开一次库页面。")
}
