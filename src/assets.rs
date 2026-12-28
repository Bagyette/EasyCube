//! Real Minecraft textures and loader logos. Nothing of Mojang's is shipped with the app:
//! each computer takes the textures from the official game file, downloaded from Mojang.
use crate::core::*;
use iced::widget::{image::Handle, svg};
use std::{collections::HashMap, fs, io::Read};

const TEXTURES: &[(&str, &str)] = &[
    ("dirt", "block/dirt"), ("home", "item/oak_door"), ("console", "block/command_block_back"),
    ("players", "entity/player/wide/steve"), ("content", "block/crafting_table_front"), ("world", "item/filled_map"),
    ("settings", "item/comparator"), ("cube", "item/nether_star"), ("grass", "block/grass_block_side"),
    ("ram", "item/redstone"), ("cores", "item/clock_00"), ("disk", "block/barrel_side"),
];

#[derive(Clone, Debug, Default)]
pub struct Assets {
    pub textures: HashMap<&'static str, Handle>,
    pub background: Option<Handle>,
    pub loaders: HashMap<String, svg::Handle>,
}

fn handle(image: image::RgbaImage) -> Handle {
    Handle::from_rgba(image.width(), image.height(), image.into_raw())
}

/// The face of a skin, with its second layer on top.
fn face(skin: &image::DynamicImage) -> image::RgbaImage {
    let mut face = skin.crop_imm(8, 8, 8, 8).to_rgba8();
    // Old skins fill the unused hat layer with a solid colour: the game ignores it then, so do we.
    let hat = skin.crop_imm(40, 8, 8, 8).to_rgba8();
    if hat.pixels().any(|p| p[3] < 255) {
        image::imageops::overlay(&mut face, &hat, 0, 0);
    }
    image::imageops::resize(&face, 64, 64, image::imageops::FilterType::Nearest)
}

fn extract() -> Res<()> {
    let dir = app_dir().join("assets");
    if TEXTURES.iter().all(|(name, _)| dir.join(format!("{name}.png")).is_file()) {
        return Ok(());
    }
    let manifest = json("https://piston-meta.mojang.com/mc/game/version_manifest_v2.json")?;
    let latest = &manifest["latest"]["release"];
    let url = manifest["versions"].as_array().into_iter().flatten().find(|v| &v["id"] == latest)
        .and_then(|v| v["url"].as_str()).ok_or("no version")?;
    let client = json(url)?["downloads"]["client"].clone();
    let jar = dir.join("client.jar");
    download(client["url"].as_str().ok_or("no client")?, &jar, client["sha1"].as_str())?;
    let mut zip = zip::ZipArchive::new(fs::File::open(&jar).map_err(e)?).map_err(e)?;
    for (name, path) in TEXTURES {
        // A texture renamed by a new version only leaves its spot empty.
        let Ok(mut entry) = zip.by_name(&format!("assets/minecraft/textures/{path}.png")) else { continue };
        let mut bytes = vec![];
        entry.read_to_end(&mut bytes).map_err(e)?;
        write_atomic(&dir.join(format!("{name}.png")), &bytes)?;
    }
    drop(zip);
    fs::remove_file(jar).map_err(e)
}

fn loader_logos() -> Res<HashMap<String, svg::Handle>> {
    let cache = app_dir().join("assets").join("loaders.json");
    let text = match fs::read_to_string(&cache) {
        Ok(text) => text,
        Err(_) => {
            let text = json("https://api.modrinth.com/v2/tag/loader")?.to_string();
            write_atomic(&cache, text.as_bytes())?;
            text
        }
    };
    let list: serde_json::Value = serde_json::from_str(&text).map_err(e)?;
    Ok(list.as_array().into_iter().flatten()
        .filter_map(|l| Some((l["name"].as_str()?.to_string(), svg::Handle::from_memory(l["icon"].as_str()?.as_bytes().to_vec()))))
        .collect())
}

pub fn load() -> Res<Assets> {
    let loaders = loader_logos().unwrap_or_default();
    extract()?;
    let mut assets = Assets { loaders, ..Assets::default() };
    for (name, _) in TEXTURES {
        let Ok(picture) = image::open(app_dir().join("assets").join(format!("{name}.png"))) else { continue };
        let picture = if *name == "players" {
            face(&picture)
        } else {
            // Animated textures are a column of frames: keep the first.
            let side = picture.width().min(picture.height());
            image::imageops::resize(&picture.crop_imm(0, 0, side, side).to_rgba8(), 64, 64, image::imageops::FilterType::Nearest)
        };
        if *name == "dirt" {
            // The old menu background: dirt tiles, darkened.
            let mut wall = image::RgbaImage::new(2560, 1600);
            for (x, y, pixel) in wall.enumerate_pixels_mut() {
                let [r, g, b, _] = picture.get_pixel(x % 64, y % 64).0;
                *pixel = image::Rgba([(r as u32 * 28 / 100) as u8, (g as u32 * 28 / 100) as u8, (b as u32 * 28 / 100) as u8, 255]);
            }
            assets.background = Some(handle(wall));
        }
        assets.textures.insert(name, handle(picture));
    }
    Ok(assets)
}

fn fetch_image(url: &str) -> Option<image::DynamicImage> {
    let url = url.replacen("http://", "https://", 1);
    if !url.starts_with("https://") {
        return None;
    }
    let mut bytes = vec![];
    agent().get(&url).call().ok()?.into_reader().take(2 << 20).read_to_end(&mut bytes).ok()?;
    image::load_from_memory(&bytes).ok()
}

/// A project's own logo, from Modrinth or CurseForge.
pub fn project_icon(url: &str) -> Option<Handle> {
    Some(handle(fetch_image(url)?.thumbnail(96, 96).to_rgba8()))
}

/// The real skin face of a player, asked to Mojang.
pub fn head(name: &str) -> Option<Handle> {
    if !crate::mc::valid_player(name) {
        return None;
    }
    let id = json(&format!("https://api.mojang.com/users/profiles/minecraft/{name}")).ok()?["id"].as_str()?.to_string();
    if !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let profile = json(&format!("https://sessionserver.mojang.com/session/minecraft/profile/{id}")).ok()?;
    let packed = profile["properties"][0]["value"].as_str()?;
    let textures: serde_json::Value = serde_json::from_slice(&base64(packed)).ok()?;
    let skin = textures["textures"]["SKIN"]["url"].as_str()?;
    Some(handle(face(&fetch_image(skin)?)))
}

fn base64(text: &str) -> Vec<u8> {
    let (mut bits, mut count, mut out) = (0u32, 0, vec![]);
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        bits = (bits << 6) | u32::from(v);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn decodes_base64() {
        assert_eq!(super::base64("eyJhIjoxfQ=="), br#"{"a":1}"#);
    }
}
