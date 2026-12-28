//! Config, folders, HTTP and file helpers.
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;
use sha1::{Digest, Sha1};
use std::{collections::BTreeMap, fs, io, path::{Component, Path, PathBuf}};

pub type Res<T> = Result<T, String>;

pub fn e<E: std::fmt::Display>(err: E) -> String {
    err.to_string()
}

pub const UA: &str = concat!("EasyCube/", env!("CARGO_PKG_VERSION"), " (+https://cube.yt)");

pub const MAX_SERVERS: usize = 2;

/// Every ending a free address can have; the service accepts exactly these.
pub const SUFFIXES: [&str; 8] = ["mc.cube.yt", "gg.cube.yt", "ez.cube.yt", "ec.cube.yt", "mc.paw.lat", "gg.paw.lat", "ez.paw.lat", "ec.paw.lat"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Loader {
    Vanilla,
    #[default]
    Paper,
    Purpur,
    Fabric,
    Quilt,
    Forge,
    NeoForge,
}

impl Loader {
    pub const ALL: [Loader; 7] = [Self::Paper, Self::Vanilla, Self::Fabric, Self::Forge, Self::NeoForge, Self::Quilt, Self::Purpur];
    pub fn id(self) -> &'static str {
        match self {
            Self::Vanilla => "vanilla",
            Self::Paper => "paper",
            Self::Purpur => "purpur",
            Self::Fabric => "fabric",
            Self::Quilt => "quilt",
            Self::Forge => "forge",
            Self::NeoForge => "neoforge",
        }
    }
    pub fn plugins(self) -> bool {
        matches!(self, Self::Paper | Self::Purpur)
    }
    pub fn mods(self) -> bool {
        matches!(self, Self::Fabric | Self::Quilt | Self::Forge | Self::NeoForge)
    }
}

impl std::fmt::Display for Loader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Vanilla => "Vanilla",
            Self::Paper => "Paper",
            Self::Purpur => "Purpur",
            Self::Fabric => "Fabric",
            Self::Quilt => "Quilt",
            Self::Forge => "Forge",
            Self::NeoForge => "NeoForge",
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Server {
    pub id: String,
    pub name: String,
    pub dir: PathBuf,
    pub version: String,
    pub loader: Loader,
    pub ram_mb: u32,
    pub cores: u32,
    pub disk_gb: u32,
    pub port: u16,
    pub op: String,
    pub gamerules: BTreeMap<String, String>,
    pub auto_restart: bool,
    pub backup_hours: u32,
    pub backup_keep: u32,
    pub upnp: bool,
    pub public_address: bool,
    pub address: String,
    /// Wanted address: name (empty = two random words) and suffix.
    pub address_name: String,
    pub suffix: String,
    pub token: String,
    pub custom_domain: String,
    pub pack_file: bool,
    pub installed: bool,
}

impl Default for Server {
    fn default() -> Self {
        Server {
            id: String::new(), name: String::new(), dir: PathBuf::new(), version: String::new(),
            loader: Loader::Paper, ram_mb: 4096, cores: 2, disk_gb: 20, port: 25565, op: String::new(),
            gamerules: BTreeMap::new(), auto_restart: true, backup_hours: 0, backup_keep: 5,
            upnp: true, public_address: true, address: String::new(), address_name: String::new(), suffix: SUFFIXES[0].into(), token: String::new(),
            custom_domain: String::new(), pack_file: false, installed: false,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub lang: String,
    pub curseforge_key: String,
    /// The user asked not to be in the public counters.
    pub no_stats: bool,
    pub servers: Vec<Server>,
}

pub fn app_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("EASYCUBE_HOME") {
        return dir.into();
    }
    directories::ProjectDirs::from("yt", "cube", "EasyCube")
        .map(|d| d.data_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from("easycube-data"))
}

impl Config {
    pub fn load() -> Config {
        let path = app_dir().join("config.json");
        match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|_| {
                // Keep the unreadable file: saving would otherwise wipe the server list.
                let _ = fs::copy(&path, path.with_extension("json.broken"));
                Config::default()
            }),
            Err(_) => Config::default(),
        }
    }
    pub fn save(&self) -> Res<()> {
        write_atomic(&app_dir().join("config.json"), &serde_json::to_vec_pretty(self).map_err(e)?)
    }
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> Res<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(e)?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, bytes).map_err(e)?;
    fs::rename(&tmp, path).map_err(e)
}

