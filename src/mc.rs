//! Minecraft versions, loaders, Java, properties and the running server.
use crate::core::*;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{channel, Receiver},
};

const MANIFEST: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";

fn strings(v: &Value, key: &str) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|x| x[key].as_str().map(String::from)).collect()
}

/// Release versions, newest first. Snapshots are left out on purpose.
pub fn versions() -> Res<Vec<String>> {
    let manifest = json(MANIFEST)?;
    Ok(manifest["versions"].as_array().into_iter().flatten()
        .filter(|v| v["type"] == "release")
        .filter_map(|v| v["id"].as_str().map(String::from))
        .collect())
}

fn version_info(version: &str) -> Res<Value> {
    let manifest = json(MANIFEST)?;
    let url = manifest["versions"].as_array().into_iter().flatten()
        .find(|v| v["id"] == version)
        .and_then(|v| v["url"].as_str())
        .ok_or("unknown Minecraft version")?;
    json(url)
}

/// (major, minor, patch): "1.21.4" -> (1,21,4), "26.1" -> (26,1,0).
pub fn parts(version: &str) -> (u32, u32, u32) {
    let mut it = version.split('.').map(|p| p.parse().unwrap_or(0));
    (it.next().unwrap_or(0), it.next().unwrap_or(0), it.next().unwrap_or(0))
}

/// NeoForge numbers follow Minecraft: 1.21.4 -> 21.4.x, 26.1 -> 26.1.0.x
pub fn neoforge_prefix(version: &str) -> String {
    let (a, b, c) = parts(version);
    if a == 1 { format!("{b}.{c}.") } else { format!("{a}.{b}.{c}.") }
}

