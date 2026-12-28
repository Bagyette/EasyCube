//! Mods, plugins, datapacks, resource packs and modpacks, from Modrinth, CurseForge or a file.
use crate::core::*;
use crate::mc;
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

const MR: &str = "https://api.modrinth.com/v2";
const CF: &str = "https://api.curseforge.com/v1";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Mod,
    Plugin,
    Datapack,
    ResourcePack,
    Modpack,
}

impl Kind {
    pub fn extension(self) -> &'static [&'static str] {
        match self {
            Kind::Mod | Kind::Plugin => &["jar"],
            Kind::Datapack | Kind::ResourcePack => &["zip"],
            Kind::Modpack => &["mrpack", "zip"],
        }
    }
    fn curseforge_class(self) -> u32 {
        match self {
            Kind::Mod => 6,
            Kind::Plugin => 5,
            Kind::Datapack => 6945,
            Kind::ResourcePack => 12,
            Kind::Modpack => 4471,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Source {
    Modrinth,
    CurseForge,
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub id: String,
    pub title: String,
    pub description: String,
    pub downloads: u64,
    pub source: Source,
    pub icon: String,
}

/// Folder holding this kind of content; None for packs that are not dropped in a folder.
pub fn folder(server: &Server, kind: Kind) -> Option<PathBuf> {
    match kind {
        Kind::Mod => Some(server.dir.join("mods")),
        Kind::Plugin => Some(server.dir.join("plugins")),
        Kind::Datapack => Some(server.dir.join(level_name(server)).join("datapacks")),
        _ => None,
    }
}

pub fn level_name(server: &Server) -> String {
    mc::read_properties(&server.dir).remove("level-name")
        .filter(|n| safe_rel(n).is_some())
        .unwrap_or_else(|| "world".into())
}

fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

fn modrinth_loaders(server: &Server, kind: Kind) -> Vec<&'static str> {
    match kind {
        Kind::Plugin => vec!["paper", "spigot", "bukkit", "purpur"],
        Kind::Mod if server.loader == Loader::Quilt => vec!["quilt", "fabric"],
        Kind::Mod | Kind::Modpack => if server.loader.mods() { vec![server.loader.id()] } else { vec![] },
        Kind::Datapack => vec!["datapack"],
        Kind::ResourcePack => vec![],
    }
}

fn cf_loader(loader: Loader) -> Option<u32> {
    match loader {
        Loader::Forge => Some(1),
        Loader::Fabric => Some(4),
        Loader::Quilt => Some(5),
        Loader::NeoForge => Some(6),
        _ => None,
    }
}

fn cf_get(key: &str, path: &str) -> Res<Value> {
    if key.is_empty() {
        return Err("needKey".into());
    }
    get_json(&format!("{CF}{path}"), &[("x-api-key", key)])
}

pub fn search(server: &Server, kind: Kind, source: Source, query: &str, key: &str) -> Res<Vec<Hit>> {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    if source == Source::Modrinth {
        let project_type = match kind {
            Kind::Modpack => "modpack",
            Kind::ResourcePack => "resourcepack",
            Kind::Plugin => "plugin",
            _ => "mod",
        };
        let mut facets = vec![];
        if kind != Kind::Datapack && kind != Kind::Plugin {
            facets.push(json!([format!("project_type:{project_type}")]));
        }
        // A modpack brings its own version and loader, so it is not filtered.
        if kind != Kind::Modpack {
            facets.push(json!([format!("versions:{}", server.version)]));
            let loaders: Vec<String> = modrinth_loaders(server, kind).iter().map(|l| format!("categories:{l}")).collect();
            if !loaders.is_empty() {
                facets.push(json!(loaders));
            }
        }
        if kind == Kind::Mod || kind == Kind::Modpack {
            facets.push(json!(["server_side!=unsupported"]));
        }
        let url = format!("{MR}/search?limit=20&query={}&facets={}", encode(query), encode(&json!(facets).to_string()));
        let res = crate::core::json(&url)?;
        Ok(res["hits"].as_array().into_iter().flatten().map(|h| Hit {
            id: text(&h["project_id"]),
            title: text(&h["title"]),
            description: text(&h["description"]),
            downloads: h["downloads"].as_u64().unwrap_or(0),
            source,
            icon: text(&h["icon_url"]),
        }).collect())
    } else {
        let mut path = format!("/mods/search?gameId=432&classId={}&sortField=2&sortOrder=desc&pageSize=20&searchFilter={}",
            kind.curseforge_class(), encode(query));
        if kind != Kind::Modpack {
            path += &format!("&gameVersion={}", encode(&server.version));
        }
        if let (Kind::Mod, Some(loader)) = (kind, cf_loader(server.loader)) {
            path += &format!("&modLoaderType={loader}");
        }
        let res = cf_get(key, &path)?;
        Ok(res["data"].as_array().into_iter().flatten().map(|h| Hit {
            id: h["id"].to_string(),
            title: text(&h["name"]),
            description: text(&h["summary"]),
            downloads: h["downloadCount"].as_f64().unwrap_or(0.0) as u64,
            source,
            icon: text(&h["logo"]["thumbnailUrl"]),
        }).collect())
    }
}

pub struct RemoteFile {
    pub url: String,
    pub name: String,
    pub sha1: Option<String>,
    requires: Vec<String>,
}

fn cf_sha1(file: &Value) -> Option<String> {
    file["hashes"].as_array()?.iter().find(|h| h["algo"] == 1)?["value"].as_str().map(String::from)
}

/// The newest file of a project that fits this server.
pub fn latest(server: &Server, kind: Kind, source: Source, id: &str, key: &str) -> Res<RemoteFile> {
    let none = || format!("no file for Minecraft {} {}", server.version, server.loader);
    if source == Source::Modrinth {
        let mut url = format!("{MR}/project/{}/version?", encode(id));
        if kind != Kind::Modpack {
            url += &format!("game_versions={}&", encode(&json!([server.version]).to_string()));
            let loaders = modrinth_loaders(server, kind);
            if !loaders.is_empty() {
                url += &format!("loaders={}", encode(&json!(loaders).to_string()));
            }
        }
        let versions = crate::core::json(&url)?;
        let version = versions.as_array().and_then(|a| {
            a.iter().find(|v| v["version_type"] == "release").or_else(|| a.first())
        }).ok_or_else(none)?;
        let files = version["files"].as_array().ok_or_else(none)?;
        let file = files.iter().find(|f| f["primary"] == true).or_else(|| files.first()).ok_or_else(none)?;
        Ok(RemoteFile {
            url: file["url"].as_str().ok_or_else(none)?.into(),
            name: file["filename"].as_str().ok_or_else(none)?.into(),
            sha1: file["hashes"]["sha1"].as_str().map(String::from),
            requires: version["dependencies"].as_array().into_iter().flatten()
                .filter(|d| d["dependency_type"] == "required")
                .filter_map(|d| d["project_id"].as_str().map(String::from))
                .collect(),
        })
    } else {
        let mut path = format!("/mods/{}/files?pageSize=20", encode(id));
        if kind != Kind::Modpack {
            path += &format!("&gameVersion={}", encode(&server.version));
        }
        if let (Kind::Mod, Some(loader)) = (kind, cf_loader(server.loader)) {
            path += &format!("&modLoaderType={loader}");
        }
        let res = cf_get(key, &path)?;
        let files = res["data"].as_array().ok_or_else(none)?;
        let file = files.iter().find(|f| f["releaseType"] == 1).or_else(|| files.first()).ok_or_else(none)?;
        Ok(RemoteFile {
            url: file["downloadUrl"].as_str().ok_or("the author only allows downloads from curseforge.com")?.into(),
            name: file["fileName"].as_str().ok_or_else(none)?.into(),
            sha1: cf_sha1(file),
            requires: file["dependencies"].as_array().into_iter().flatten()
                .filter(|d| d["relationType"] == 3)
                .map(|d| d["modId"].to_string())
                .collect(),
        })
    }
}

fn file_name(name: &str) -> Res<PathBuf> {
    safe_rel(name).filter(|p| p.components().count() == 1).ok_or_else(|| format!("unsafe file name: {name}"))
}

/// Downloads a mod, plugin or datapack along with what it requires.
pub fn add(server: &Server, kind: Kind, source: Source, id: &str, key: &str) -> Res<String> {
    let dir = folder(server, kind).ok_or("not a folder content")?;
    let mut todo = vec![id.to_string()];
    let mut seen = HashSet::new();
    let mut names = vec![];
    while let Some(id) = todo.pop() {
        if !seen.insert(id.clone()) || seen.len() > 30 {
            continue;
        }
        let file = latest(server, kind, source, &id, key)?;
        download(&file.url, &dir.join(file_name(&file.name)?), file.sha1.as_deref())?;
        names.push(file.name);
        todo.extend(file.requires);
    }
    Ok(names.join(", "))
}

pub fn installed(server: &Server, kind: Kind) -> Vec<String> {
    let Some(dir) = folder(server, kind) else { return vec![] };
    let mut names: Vec<String> = fs::read_dir(dir).into_iter().flatten().flatten()
        .map(|f| f.file_name().to_string_lossy().into_owned())
        .filter(|n| {
            let n = n.strip_suffix(".disabled").unwrap_or(n);
            kind.extension().iter().any(|x| n.ends_with(&format!(".{x}")))
        })
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    names
}

pub fn toggle(server: &Server, kind: Kind, name: &str) -> Res<()> {
    let dir = folder(server, kind).ok_or("no folder")?;
    let other = match name.strip_suffix(".disabled") {
        Some(on) => on.to_string(),
        None => format!("{name}.disabled"),
    };
    fs::rename(dir.join(file_name(name)?), dir.join(other)).map_err(e)
}

pub fn import(server: &Server, kind: Kind, file: &Path) -> Res<()> {
    let dir = folder(server, kind).ok_or("no folder")?;
    fs::create_dir_all(&dir).map_err(e)?;
    fs::copy(file, dir.join(file.file_name().ok_or("no file name")?)).map_err(e)?;
    Ok(())
}

// ---- modpacks ----

fn read_entry(pack: &Path, name: &str) -> Option<Value> {
    let mut zip = zip::ZipArchive::new(fs::File::open(pack).ok()?).ok()?;
    let entry = zip.by_name(name).ok()?;
    serde_json::from_reader(entry).ok()
}

/// Installs a .mrpack or a CurseForge zip: sets the server's version and loader, then its files.
pub fn modpack(server: &mut Server, pack: &Path, key: &str) -> Res<()> {
    if let Some(index) = read_entry(pack, "modrinth.index.json") {
        let deps = &index["dependencies"];
        server.version = deps["minecraft"].as_str().ok_or("modpack without Minecraft version")?.into();
        server.loader = [("fabric-loader", Loader::Fabric), ("quilt-loader", Loader::Quilt), ("forge", Loader::Forge), ("neoforge", Loader::NeoForge)]
            .into_iter().find(|(k, _)| deps[k].is_string()).map(|(_, l)| l).unwrap_or(Loader::Vanilla);
        mc::install(server)?;
        for file in index["files"].as_array().into_iter().flatten() {
            if file["env"]["server"] == "unsupported" {
                continue;
            }
            let path = file["path"].as_str().and_then(safe_rel).ok_or("unsafe path in modpack")?;
            let url = file["downloads"][0].as_str().ok_or("modpack file without link")?;
            download(url, &server.dir.join(path), file["hashes"]["sha1"].as_str())?;
        }
        unzip(pack, &server.dir, "overrides/")?;
        unzip(pack, &server.dir, "server-overrides/")
    } else if let Some(manifest) = read_entry(pack, "manifest.json") {
        let mc_info = &manifest["minecraft"];
        server.version = mc_info["version"].as_str().ok_or("modpack without Minecraft version")?.into();
        let loader = mc_info["modLoaders"][0]["id"].as_str().unwrap_or_default();
        server.loader = [("neoforge", Loader::NeoForge), ("forge", Loader::Forge), ("fabric", Loader::Fabric), ("quilt", Loader::Quilt)]
            .into_iter().find(|(k, _)| loader.starts_with(k)).map(|(_, l)| l).unwrap_or(Loader::Vanilla);
        let wanted: Vec<u64> = manifest["files"].as_array().into_iter().flatten().filter_map(|f| f["fileID"].as_u64()).collect();
        if key.is_empty() {
            return Err("needKey".into());
        }
        mc::install(server)?;
        let res: Value = agent().post(&format!("{CF}/mods/files")).set("x-api-key", key)
            .send_json(json!({ "fileIds": wanted })).map_err(e)?.into_json().map_err(e)?;
        let files = res["data"].as_array().cloned().unwrap_or_default();
        let ids: Vec<u64> = files.iter().filter_map(|f| f["modId"].as_u64()).collect();
        let res: Value = agent().post(&format!("{CF}/mods")).set("x-api-key", key)
            .send_json(json!({ "modIds": ids })).map_err(e)?.into_json().map_err(e)?;
        let mut blocked = vec![];
        for file in &files {
            let class = res["data"].as_array().into_iter().flatten()
                .find(|m| m["id"] == file["modId"]).and_then(|m| m["classId"].as_u64());
            if class != Some(6) {
                continue; // resource packs and shaders are of no use to a server
            }
            let name = file["fileName"].as_str().unwrap_or_default();
            match file["downloadUrl"].as_str() {
                Some(url) => download(url, &server.dir.join("mods").join(file_name(name)?), cf_sha1(file).as_deref())?,
                None => blocked.push(name.to_string()),
            }
        }
        let overrides = manifest["overrides"].as_str().unwrap_or("overrides");
        unzip(pack, &server.dir, &format!("{overrides}/"))?;
        if blocked.is_empty() { Ok(()) } else { Err(format!("add these by hand (blocked by their author): {}", blocked.join(", "))) }
    } else {
        Err("not a Modrinth or CurseForge modpack".into())
    }
}

pub fn remote_modpack(server: &mut Server, source: Source, id: &str, key: &str) -> Res<()> {
    let file = latest(server, Kind::Modpack, source, id, key)?;
    let pack = server.dir.join(file_name(&file.name)?);
    download(&file.url, &pack, file.sha1.as_deref())?;
    let result = modpack(server, &pack, key);
    let _ = fs::remove_file(pack);
    result
}