pub fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .user_agent(UA)
        .timeout_connect(std::time::Duration::from_secs(15))
        .timeout_read(std::time::Duration::from_secs(60))
        .build()
}

pub fn get_json<T: DeserializeOwned>(url: &str, headers: &[(&str, &str)]) -> Res<T> {
    let mut req = agent().get(url);
    for (k, v) in headers {
        req = req.set(k, v);
    }
    req.call().map_err(e)?.into_json().map_err(e)
}

pub fn json(url: &str) -> Res<Value> {
    get_json(url, &[])
}

/// Downloads through a temporary file; checks the SHA-1 when the source publishes one.
pub fn download(url: &str, dest: &Path, sha1: Option<&str>) -> Res<()> {
    if !url.starts_with("https://") {
        return Err(format!("refused non-HTTPS download: {url}"));
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(e)?;
    }
    let mut part = dest.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let mut reader = agent().get(url).call().map_err(e)?.into_reader();
    let mut file = fs::File::create(&part).map_err(e)?;
    io::copy(&mut reader, &mut file).map_err(e)?;
    drop(file);
    if let Some(expected) = sha1 {
        if !expected.eq_ignore_ascii_case(&file_sha1(&part)?) {
            let _ = fs::remove_file(&part);
            return Err(format!("corrupted download: {url}"));
        }
    }
    fs::rename(&part, dest).map_err(e)
}

pub fn file_sha1(path: &Path) -> Res<String> {
    let mut hash = Sha1::new();
    io::copy(&mut fs::File::open(path).map_err(e)?, &mut hash).map_err(e)?;
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// A relative path that stays inside its folder, or None.
pub fn safe_rel(path: &str) -> Option<PathBuf> {
    let path = PathBuf::from(path.replace('\\', "/"));
    let ok = !path.as_os_str().is_empty()
        && path.components().all(|c| matches!(c, Component::Normal(_)))
        && !path.to_string_lossy().contains(':');
    ok.then_some(path)
}

pub fn dir_size(path: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(path) else { return 0 };
    entries
        .flatten()
        .map(|entry| match entry.metadata() {
            Ok(m) if m.is_dir() => dir_size(&entry.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

pub fn unzip(archive: &Path, dest: &Path, prefix: &str) -> Res<()> {
    let mut zip = zip::ZipArchive::new(fs::File::open(archive).map_err(e)?).map_err(e)?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(e)?;
        let Some(rel) = entry.name().strip_prefix(prefix).and_then(safe_rel) else { continue };
        let out = dest.join(rel);
        if entry.is_dir() {
            fs::create_dir_all(&out).map_err(e)?;
            continue;
        }
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent).map_err(e)?;
        }
        io::copy(&mut entry, &mut fs::File::create(&out).map_err(e)?).map_err(e)?;
    }
    Ok(())
}

pub fn zip_dirs(root: &Path, dirs: &[String], dest: &Path) -> Res<()> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(e)?;
    }
    let part = dest.with_extension("part");
    let mut zip = zip::ZipWriter::new(fs::File::create(&part).map_err(e)?);
    let options = zip::write::SimpleFileOptions::default().large_file(true);
    let mut todo: Vec<PathBuf> = dirs.iter().map(PathBuf::from).filter(|d| root.join(d).is_dir()).collect();
    if todo.is_empty() {
        return Err("no world to save yet".into());
    }
    while let Some(rel) = todo.pop() {
        for entry in fs::read_dir(root.join(&rel)).map_err(e)? {
            let entry = entry.map_err(e)?;
            let child = rel.join(entry.file_name());
            if entry.file_type().map_err(e)?.is_dir() {
                todo.push(child);
            } else if entry.file_name() != "session.lock" {
                zip.start_file(child.to_string_lossy().replace('\\', "/"), options).map_err(e)?;
                io::copy(&mut fs::File::open(entry.path()).map_err(e)?, &mut zip).map_err(e)?;
            }
        }
    }
    zip.finish().map_err(e)?;
    fs::rename(&part, dest).map_err(e)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paths_cannot_escape() {
        for bad in ["../x", "a/../../x", "/etc/passwd", "C:\\x", "..\\x", ""] {
            assert!(safe_rel(bad).is_none(), "{bad}");
        }
        assert_eq!(safe_rel("mods/a.jar"), Some(PathBuf::from("mods/a.jar")));
    }
}