fn java_bin(dir: &Path) -> Option<PathBuf> {
    let exe = if cfg!(windows) { "java.exe" } else { "java" };
    for root in fs::read_dir(dir).ok()?.flatten() {
        for tail in ["bin", "Contents/Home/bin"] {
            let path = root.path().join(tail).join(exe);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

/// Downloads the Temurin runtime this Minecraft version asks for, once.
pub fn java(major: u32) -> Res<PathBuf> {
    let major = if major == 16 { 17 } else { major };
    let dir = app_dir().join("java").join(major.to_string());
    if let Some(bin) = java_bin(&dir) {
        return Ok(bin);
    }
    let os = if cfg!(windows) { "windows" } else if cfg!(target_os = "macos") { "mac" } else { "linux" };
    // Temurin has no Java 8 for Apple Silicon: the Intel one runs through Rosetta.
    let arch = if cfg!(target_arch = "aarch64") && !(os == "mac" && major == 8) { "aarch64" } else { "x64" };
    let url = format!("https://api.adoptium.net/v3/binary/latest/{major}/ga/{os}/{arch}/jre/hotspot/normal/eclipse");
    let archive = dir.join("java.download");
    download(&url, &archive, None)?;
    if cfg!(windows) {
        unzip(&archive, &dir, "")?;
    } else {
        let gz = flate2::read::GzDecoder::new(fs::File::open(&archive).map_err(e)?);
        tar::Archive::new(gz).unpack(&dir).map_err(e)?;
    }
    let _ = fs::remove_file(archive);
    java_bin(&dir).ok_or_else(|| "Java could not be installed".into())
}

fn run_installer(java: &Path, dir: &Path, args: &[&str]) -> Res<()> {
    let mut command = Command::new(java);
    command.current_dir(dir).args(args);
    hide_window(&mut command);
    let out = command.output().map_err(e)?;
    if !out.status.success() {
        let log = String::from_utf8_lossy(&out.stdout);
        let tail: Vec<_> = log.lines().rev().take(4).collect();
        return Err(format!("installer failed: {}", tail.into_iter().rev().collect::<Vec<_>>().join(" / ")));
    }
    Ok(())
}

fn hide_window(_command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        _command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
}

fn forge_version(version: &str) -> Res<String> {
    let promos = json("https://files.minecraftforge.net/net/minecraftforge/forge/promotions_slim.json")?;
    ["recommended", "latest"].iter()
        .find_map(|kind| promos["promos"][format!("{version}-{kind}")].as_str().map(String::from))
        .ok_or_else(|| format!("Forge does not support {version}"))
}

fn neoforge_version(version: &str) -> Res<String> {
    let list = json("https://maven.neoforged.net/api/maven/versions/releases/net/neoforged/neoforge")?;
    let prefix = neoforge_prefix(version);
    let all: Vec<&str> = list["versions"].as_array().into_iter().flatten()
        .filter_map(Value::as_str)
        .filter(|v| v.starts_with(&prefix))
        .collect();
    all.iter().rev().find(|v| !v.contains("beta") && !v.contains("alpha")).or_else(|| all.last())
        .map(|v| v.to_string())
        .ok_or_else(|| format!("NeoForge does not support {version}"))
}

/// Puts the server files in place. Returns the Java major version it needs.
pub fn install(server: &Server) -> Res<u32> {
    let (dir, version) = (&server.dir, server.version.as_str());
    fs::create_dir_all(dir).map_err(e)?;
    let info = version_info(version)?;
    let major = info["javaVersion"]["majorVersion"].as_u64().unwrap_or(8) as u32;
    let jar = dir.join("server.jar");
    let _ = fs::remove_file(dir.join("easycube-launch.txt"));
    let launch: Vec<String> = match server.loader {
        Loader::Vanilla => {
            let d = &info["downloads"]["server"];
            let url = d["url"].as_str().ok_or("this version has no server download")?;
            download(url, &jar, d["sha1"].as_str())?;
            vec!["-jar".into(), "server.jar".into()]
        }
        Loader::Paper => {
            let build = json(&format!("https://fill.papermc.io/v3/projects/paper/versions/{version}/builds/latest"))
                .map_err(|_| format!("Paper does not support {version}"))?;
            let url = build["downloads"]["server:default"]["url"].as_str().ok_or("Paper has no download")?;
            download(url, &jar, None)?;
            vec!["-jar".into(), "server.jar".into()]
        }
        Loader::Purpur => {
            download(&format!("https://api.purpurmc.org/v2/purpur/{version}/latest/download"), &jar, None)?;
            vec!["-jar".into(), "server.jar".into()]
        }
        Loader::Fabric => {
            let meta = "https://meta.fabricmc.net/v2/versions";
            let loaders = json(&format!("{meta}/loader/{version}"))?;
            let loader = loaders[0]["loader"]["version"].as_str().ok_or(format!("Fabric does not support {version}"))?;
            let installer = strings(&json(&format!("{meta}/installer"))?, "version");
            let installer = installer.first().ok_or("no Fabric installer")?;
            download(&format!("{meta}/loader/{version}/{loader}/{installer}/server/jar"), &jar, None)?;
            vec!["-jar".into(), "server.jar".into()]
        }
        Loader::Quilt => {
            let list = strings(&json("https://meta.quiltmc.org/v3/versions/installer")?, "url");
            let url = list.first().ok_or("no Quilt installer")?;
            let installer = dir.join("quilt-installer.jar");
            download(url, &installer, None)?;
            run_installer(&java(major.max(17))?, dir, &["-jar", "quilt-installer.jar", "install", "server", version, "--download-server", "--install-dir=."])?;
            let _ = fs::remove_file(installer);
            vec!["-jar".into(), "quilt-server-launch.jar".into()]
        }
        Loader::Forge | Loader::NeoForge => {
            let (url, group) = if server.loader == Loader::Forge {
                let full = format!("{version}-{}", forge_version(version)?);
                (format!("https://maven.minecraftforge.net/net/minecraftforge/forge/{full}/forge-{full}-installer.jar"),
                 format!("libraries/net/minecraftforge/forge/{full}"))
            } else {
                let nf = neoforge_version(version)?;
                (format!("https://maven.neoforged.net/releases/net/neoforged/neoforge/{nf}/neoforge-{nf}-installer.jar"),
                 format!("libraries/net/neoforged/neoforge/{nf}"))
            };
            download(&url, &dir.join("installer.jar"), None)?;
            run_installer(&java(major)?, dir, &["-jar", "installer.jar", "--installServer"])?;
            let _ = fs::remove_file(dir.join("installer.jar"));
            let args = format!("{group}/{}", if cfg!(windows) { "win_args.txt" } else { "unix_args.txt" });
            if dir.join(&args).is_file() {
                vec![format!("@{args}")]
            } else {
                // Forge before 1.17, and the newest ones, ship a runnable jar instead.
                let jar = fs::read_dir(dir).map_err(e)?.flatten()
                    .map(|f| f.file_name().to_string_lossy().into_owned())
                    .find(|n| n.starts_with("forge-") && n.ends_with(".jar"))
                    .ok_or("Forge produced no server jar")?;
                vec!["-jar".into(), jar]
            }
        }
    };
    write_atomic(&dir.join("easycube-launch.txt"), format!("{major}\n{}", launch.join("\n")).as_bytes())?;
    java(major)?;
    Ok(major)
}

/// Extra flag closing Log4Shell on old versions.
fn log4j_fix(version: &str, dir: &Path) -> Res<Vec<String>> {
    let (a, minor, patch) = parts(version);
    if a != 1 || !(7..=18).contains(&minor) || (minor == 18 && patch > 0) {
        return Ok(vec![]);
    }
    if minor >= 17 {
        return Ok(vec!["-Dlog4j2.formatMsgNoLookups=true".into()]);
    }
    let (hash, file) = if minor >= 12 {
        ("02937d122c86ce73319ef9975b58896fc1b491d1", "log4j2_112-116.xml")
    } else {
        ("4bb89a97a66f350bc9f73b3ca8509632682aea2e", "log4j2_17-111.xml")
    };
    if !dir.join(file).is_file() {
        download(&format!("https://launcher.mojang.com/v1/objects/{hash}/{file}"), &dir.join(file), Some(hash))?;
    }
    Ok(vec![format!("-Dlog4j.configurationFile={file}")])
}

pub fn accept_eula(dir: &Path) -> Res<()> {
    write_atomic(&dir.join("eula.txt"), b"eula=true\n")
}

// ---- server.properties ----

pub fn read_properties(dir: &Path) -> BTreeMap<String, String> {
    let text = fs::read_to_string(dir.join("server.properties")).unwrap_or_default();
    text.lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.to_string(), unescape(v)))
        .collect()
}

pub fn write_properties(dir: &Path, props: &BTreeMap<String, String>) -> Res<()> {
    let text: String = props.iter().map(|(k, v)| format!("{k}={}\n", escape(v))).collect();
    write_atomic(&dir.join("server.properties"), text.as_bytes())
}

pub fn set_property(dir: &Path, key: &str, value: &str) -> Res<()> {
    let mut props = read_properties(dir);
    props.insert(key.into(), value.into());
    write_properties(dir, &props)
}

/// Java .properties escaping; non-ASCII is written as \uXXXX so every version reads it.
fn escape(value: &str) -> String {
    let mut out = String::new();
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            ':' | '=' => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_ascii() && !c.is_ascii_control() => out.push(c),
            c => {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
        }
    }
    out
}

fn unescape(value: &str) -> String {
    let mut units: Vec<u16> = Vec::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        let c = if c != '\\' {
            c
        } else {
            match chars.next() {
                Some('n') => '\n',
                Some('t') => '\t',
                Some('u') => {
                    let hex: String = chars.by_ref().take(4).collect();
                    units.push(u16::from_str_radix(&hex, 16).unwrap_or(0xfffd));
                    continue;
                }
                Some(other) => other,
                None => break,
            }
        };
        units.extend_from_slice(c.encode_utf16(&mut [0; 2]));
    }
    String::from_utf16_lossy(&units)
}

// ---- game rules ----

/// (name before 1.21.11, name since 1.21.11, is a number)
pub const GAMERULES: &[(&str, &str, bool)] = &[
    ("keepInventory", "keep_inventory", false),
    ("mobGriefing", "mob_griefing", false),
    ("doDaylightCycle", "advance_time", false),
    ("doWeatherCycle", "advance_weather", false),
    ("doMobSpawning", "spawn_mobs", false),
    ("pvp", "pvp", false), // a game rule only since 1.21.9
    ("doFireTick", "", false),
    ("", "fire_spread_radius_around_player", true),
    ("naturalRegeneration", "natural_health_regeneration", false),
    ("doImmediateRespawn", "immediate_respawn", false),
    ("showDeathMessages", "show_death_messages", false),
    ("announceAdvancements", "show_advancement_messages", false),
    ("fallDamage", "fall_damage", false),
    ("fireDamage", "fire_damage", false),
    ("drowningDamage", "drowning_damage", false),
    ("freezeDamage", "freeze_damage", false),
    ("doInsomnia", "spawn_phantoms", false),
    ("doPatrolSpawning", "spawn_patrols", false),
    ("doTraderSpawning", "spawn_wandering_traders", false),
    ("doWardenSpawning", "spawn_wardens", false),
    ("", "spawn_monsters", false),
    ("", "raids", false),
    ("disableRaids", "", false),
    ("doMobLoot", "mob_drops", false),
    ("doTileDrops", "block_drops", false),
    ("doEntityDrops", "entity_drops", false),
    ("doVinesSpread", "spread_vines", false),
    ("", "tnt_explodes", false),
    ("tntExplosionDropDecay", "tnt_explosion_drop_decay", false),
    ("blockExplosionDropDecay", "block_explosion_drop_decay", false),
    ("mobExplosionDropDecay", "mob_explosion_drop_decay", false),
    ("forgiveDeadPlayers", "forgive_dead_players", false),
    ("universalAnger", "universal_anger", false),
    ("waterSourceConversion", "water_source_conversion", false),
    ("lavaSourceConversion", "lava_source_conversion", false),
    ("doLimitedCrafting", "limited_crafting", false),
    ("", "locator_bar", false),
    ("reducedDebugInfo", "reduced_debug_info", false),
    ("sendCommandFeedback", "send_command_feedback", false),
    ("commandBlockOutput", "command_block_output", false),
    ("logAdminCommands", "log_admin_commands", false),
    ("globalSoundEvents", "global_sound_events", false),
    ("spectatorsGenerateChunks", "spectators_generate_chunks", false),
    ("randomTickSpeed", "random_tick_speed", true),
    ("playersSleepingPercentage", "players_sleeping_percentage", true),
    ("spawnRadius", "respawn_radius", true),
    ("maxEntityCramming", "max_entity_cramming", true),
    ("snowAccumulationHeight", "max_snow_accumulation_height", true),
    ("maxCommandChainLength", "max_command_sequence_length", true),
    ("commandModificationBlockLimit", "max_block_modifications", true),
];

/// (command name for this version, is a number)
pub fn gamerules(version: &str) -> Vec<(&'static str, bool)> {
    let new = parts(version) >= (1, 21, 11);
    GAMERULES.iter()
        .map(|&(old, renamed, number)| (if new { renamed } else { old }, number))
        .filter(|(name, _)| !name.is_empty() && (*name != "pvp" || parts(version) >= (1, 21, 9)))
        .collect()
}

// ---- running server ----

pub fn valid_player(name: &str) -> bool {
    (1..=16).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

#[derive(Debug, PartialEq)]
pub enum Event<'a> {
    Ready,
    Join(&'a str),
    Leave(&'a str),
    Saved,
    Other,
}

/// Reads server log lines. Chat lines start with "<name>" so players cannot fake these.
pub fn parse_line(line: &str) -> Event<'_> {
    let Some((_, message)) = line.split_once("]: ") else { return Event::Other };
    if message.starts_with("Done (") && message.contains("For help") {
        return Event::Ready;
    }
    if message.starts_with("Saved the game") {
        return Event::Saved;
    }
    for (suffix, join) in [(" joined the game", true), (" left the game", false)] {
        if let Some(name) = message.strip_suffix(suffix).filter(|n| valid_player(n)) {
            return if join { Event::Join(name) } else { Event::Leave(name) };
        }
    }
    Event::Other
}

pub struct Running {
    child: Child,
    stdin: ChildStdin,
    pub lines: Receiver<String>,
}

impl Running {
    pub fn start(server: &Server) -> Res<Running> {
        let dir = &server.dir;
        let launch = fs::read_to_string(dir.join("easycube-launch.txt")).map_err(|_| "server not installed")?;
        let mut launch = launch.lines();
        let major = launch.next().and_then(|m| m.parse().ok()).ok_or("broken launch file")?;
        let cores = server.cores.max(1) as usize;
        let mut command = Command::new(java(major)?);
        command
            .current_dir(dir)
            .arg(format!("-Xms{}M", server.ram_mb.min(1024)))
            .arg(format!("-Xmx{}M", server.ram_mb))
            .arg(format!("-XX:ActiveProcessorCount={cores}"))
            .args(["-Dfile.encoding=UTF-8", "-Dstdout.encoding=UTF-8"])
            .args(log4j_fix(&server.version, dir)?)
            .args(launch)
            .arg("nogui")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        hide_window(&mut command);
        #[cfg(target_os = "linux")]
        unsafe {
            use std::os::unix::process::CommandExt;
            // Pin before Java starts so every thread inherits it.
            command.pre_exec(move || {
                let mut set: libc::cpu_set_t = std::mem::zeroed();
                for cpu in 0..cores {
                    libc::CPU_SET(cpu, &mut set);
                }
                libc::sched_setaffinity(0, std::mem::size_of_val(&set), &set);
                Ok(())
            });
        }
        let mut child = command.spawn().map_err(e)?;
        #[cfg(windows)]
        unsafe {
            use std::os::windows::io::AsRawHandle;
            let mask = if cores >= usize::BITS as usize { usize::MAX } else { (1usize << cores) - 1 };
            windows_sys::Win32::System::Threading::SetProcessAffinityMask(child.as_raw_handle() as _, mask);
        }
        let (tx, lines) = channel();
        let streams: [Box<dyn std::io::Read + Send>; 2] =
            [Box::new(child.stdout.take().unwrap()), Box::new(child.stderr.take().unwrap())];
        for stream in streams {
            let tx = tx.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream);
                let mut buf = Vec::new();
                // Bytes, not lines(): one badly encoded line must not stop the pipe being drained.
                while reader.read_until(b'\n', &mut buf).is_ok_and(|n| n > 0) {
                    let _ = tx.send(String::from_utf8_lossy(&buf).trim_end().to_string());
                    buf.clear();
                }
            });
        }
        let stdin = child.stdin.take().unwrap();
        Ok(Running { child, stdin, lines })
    }

    pub fn send(&mut self, command: &str) {
        let line = command.replace(['\n', '\r'], " ");
        let _ = writeln!(self.stdin, "{line}");
        let _ = self.stdin.flush();
    }

    /// Some(success) once the process has ended.
    pub fn exited(&mut self) -> Option<bool> {
        self.child.try_wait().ok().flatten().map(|s| s.success())
    }

    pub fn kill(&mut self) {
        let _ = self.child.kill();
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if self.exited().is_none() {
            self.send("stop");
            for _ in 0..300 {
                if self.exited().is_some() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            self.kill();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_lines() {
        assert_eq!(parse_line("[12:00:00] [Server thread/INFO]: Alex joined the game"), Event::Join("Alex"));
        assert_eq!(parse_line("[12:00:00 INFO]: Alex left the game"), Event::Leave("Alex"));
        assert_eq!(parse_line("[x] [y]: <Bob> Alex joined the game"), Event::Other);
        assert_eq!(parse_line("[x]: Done (3.1s)! For help, type \"help\""), Event::Ready);
    }

    #[test]
    fn properties_round_trip() {
        let motd = "§6Salut : a=b\\c\nligne 2 é 😀";
        assert_eq!(unescape(&escape(motd)), motd);
        assert!(escape(motd).is_ascii());
    }

    #[test]
    fn versions_and_rules() {
        assert_eq!(neoforge_prefix("1.21"), "21.0.");
        assert_eq!(neoforge_prefix("1.21.4"), "21.4.");
        assert_eq!(neoforge_prefix("26.1"), "26.1.0.");
        assert!(gamerules("26.4.1").iter().any(|r| r.0 == "keep_inventory"));
        assert!(gamerules("1.21.4").iter().any(|r| r.0 == "keepInventory"));
    }
}
