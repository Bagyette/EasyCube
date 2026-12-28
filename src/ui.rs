//! The window.
use crate::assets::{self, Assets};
use crate::content::{self, Hit, Kind, Source};
use crate::core::*;
use crate::{i18n, mc, net};
use iced::widget::{button, checkbox, column, container, image, pick_list, row, rule, scrollable, slider, space, stack, svg, text, text_input, toggler, Column, Row};
use iced::{window, Alignment, Background, Color, Element, Fill, Font, Subscription, Task, Theme};
use std::{collections::{BTreeMap, HashMap, VecDeque}, fs, path::PathBuf, time::{Duration, Instant}};

const BG: Color = Color::from_rgb8(0x1b, 0x1d, 0x20);
const SURFACE: Color = Color::from_rgba8(0x14, 0x15, 0x17, 0.88);
const STONE: Color = Color::from_rgb8(0x4a, 0x4d, 0x52);
const TEXT: Color = Color::from_rgb8(0xf4, 0xf4, 0xf0);
const MUTED: Color = Color::from_rgb8(0xbd, 0xc0, 0xc4);
const ORANGE: Color = Color::from_rgb8(0xf2, 0x8c, 0x28);
const GREEN: Color = Color::from_rgb8(0x6c, 0xe0, 0x6c);
const RED: Color = Color::from_rgb8(0xff, 0x7a, 0x6b);
const PIXEL: Font = Font::with_name("Monocraft");

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Tab { #[default] Home, Console, Players, Content, World, Settings, Cube }
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum World { #[default] Rules, Datapacks, Pack, Backups }
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Settings { #[default] Game, Network, Machine, Server }

#[derive(Clone, Copy, PartialEq)]
enum Status { Offline, Starting, Online, Stopping }

#[derive(Clone, Debug, PartialEq)]
pub struct Choice(pub String, pub String);
impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(&self.1) }
}

#[derive(Clone, Debug)]
pub enum Field { Name, Pseudo, Version, Domain, Port, Command, Player, Query, PackUrl, CfKey, Address }

#[derive(Clone, Debug)]
pub enum Msg {
    Tick, Refresh, Stats(Res<net::Stats>), CountMe(bool), Sent, Tab(Tab), World(World), Settings(Settings), Select(Choice), Language(Choice), Input(Field, String),
    // wizard
    New, CancelNew, Versions(Res<Vec<String>>), Loader(Loader), Ram(u32), Cores(u32), Disk(u32),
    PickFolder, PickModpack, Eula(bool), Create, Installed(Box<Server>, Res<()>),
    // running
    Start, Stop, Kill, Online(String, Res<(String, String)>), Port(net::Ports), Send, PlayerDo(&'static str, String),
    // content
    Kind(Kind), Source(Source), Search, Found(Res<Vec<Hit>>), Install(Hit), Done(Res<String>), ModpackDone(Box<Server>, Res<()>),
    Toggle(String), Remove(String), Import,
    // world
    Rule(String, Option<String>), Translations(Res<BTreeMap<String, String>>), PackFile, PackLink, PackNone, PackRequired(bool),
    Backup, BackupDone(Res<()>), Restore(PathBuf), BackupHours(u32), BackupKeep(u32),
    // settings
    Prop(String, String), Icon, SaveProps, Upnp(bool), Public(bool), Suffix(String), Claim, AutoRestart(bool),
    Assets(Res<Assets>), IconLoaded(String, Option<image::Handle>), HeadLoaded(String, Option<image::Handle>),
    Reinstall, AskDelete(bool), Delete, OpenFolder, Open(&'static str), Copy(String), CloseWindow(window::Id),
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(work).await.expect("background task")
}

fn task<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static, msg: impl Fn(T) -> Msg + Send + 'static) -> Task<Msg> {
    Task::perform(blocking(work), msg)
}

struct Active {
    id: String,
    process: mc::Running,
    status: Status,
    players: Vec<String>,
    last_backup: Instant,
    last_claim: Instant,
    /// Random, new at each start: tells running servers apart in the counters.
    ping_id: String,
    _pack: Option<net::FileServer>,
}

pub struct App {
    config: Config,
    selected: usize,
    tab: Tab,
    world: World,
    settings: Settings,
    draft: Option<Server>,
    modpack: Option<PathBuf>,
    eula: bool,
    versions: Vec<String>,
    max_ram: u32,
    max_cores: u32,
    busy: bool,
    notice: Option<(String, bool)>,
    active: Option<Active>,
    log: VecDeque<String>,
    crashes: Vec<Instant>,
    ports: Option<net::Ports>,
    command: String,
    player: String,
    kind: Kind,
    source: Source,
    query: String,
    hits: Vec<Hit>,
    props: BTreeMap<String, String>,
    pack_url: String,
    rules_text: BTreeMap<String, String>,
    disk_used: u64,
    disk_checked: Instant,
    confirm_delete: bool,
    closing: Option<window::Id>,
    assets: Assets,
    icons: HashMap<String, image::Handle>,
    heads: HashMap<String, image::Handle>,
    stats: Option<net::Stats>,
}

pub fn boot() -> (App, Task<Msg>) {
    let mut config = Config::load();
    if config.lang.is_empty() {
        config.lang = i18n::system();
    }
    let mut system = sysinfo::System::new();
    system.refresh_memory();
    let mut app = App {
        selected: 0, tab: Tab::Home, world: World::Rules, settings: Settings::Game, draft: None, modpack: None,
        eula: false, versions: vec![],
        max_ram: (system.total_memory() / 1024 / 1024) as u32,
        max_cores: std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(2),
        busy: false, notice: None, active: None, log: VecDeque::new(), crashes: vec![], ports: None,
        command: String::new(), player: String::new(), kind: Kind::Mod, source: Source::Modrinth,
        query: String::new(), hits: vec![], props: BTreeMap::new(), pack_url: String::new(),
        rules_text: BTreeMap::new(), disk_used: 0, disk_checked: Instant::now(), confirm_delete: false,
        closing: None, assets: Assets::default(), icons: HashMap::new(), heads: HashMap::new(), stats: None, config,
    };
    app.selected_changed();
    let tasks = Task::batch([task(mc::versions, Msg::Versions), app.translations(), task(assets::load, Msg::Assets), app.head(), task(net::stats, Msg::Stats)]);
    (app, tasks)
}

/// Official game rule names in the chosen language, taken from Minecraft's own assets.
fn rule_names(lang: String) -> Res<BTreeMap<String, String>> {
    let code = match lang.as_str() {
        "de" => "de_de", "es" => "es_es", "fr" => "fr_fr", "hi" => "hi_in", "id" => "id_id", "it" => "it_it",
        "ja" => "ja_jp", "ko" => "ko_kr", "nl" => "nl_nl", "pl" => "pl_pl", "pt" => "pt_br", "ru" => "ru_ru",
        "tr" => "tr_tr", "uk" => "uk_ua", "vi" => "vi_vn", "zh" => "zh_cn",
        _ => return Ok(BTreeMap::new()),
    };
    let cache = app_dir().join(format!("rules-{code}.json"));
    if let Ok(found) = fs::read(&cache).map_err(e).and_then(|b| serde_json::from_slice(&b).map_err(e)) {
        return Ok(found);
    }
    let manifest = json("https://piston-meta.mojang.com/mc/game/version_manifest_v2.json")?;
    let latest = &manifest["latest"]["release"];
    let url = manifest["versions"].as_array().into_iter().flatten().find(|v| &v["id"] == latest)
        .and_then(|v| v["url"].as_str()).ok_or("no version")?;
    let index = json(json(url)?["assetIndex"]["url"].as_str().ok_or("no assets")?)?;
    let hash = index["objects"][format!("minecraft/lang/{code}.json")]["hash"].as_str().ok_or("no language")?.to_string();
    let all: BTreeMap<String, String> = get_json(&format!("https://resources.download.minecraft.net/{}/{hash}", &hash[..2]), &[])?;
    let rules: BTreeMap<String, String> = all.into_iter().filter(|(k, _)| k.starts_with("gamerule.")).collect();
    write_atomic(&cache, &serde_json::to_vec(&rules).map_err(e)?)?;
    Ok(rules)
}

/// 32 hex digits, different at every start and on every computer.
fn random_id(seed: &str) -> String {
    use std::hash::{BuildHasher, Hasher, RandomState};
    let half = || {
        let mut h = RandomState::new().build_hasher();
        h.write(seed.as_bytes());
        h.finish()
    };
    format!("{:016x}{:016x}", half(), half())
}

fn slug(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let s = s.trim_matches('-').to_string();
    if s.is_empty() { "server".into() } else { s }
}

/// Takes the wanted name; without one, tries to get the previous one back, else two new words.
fn claim(server: &Server) -> Task<Msg> {
    let (id, s) = (server.id.clone(), server.clone());
    task(move || {
        let chosen = !s.address_name.is_empty();
        let previous = s.address.split_once('.').filter(|(_, end)| *end == s.suffix).map_or("", |(name, _)| name);
        let name = if chosen { s.address_name.as_str() } else { previous };
        match net::claim(s.port, &s.token, name, &s.suffix) {
            Err(err) if err == "taken" && !chosen => net::claim(s.port, &s.token, "", &s.suffix),
            other => other,
        }
    }, move |r| Msg::Online(id.clone(), r))
}

/// Keeps the current name while the server runs, whatever is being typed in the settings.
fn check_in(server: &Server) -> Task<Msg> {
    match server.address.split_once('.') {
        Some((name, suffix)) => claim(&Server { address_name: name.into(), suffix: suffix.into(), ..server.clone() }),
        None => claim(server),
    }
}

fn new_server(app: &App) -> Server {
    let n = app.config.servers.len() + 1;
    let port = (25565..).step_by(2).find(|p| app.config.servers.iter().all(|s| s.port != *p)).unwrap_or(25565);
    Server {
        name: format!("{} {n}", i18n::tr(&app.config.lang, "server")),
        version: app.versions.first().cloned().unwrap_or_default(),
        ram_mb: (app.max_ram / 2).clamp(1024, 4096),
        cores: (app.max_cores / 2).max(1),
        port,
        ..Server::default()
    }
}

fn backups(server: &Server) -> Vec<PathBuf> {
    let mut list: Vec<PathBuf> = fs::read_dir(server.dir.join("backups")).into_iter().flatten().flatten()
        .map(|f| f.path()).filter(|p| p.extension().is_some_and(|x| x == "zip")).collect();
    list.sort();
    list.reverse();
    list
}

fn world_dirs(server: &Server) -> [String; 3] {
    let level = content::level_name(server);
    [level.clone(), format!("{level}_nether"), format!("{level}_the_end")]
}

fn make_backup(server: &Server) -> Res<()> {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(e)?.as_secs();
    zip_dirs(&server.dir, &world_dirs(server), &server.dir.join("backups").join(format!("{stamp}.zip")))?;
    for old in backups(server).into_iter().skip(server.backup_keep.max(1) as usize) {
        fs::remove_file(old).map_err(e)?;
    }
    Ok(())
}

fn restore(server: &Server, backup: &std::path::Path) -> Res<()> {
    // The current world goes to the bin, never straight to oblivion.
    for dir in world_dirs(server) {
        let path = server.dir.join(dir);
        if path.is_dir() {
            trash::delete(path).map_err(e)?;
        }
    }
    unzip(backup, &server.dir, "")
}

fn set_icon(server: &Server, file: &std::path::Path) -> Res<()> {
    let image = ::image::open(file).map_err(e)?;
    image.resize_to_fill(64, 64, ::image::imageops::FilterType::Lanczos3)
        .save(server.dir.join("server-icon.png")).map_err(e)
}

impl App {
    fn t(&self, key: &str) -> &'static str {
        i18n::tr(&self.config.lang, key)
    }
    fn server(&self) -> Option<&Server> {
        self.config.servers.get(self.selected)
    }
    fn is_running(&self) -> bool {
        self.server().is_some_and(|s| self.active.as_ref().is_some_and(|a| a.id == s.id))
    }
    fn status(&self) -> Status {
        if self.is_running() { self.active.as_ref().map_or(Status::Offline, |a| a.status) } else { Status::Offline }
    }
    fn save(&mut self) {
        if let Err(err) = self.config.save() {
            self.notice = Some((err, true));
        }
    }
    fn edit(&mut self, change: impl FnOnce(&mut Server)) {
        if let Some(server) = self.config.servers.get_mut(self.selected) {
            change(server);
            self.save();
        }
    }
    fn report(&mut self, result: Res<String>) {
        self.notice = match result {
            Ok(ok) if ok.is_empty() => None,
            Ok(ok) => Some((ok, false)),
            Err(err) if err == "needKey" => Some((self.t("needKey").into(), true)),
            Err(err) => Some((err, true)),
        };
    }
    fn translations(&self) -> Task<Msg> {
        let lang = self.config.lang.clone();
        task(move || rule_names(lang), Msg::Translations)
    }
    fn head(&self) -> Task<Msg> {
        let Some(name) = self.server().map(|s| s.op.clone()).filter(|n| !n.is_empty()) else { return Task::none() };
        task(move || (assets::head(&name), name), |(head, name)| Msg::HeadLoaded(name, head))
    }

    /// A game texture, or an empty spot of the same size until it is there.
    fn texture<'a>(&self, name: &str, size: u32) -> Element<'a, Msg> {
        match self.assets.textures.get(name) {
            Some(handle) => picture(handle.clone(), size),
            None => space().width(size).height(size).into(),
        }
    }

    fn face<'a>(&self, name: &str, size: u32) -> Element<'a, Msg> {
        match self.heads.get(name) {
            Some(handle) => picture(handle.clone(), size),
            None => self.texture("players", size),
        }
    }

    fn selected_changed(&mut self) {
        self.hits.clear();
        self.confirm_delete = false;
        self.disk_used = 0;
        if let Some(server) = self.server().cloned() {
            self.props = mc::read_properties(&server.dir);
            self.kind = if server.loader.plugins() { Kind::Plugin } else { Kind::Mod };
            self.disk_used = dir_size(&server.dir);
        }
    }

    fn command_to_server(&mut self, command: &str) {
        if let Some(active) = &mut self.active {
            active.process.send(command);
        }
    }

    fn start(&mut self) -> Task<Msg> {
        let Some(server) = self.server().cloned() else { return Task::none() };
        if self.active.is_some() {
            self.report(Err(self.t("stopFirst").into()));
            return Task::none();
        }
        self.disk_used = dir_size(&server.dir);
        if self.disk_used > u64::from(server.disk_gb) << 30 {
            self.report(Err(self.t("diskFull").into()));
            return Task::none();
        }
        let prepared = mc::set_property(&server.dir, "server-port", &server.port.to_string())
            .and_then(|_| mc::Running::start(&server));
        let process = match prepared {
            Ok(process) => process,
            Err(err) => {
                self.report(Err(err));
                return Task::none();
            }
        };
        let file = server.dir.join("easycube-pack.zip");
        let pack = (server.pack_file && file.is_file())
            .then(|| net::FileServer::start(server.port + 1, file).ok())
            .flatten();
        self.log.clear();
        self.notice = None;
        self.ports = None;
        self.active = Some(Active {
            id: server.id.clone(), process, status: Status::Starting, players: vec![],
            last_backup: Instant::now(), last_claim: Instant::now(), ping_id: random_id(&server.id), _pack: pack,
        });
        let mut tasks = vec![];
        if server.upnp {
            let (port, has_pack) = (server.port, server.pack_file);
            tasks.push(task(move || {
                if has_pack {
                    net::open_port(port + 1);
                }
                net::open_port(port)
            }, Msg::Port));
        }
        if server.public_address {
            tasks.push(claim(&server));
        }
        Task::batch(tasks)
    }

    fn stop(&mut self) {
        if let Some(active) = &mut self.active {
            active.status = Status::Stopping;
            active.process.send("stop");
        }
    }

    fn backup(&mut self) -> Task<Msg> {
        let Some(server) = self.server().cloned() else { return Task::none() };
        if self.is_running() && self.status() != Status::Online {
            return Task::none();
        }
        self.busy = true;
        if self.is_running() {
            self.command_to_server("save-off");
            self.command_to_server("save-all flush");
            // The zip starts when the server answers "Saved the game".
            Task::none()
        } else {
            task(move || make_backup(&server), Msg::BackupDone)
        }
    }

    /// Drains the server output and follows its life.
    fn tick(&mut self) -> Task<Msg> {
        let Some(active) = &mut self.active else { return Task::none() };
        let Some(server) = self.config.servers.iter().find(|s| s.id == active.id).cloned() else { return Task::none() };
        let mut tasks = vec![];
        let exited = active.process.exited();
        let counted = !self.config.no_stats;
        let ping = |id: String, players: usize, stop: bool| task(move || net::ping(&id, players, stop), |()| Msg::Sent);
        while let Ok(line) = active.process.lines.try_recv() {
            match mc::parse_line(&line) {
                mc::Event::Ready => {
                    active.status = Status::Online;
                    if counted {
                        tasks.push(ping(active.ping_id.clone(), 0, false));
                    }
                    for (rule, value) in &server.gamerules {
                        active.process.send(&format!("gamerule {rule} {value}"));
                    }
                    if mc::valid_player(&server.op) {
                        active.process.send(&format!("op {}", server.op));
                    }
                }
                mc::Event::Join(name) => {
                    active.players.push(name.into());
                    if !self.heads.contains_key(name) {
                        let name = name.to_string();
                        tasks.push(task(move || (assets::head(&name), name), |(head, name)| Msg::HeadLoaded(name, head)));
                    }
                }
                mc::Event::Leave(name) => active.players.retain(|p| p != name),
                mc::Event::Saved if self.busy => {
                    let server = server.clone();
                    tasks.push(task(move || make_backup(&server), Msg::BackupDone));
                }
                _ => {}
            }
            self.log.push_back(line);
            if self.log.len() > 400 {
                self.log.pop_front();
            }
        }
        if let Some(clean) = exited {
            let wanted = active.status == Status::Stopping;
            let ping_id = active.ping_id.clone();
            self.active = None;
            self.busy = false;
            let (port, upnp) = (server.port, server.upnp);
            let token = server.token.clone();
            let close_ports = move || {
                if counted {
                    net::ping(&ping_id, 0, true);
                }
                if !token.is_empty() {
                    let _ = net::release(&token);
                }
                if upnp {
                    net::close_port(port);
                    net::close_port(port + 1);
                }
            };
            if let Some(window) = self.closing {
                return Task::future(blocking(close_ports)).discard().chain(window::close(window));
            }
            tasks.push(Task::future(blocking(close_ports)).discard());
            if !wanted && !clean {
                self.crashes.retain(|t| t.elapsed() < Duration::from_secs(600));
                self.crashes.push(Instant::now());
                if server.auto_restart && self.crashes.len() <= 3 && self.server().is_some_and(|s| s.id == server.id) {
                    let restart = self.start();
                    self.notice = Some((self.t("restarting").into(), true));
                    // Not the close-ports task: it would race the new opening.
                    return restart;
                }
                self.notice = Some((self.t("crashed").into(), true));
                self.tab = Tab::Console;
            }
            return Task::batch(tasks);
        }
        if active.status != Status::Stopping && active.last_claim.elapsed() >= Duration::from_secs(60) {
            active.last_claim = Instant::now();
            if server.public_address {
                tasks.push(check_in(&server));
            }
            if counted && active.status == Status::Online {
                tasks.push(ping(active.ping_id.clone(), active.players.len(), false));
            }
        }
        let due = server.backup_hours > 0 && active.status == Status::Online
            && active.last_backup.elapsed() >= Duration::from_secs(u64::from(server.backup_hours) * 3600);
        if due && !self.busy {
            active.last_backup = Instant::now();
            self.busy = true;
            active.process.send("save-off");
            active.process.send("save-all flush");
        }
        if self.disk_checked.elapsed() > Duration::from_secs(60) {
            self.disk_checked = Instant::now();
            self.disk_used = dir_size(&server.dir);
            if self.disk_used > u64::from(server.disk_gb) << 30 {
                self.notice = Some((self.t("diskFull").into(), true));
                self.stop();
            }
        }
        Task::batch(tasks)
    }

    pub fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Tick => return self.tick(),
            Msg::Refresh => return task(net::stats, Msg::Stats),
            // Offline or service down: keep the last numbers.
            Msg::Stats(result) => self.stats = result.ok().or(self.stats),
            Msg::Sent => {}
            Msg::CountMe(yes) => {
                self.config.no_stats = !yes;
                self.save();
            }
            Msg::Tab(tab) => {
                self.tab = tab;
                self.notice = None;
                if let Some(server) = self.server().cloned() {
                    self.props = mc::read_properties(&server.dir);
                    if !self.heads.contains_key(&server.op) {
                        return self.head();
                    }
                }
            }
            Msg::World(world) => self.world = world,
            Msg::Settings(settings) => self.settings = settings,
            Msg::Select(Choice(id, _)) => {
                self.selected = self.config.servers.iter().position(|s| s.id == id).unwrap_or(0);
                self.draft = None;
                self.selected_changed();
                return self.head();
            }
            Msg::Language(Choice(code, _)) => {
                self.config.lang = code;
                self.rules_text.clear();
                self.save();
                return self.translations();
            }
            Msg::Input(field, value) => match field {
                Field::Name => if let Some(d) = &mut self.draft { d.name = value },
                Field::Pseudo => {
                    let value: String = value.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(16).collect();
                    match &mut self.draft {
                        Some(d) => d.op = value,
                        None => self.edit(|s| s.op = value),
                    }
                }
                Field::Version => match &mut self.draft {
                    Some(d) => d.version = value,
                    None => self.edit(|s| { s.version = value; s.installed = false; }),
                },
                Field::Address => {
                    let value: String = value.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(32).collect();
                    match &mut self.draft {
                        Some(d) => d.address_name = value,
                        None => self.edit(|s| s.address_name = value),
                    }
                }
                Field::Domain => self.edit(|s| s.custom_domain = value.trim().to_string()),
                Field::Port => if let Ok(port) = value.parse::<u16>() {
                    if !self.is_running() { self.edit(|s| s.port = port.clamp(1024, 65534)) }
                },
                Field::Command => self.command = value,
                Field::Player => self.player = value,
                Field::Query => self.query = value,
                Field::PackUrl => self.pack_url = value,
                Field::CfKey => { self.config.curseforge_key = value.trim().into(); self.save() }
            },
            Msg::New if self.config.servers.len() >= MAX_SERVERS => {}
            Msg::New => {
                self.draft = Some(new_server(self));
                self.modpack = None;
                self.eula = false;
                self.notice = None;
            }
            Msg::CancelNew => self.draft = None,
            Msg::Versions(Ok(versions)) => {
                if let Some(d) = self.draft.as_mut().filter(|d| d.version.is_empty()) {
                    d.version = versions.first().cloned().unwrap_or_default();
                }
                self.versions = versions;
            }
            Msg::Versions(Err(err)) => self.report(Err(err)),
            Msg::Loader(loader) => match &mut self.draft {
                Some(d) => d.loader = loader,
                None => self.edit(|s| { s.loader = loader; s.installed = false; }),
            },
            Msg::Ram(v) => match &mut self.draft { Some(d) => d.ram_mb = v, None => self.edit(|s| s.ram_mb = v) },
            Msg::Cores(v) => match &mut self.draft { Some(d) => d.cores = v, None => self.edit(|s| s.cores = v) },
            Msg::Disk(v) => match &mut self.draft { Some(d) => d.disk_gb = v, None => self.edit(|s| s.disk_gb = v) },
            Msg::PickFolder => if let (Some(d), Some(dir)) = (&mut self.draft, rfd::FileDialog::new().pick_folder()) {
                d.dir = dir;
            },
            Msg::PickModpack => self.modpack = rfd::FileDialog::new().add_filter("Modpack", &["mrpack", "zip"]).pick_file(),
            Msg::Eula(v) => self.eula = v,
            Msg::Create => {
                let Some(mut server) = self.draft.clone() else { return Task::none() };
                if !self.eula || self.busy || server.name.trim().is_empty() || server.version.is_empty() {
                    return Task::none();
                }
                server.id = format!("{}-{}", slug(&server.name), std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_secs()));
                // Always a new sub-folder, so a chosen folder's own files are never touched.
                let parent = if server.dir.as_os_str().is_empty() { app_dir().join("servers") } else { server.dir.clone() };
                server.dir = parent.join(&server.id);
                self.busy = true;
                self.notice = None;
                let (modpack, key) = (self.modpack.clone(), self.config.curseforge_key.clone());
                return Task::perform(blocking(move || {
                    let result = mc::accept_eula(&server.dir)
                        .and_then(|_| match &modpack {
                            Some(pack) => content::modpack(&mut server, pack, &key),
                            None => mc::install(&server).map(|_| ()),
                        });
                    server.installed = server.dir.join("easycube-launch.txt").is_file();
                    (server, result)
                }), |(server, result)| Msg::Installed(Box::new(server), result));
            }
            Msg::Installed(server, result) => {
                self.busy = false;
                if server.installed {
                    let _ = mc::set_property(&server.dir, "motd", &server.name);
                    match self.config.servers.iter().position(|s| s.id == server.id) {
                        Some(i) => { self.config.servers[i] = *server; self.selected = i; }
                        None => { self.config.servers.push(*server); self.selected = self.config.servers.len() - 1; }
                    }
                    self.draft = None;
                    self.tab = Tab::Home;
                    self.save();
                    self.selected_changed();
                }
                self.report(result.map(|_| String::new()));
            }
            Msg::Start => return self.start(),
            Msg::Stop => self.stop(),
            Msg::Kill => if let Some(a) = &mut self.active { a.status = Status::Stopping; a.process.kill() },
            Msg::Online(id, Ok((address, token))) => {
                if let Some(server) = self.config.servers.iter_mut().find(|s| s.id == id) {
                    server.address = address;
                    server.token = token;
                    // The pack link follows the address; the game reads it at the next start.
                    if server.pack_file && server.custom_domain.is_empty() {
                        if let Ok(sha1) = file_sha1(&server.dir.join("easycube-pack.zip")) {
                            let url = format!("http://{}:{}/pack-{}.zip", server.address, server.port + 1, &sha1[..8]);
                            let _ = mc::set_property(&server.dir, "resource-pack", &url);
                        }
                    }
                    self.save();
                }
            }
            Msg::Online(_, Err(err)) => {
                let message = match err.as_str() {
                    "taken" => self.t("nameTaken").into(),
                    "bad_name" => self.t("badName").into(),
                    _ => format!("{} ({err})", self.t("addressError")),
                };
                self.notice = Some((message, true));
            }
            Msg::Suffix(suffix) => match &mut self.draft {
                Some(d) => d.suffix = suffix,
                None => self.edit(|s| s.suffix = suffix),
            },
            Msg::Claim => if let Some(server) = self.server().cloned() {
                self.notice = None;
                return claim(&server);
            },
            Msg::Port(ports) => self.ports = Some(ports),
            Msg::Send => {
                let command = std::mem::take(&mut self.command);
                if !command.trim().is_empty() {
                    self.command_to_server(command.trim().trim_start_matches('/'));
                }
            }
            Msg::PlayerDo(action, name) => if mc::valid_player(&name) {
                self.command_to_server(&format!("{action} {name}"));
                self.player.clear();
            },
            Msg::Kind(kind) => { self.kind = kind; self.hits.clear() }
            Msg::Source(source) => { self.source = source; self.hits.clear() }
            Msg::Search => {
                let Some(server) = self.server().cloned() else { return Task::none() };
                let (kind, source, query, key) = (self.shown_kind(), self.source, self.query.clone(), self.config.curseforge_key.clone());
                self.notice = None;
                return task(move || content::search(&server, kind, source, &query, &key), Msg::Found);
            }
            Msg::Found(Ok(hits)) => {
                let wanted = hits.iter().filter(|h| !h.icon.is_empty() && !self.icons.contains_key(&h.icon)).map(|h| {
                    let url = h.icon.clone();
                    task(move || (assets::project_icon(&url), url), |(icon, url)| Msg::IconLoaded(url, icon))
                });
                let tasks = Task::batch(wanted.collect::<Vec<_>>());
                self.hits = hits;
                return tasks;
            }
            Msg::Assets(Ok(assets)) => self.assets = assets,
            // No textures (offline at first start): the app works, just plainer.
            Msg::Assets(Err(_)) => {}
            Msg::IconLoaded(url, Some(icon)) => { self.icons.insert(url, icon); }
            Msg::HeadLoaded(name, Some(head)) => { self.heads.insert(name, head); }
            Msg::IconLoaded(_, None) | Msg::HeadLoaded(_, None) => {}
            Msg::Found(Err(err)) => self.report(Err(err)),
            Msg::Install(hit) => {
                let Some(mut server) = self.server().cloned() else { return Task::none() };
                if self.busy { return Task::none() }
                if self.disk_used > u64::from(server.disk_gb) << 30 {
                    self.report(Err(self.t("diskFull").into()));
                    return Task::none();
                }
                let (kind, key) = (self.shown_kind(), self.config.curseforge_key.clone());
                if kind == Kind::Modpack && self.is_running() {
                    self.report(Err(self.t("stopFirst").into()));
                    return Task::none();
                }
                self.busy = true;
                return match kind {
                    Kind::Modpack => Task::perform(blocking(move || {
                        // A modpack replaces the mods: keep the world and the old jars aside first.
                        let _ = make_backup(&server);
                        let mods = server.dir.join("mods");
                        if mods.is_dir() { let _ = trash::delete(mods); }
                        let result = content::remote_modpack(&mut server, hit.source, &hit.id, &key);
                        (server, result)
                    }), |(s, r)| Msg::ModpackDone(Box::new(s), r)),
                    Kind::ResourcePack => task(move || {
                        let file = content::latest(&server, kind, hit.source, &hit.id, &key)?;
                        mc::set_property(&server.dir, "resource-pack", &file.url)?;
                        mc::set_property(&server.dir, "resource-pack-sha1", file.sha1.as_deref().unwrap_or(""))?;
                        Ok(file.name)
                    }, Msg::Done),
                    _ => task(move || content::add(&server, kind, hit.source, &hit.id, &key), Msg::Done),
                };
            }
            Msg::Done(result) => {
                self.busy = false;
                if let Some(server) = self.server().cloned() {
                    self.props = mc::read_properties(&server.dir);
                    self.disk_used = dir_size(&server.dir);
                    if result.is_ok() && self.shown_kind() == Kind::ResourcePack { self.edit(|s| s.pack_file = false) }
                }
                self.report(result);
            }
            Msg::ModpackDone(server, result) => {
                self.busy = false;
                if let Some(slot) = self.config.servers.iter_mut().find(|s| s.id == server.id) {
                    *slot = *server;
                    self.save();
                }
                self.report(result.map(|_| String::new()));
            }
            Msg::Toggle(name) => if let Some(server) = self.server() {
                let result = content::toggle(server, self.shown_kind(), &name);
                self.report(result.map(|_| String::new()));
            },
            Msg::Remove(name) => if let Some(folder) = self.server().and_then(|s| content::folder(s, self.shown_kind())) {
                if let Some(name) = safe_rel(&name) {
                    let result = trash::delete(folder.join(name)).map_err(e);
                    self.report(result.map(|_| String::new()));
                }
            },
            Msg::Import => if let Some(server) = self.server().cloned() {
                let kind = self.shown_kind();
                if let Some(files) = rfd::FileDialog::new().add_filter("Minecraft", kind.extension()).pick_files() {
                    if kind == Kind::Modpack {
                        if self.is_running() || self.busy { self.report(Err(self.t("stopFirst").into())); return Task::none() }
                        self.busy = true;
                        let (mut server, key) = (server, self.config.curseforge_key.clone());
                        let pack = files[0].clone();
                        return Task::perform(blocking(move || {
                            let _ = make_backup(&server);
                            let mods = server.dir.join("mods");
                            if mods.is_dir() { let _ = trash::delete(mods); }
                            let result = content::modpack(&mut server, &pack, &key);
                            (server, result)
                        }), |(s, r)| Msg::ModpackDone(Box::new(s), r));
                    }
                    let result = files.iter().try_for_each(|f| content::import(&server, kind, f));
                    self.report(result.map(|_| String::new()));
                }
            },
            Msg::Rule(rule, value) => {
                if let Some(value) = &value {
                    if self.is_running() { self.command_to_server(&format!("gamerule {rule} {value}")) }
                }
                self.edit(|s| match value {
                    Some(v) => { s.gamerules.insert(rule, v); }
                    None => { s.gamerules.remove(&rule); }
                });
            }
            Msg::Translations(Ok(names)) => self.rules_text = names,
            Msg::Translations(Err(_)) => {}
            Msg::PackRequired(v) => self.set_prop("require-resource-pack", v.to_string()),
            Msg::PackNone => {
                self.set_prop("resource-pack", String::new());
                self.set_prop("resource-pack-sha1", String::new());
                self.edit(|s| s.pack_file = false);
            }
            Msg::PackLink => {
                let url = self.pack_url.trim().to_string();
                if url.starts_with("https://") || url.starts_with("http://") {
                    self.set_prop("resource-pack", url);
                    self.set_prop("resource-pack-sha1", String::new());
                    self.edit(|s| s.pack_file = false);
                }
            }
            Msg::PackFile => if let Some(server) = self.server().cloned() {
                let Some(file) = rfd::FileDialog::new().add_filter("Resource pack", &["zip"]).pick_file() else { return Task::none() };
                // Players download it from this computer, so they need a reachable name.
                let host = [&server.address, &server.custom_domain].into_iter().find(|h| !h.is_empty()).cloned()
                    .or_else(|| net::lan_ip().map(|ip| ip.to_string()))
                    .unwrap_or_else(|| "localhost".into());
                let dest = server.dir.join("easycube-pack.zip");
                let result = fs::copy(file, &dest).map_err(e).and_then(|_| file_sha1(&dest));
                match result {
                    Ok(sha1) => {
                        self.set_prop("resource-pack", format!("http://{host}:{}/pack-{}.zip", server.port + 1, &sha1[..8]));
                        self.set_prop("resource-pack-sha1", sha1);
                        self.edit(|s| s.pack_file = true);
                    }
                    Err(err) => self.report(Err(err)),
                }
            },
            Msg::Backup => if !self.busy { return self.backup() },
            Msg::BackupDone(result) => {
                self.busy = false;
                if self.active.is_some() { self.command_to_server("save-on") }
                self.report(result.map(|_| String::new()));
            }
            Msg::Restore(backup) => {
                if self.is_running() { self.report(Err(self.t("stopFirst").into())) }
                else if let Some(server) = self.server().cloned() {
                    self.busy = true;
                    return task(move || restore(&server, &backup), Msg::BackupDone);
                }
            }
            Msg::BackupHours(v) => self.edit(|s| s.backup_hours = v),
            Msg::BackupKeep(v) => self.edit(|s| s.backup_keep = v),
            Msg::Prop(key, value) => { self.props.insert(key, value); }
            Msg::SaveProps => if let Some(server) = self.server() {
                let result = mc::write_properties(&server.dir, &self.props);
                let saved = self.t("saved").to_string();
                self.report(result.map(|_| saved));
            },
            Msg::Icon => if let Some(server) = self.server().cloned() {
                if let Some(file) = rfd::FileDialog::new().add_filter("Image", &["png", "jpg", "jpeg"]).pick_file() {
                    let saved = self.t("saved").to_string();
                    self.report(set_icon(&server, &file).map(|_| saved));
                }
            },
            Msg::Upnp(v) => {
                let port = self.server().map(|s| s.port);
                self.edit(|s| s.upnp = v);
                if let (false, Some(port)) = (v, port) {
                    return Task::future(blocking(move || net::close_port(port))).discard();
                }
            }
            Msg::Public(v) => self.edit(|s| s.public_address = v),
            Msg::AutoRestart(v) => self.edit(|s| s.auto_restart = v),
            Msg::Reinstall => {
                if self.is_running() || self.busy { self.report(Err(self.t("stopFirst").into())) }
                else if let Some(mut server) = self.server().cloned() {
                    self.busy = true;
                    return Task::perform(blocking(move || {
                        let _ = make_backup(&server);
                        let result = mc::install(&server).map(|_| ());
                        server.installed = result.is_ok();
                        (server, result)
                    }), |(s, r)| Msg::ModpackDone(Box::new(s), r));
                }
            }
            Msg::AskDelete(v) => self.confirm_delete = v,
            Msg::Delete => {
                if self.is_running() || self.busy { self.report(Err(self.t("stopFirst").into())) }
                else if let Some(server) = self.server().cloned() {
                    match trash::delete(&server.dir) {
                        Ok(()) => {
                            self.config.servers.remove(self.selected);
                            self.selected = 0;
                            self.tab = Tab::Home;
                            self.save();
                            self.selected_changed();
                            if !server.token.is_empty() {
                                return Task::future(blocking(move || { let _ = net::release(&server.token); })).discard();
                            }
                        }
                        Err(err) => self.report(Err(e(err))),
                    }
                }
            }
            Msg::OpenFolder => if let Some(server) = self.server() {
                let _ = open::that_detached(&server.dir);
            },
            Msg::Open(url) => { let _ = open::that_detached(url); }
            Msg::Copy(value) => {
                self.notice = Some((self.t("copied").into(), false));
                return iced::clipboard::write(value);
            }
            Msg::CloseWindow(window) => {
                // Closing the app stops the server properly first; closing twice does not wait.
                if self.active.is_none() || self.closing.is_some() {
                    return window::close(window);
                }
                self.closing = Some(window);
                self.stop();
            }
        }
        Task::none()
    }

    fn set_prop(&mut self, key: &str, value: String) {
        if let Some(server) = self.server() {
            let result = mc::set_property(&server.dir, key, &value);
            self.props.insert(key.into(), value);
            self.report(result.map(|_| String::new()));
        }
    }

    fn shown_kind(&self) -> Kind {
        match self.tab {
            Tab::World if self.world == World::Datapacks => Kind::Datapack,
            Tab::World => Kind::ResourcePack,
            _ => self.kind,
        }
    }

    pub fn subscription(&self) -> Subscription<Msg> {
        let close = window::close_requests().map(Msg::CloseWindow);
        let refresh = iced::time::every(Duration::from_secs(60)).map(|_| Msg::Refresh);
        if self.active.is_some() {
            Subscription::batch([close, refresh, iced::time::every(Duration::from_millis(250)).map(|_| Msg::Tick)])
        } else {
            Subscription::batch([close, refresh])
        }
    }

    pub fn theme(&self) -> Theme {
        Theme::custom("EasyCube", iced::theme::Palette {
            background: BG, text: TEXT, primary: ORANGE, success: GREEN, warning: ORANGE, danger: RED,
        })
    }

    pub fn view(&self) -> Element<'_, Msg> {
        let body: Element<Msg> = if let Some(draft) = &self.draft {
            self.wizard(draft)
        } else if self.tab == Tab::Cube {
            self.cube()
        } else if let Some(server) = self.server() {
            match self.tab {
                Tab::Cube => self.cube(),
                Tab::Home => self.home(server),
                Tab::Console => self.console(),
                Tab::Players => self.players(server),
                Tab::Content => self.content(server),
                Tab::World => self.world_tab(server),
                Tab::Settings => self.settings_tab(server),
            }
        } else {
            container(container(column![
                self.texture("grass", 64),
                text(self.t("welcome")).size(20),
                primary(self.t("newServer"), Some(Msg::New)),
            ].spacing(20).align_x(Alignment::Center)).padding(32).style(card)).center(Fill).into()
        };
        let mut page = column![self.header()].spacing(16).padding(20);
        if let Some((message, bad)) = &self.notice {
            page = page.push(container(text(message.clone()).color(if *bad { RED } else { GREEN })).padding(10).width(Fill).style(card));
        }
        if self.busy {
            page = page.push(text(self.t("working")).color(ORANGE));
        }
        let mut page = page.push(container(body).height(Fill));
        if let Some(stats) = self.stats {
            let item = |key: &str, value: u64| text(format!("{} : {value}", self.t(key))).size(12).color(MUTED);
            page = page.push(container(row![
                item("statsServers", stats.servers), item("statsPlayers", stats.players), item("statsHours", stats.hours),
            ].spacing(20).wrap()).padding([6, 12]).width(Fill).style(card));
        }
        let page = container(page).width(Fill).height(Fill);
        let wall: Element<Msg> = match &self.assets.background {
            Some(handle) => image(handle.clone()).content_fit(iced::ContentFit::None).width(Fill).height(Fill).into(),
            None => space().width(Fill).height(Fill).into(),
        };
        stack![wall, page].into()
    }

    fn header(&self) -> Element<'_, Msg> {
        let servers: Vec<Choice> = self.config.servers.iter().map(|s| Choice(s.id.clone(), s.name.clone())).collect();
        let current = self.server().map(|s| Choice(s.id.clone(), s.name.clone()));
        let languages: Vec<Choice> = i18n::languages().iter().map(|(c, n)| Choice(c.to_string(), n.to_string())).collect();
        let language = languages.iter().find(|c| c.0 == self.config.lang).cloned();
        let mut top = row![text("EasyCube").size(22).color(ORANGE)].spacing(12).align_y(Alignment::Center);
        let servers_left = servers.len() < MAX_SERVERS;
        if !servers.is_empty() {
            top = top.push(choose(servers, current, Msg::Select).padding(8));
            if servers_left {
                top = top.push(plain(self.t("newServer"), Some(Msg::New)));
            }
        }
        top = top.push(space::horizontal()).push(choose(languages, language, Msg::Language).padding(8));
        if self.draft.is_some() {
            return top.into();
        }
        let tabs: &[(Tab, &str)] = if self.server().is_none() { &[(Tab::Home, "home"), (Tab::Cube, "cube")] } else {
            &[(Tab::Home, "home"), (Tab::Console, "console"), (Tab::Players, "players"), (Tab::Content, "content"),
              (Tab::World, "world"), (Tab::Settings, "settings"), (Tab::Cube, "cube")]
        };
        let tabs = Row::with_children(tabs.iter().map(|&(tab, key)| {
            let on = self.tab == tab;
            let label = if tab == Tab::Cube { "Cube" } else { self.t(key) };
            button(row![self.texture(key, 20), text(label)].spacing(8).align_y(Alignment::Center))
                .padding([8, 10]).style(move |_, status| pill(on, status)).on_press(Msg::Tab(tab)).into()
        })).spacing(4);
        column![top, tabs.wrap()].spacing(12).into()
    }

    /// The small advert for Cube Domains, by the same person.
    fn cube(&self) -> Element<'_, Msg> {
        let zones = [".cube.yt", ".paw.lat", ".aern.ovh", ".millionsats.page"].into_iter().map(|zone| {
            container(text(zone).color(ORANGE)).padding([8, 12]).style(card).into()
        });
        scroll(container(column![
            row![self.texture("cube", 48), text("Cube Domains").size(28)].spacing(14).align_y(Alignment::Center),
            text(self.t("cubeLead")).size(18),
            Row::with_children(zones).spacing(8).wrap(),
            text(self.t("cubeText")).color(MUTED),
            row![primary(self.t("cubeOpen"), Some(Msg::Open("https://cube.yt"))), plain("Telegram", Some(Msg::Open("https://t.me/cube_yt")))].spacing(8),
            switch(!self.config.no_stats).label(self.t("statsCount")).on_toggle(Msg::CountMe),
        ].spacing(16)).padding(24).width(Fill).style(card))
    }

    fn home<'a>(&'a self, server: &'a Server) -> Element<'a, Msg> {
        let status = self.status();
        let (label, color) = match status {
            Status::Offline => ("offline", MUTED),
            Status::Starting => ("starting", ORANGE),
            Status::Online => ("online", GREEN),
            Status::Stopping => ("stopping", ORANGE),
        };
        let action = match status {
            // Version or software changed: install it before it can start.
            Status::Offline if !server.installed => primary(self.t("reinstall"), (!self.busy).then_some(Msg::Reinstall)),
            Status::Offline => primary(self.t("start"), (!self.busy).then_some(Msg::Start)),
            Status::Stopping => danger(self.t("kill"), Some(Msg::Kill)),
            _ => danger(self.t("stop"), Some(Msg::Stop)),
        };
        let state = container(row![
            column![
                text(self.t(label)).size(30).color(color),
                text(format!("{} {}", server.loader, server.version)).color(MUTED),
            ].spacing(4),
            space::horizontal(),
            action,
        ].align_y(Alignment::Center)).padding(20).style(card);

        let mut addresses = column![].spacing(10);
        let public = if !server.custom_domain.is_empty() { &server.custom_domain } else { &server.address };
        if !public.is_empty() {
            addresses = addresses.push(self.address_line("address", public.clone()));
        } else if server.public_address {
            addresses = addresses.push(text(self.t("newAddressLater")).color(MUTED));
        }
        if let Some(ip) = net::lan_ip() {
            addresses = addresses.push(self.address_line("lanAddress", format!("{ip}:{}", server.port)));
        }
        addresses = addresses.push(self.address_line("onPc", format!("localhost:{}", server.port)));
        match self.ports.filter(|_| self.is_running()) {
            Some(net::Ports::Opened) => addresses = addresses.push(text(self.t("portOpened")).color(GREEN)),
            Some(net::Ports::Shared) => addresses = addresses.push(text(self.t("portShared")).color(ORANGE)),
            Some(net::Ports::Failed) => addresses = addresses.push(text(format!("{} {}", self.t("portFailed"), server.port)).color(ORANGE)),
            None => {}
        }

        let online = if self.is_running() { self.active.as_ref().map_or(0, |a| a.players.len()) } else { 0 };
        let max = self.props.get("max-players").map_or("20", String::as_str);
        let stat = |icon: &str, label: &'static str, value: String| {
            container(column![row![self.texture(icon, 24), text(self.t(label)).size(12).color(MUTED)].spacing(6).align_y(Alignment::Center), text(value).size(18)].spacing(8))
                .padding(12).width(Fill).height(96).style(card)
        };
        let stats = row![
            stat("players", "playersCount", format!("{online} / {max}")),
            stat("ram", "memory", format!("{:.1} GB", server.ram_mb as f32 / 1024.0)),
            stat("cores", "cores", server.cores.to_string()),
            stat("disk", "diskUsed", format!("{:.1} / {} GB", self.disk_used as f64 / (1u64 << 30) as f64, server.disk_gb)),
        ].spacing(12);
        let icon = server.dir.join("server-icon.png");
        let icon = if icon.is_file() { picture(image::Handle::from_path(icon), 64) } else { self.texture("grass", 64) };
        let listing = container(row![
            icon,
            column![
                row![text(server.name.as_str()), space::horizontal(), text(format!("{online}/{max}")).color(MUTED)],
                motd_preview(self.props.get("motd").map_or("A Minecraft Server", String::as_str)),
            ].spacing(6),
        ].spacing(12)).padding(12).style(card);
        scroll(column![state, listing, container(addresses).padding(20).width(Fill).style(card), stats].spacing(12))
    }

    fn address_line(&self, label: &str, value: String) -> Element<'_, Msg> {
        row![
            column![text(self.t(label)).color(MUTED), text(value.clone()).size(20)].spacing(2),
            space::horizontal(),
            plain(self.t("copy"), Some(Msg::Copy(value))),
        ].align_y(Alignment::Center).into()
    }

    fn console(&self) -> Element<'_, Msg> {
        let lines: Element<Msg> = if self.is_running() || self.active.is_none() {
            Column::with_children(self.log.iter().map(|l| text(l.as_str()).size(13).font(Font::MONOSPACE).into())).into()
        } else {
            column![].into()
        };
        let input = input(self.t("command"), &self.command).padding(10)
            .on_input(|v| Msg::Input(Field::Command, v)).on_submit(Msg::Send);
        column![
            container(scrollable(container(lines).padding(12).width(Fill)).height(Fill).anchor_bottom()).style(card).height(Fill),
            row![input, primary(self.t("send"), self.is_running().then_some(Msg::Send))].spacing(8),
        ].spacing(10).into()
    }

    fn players<'a>(&'a self, server: &'a Server) -> Element<'a, Msg> {
        let running = self.status() == Status::Online;
        let act = move |label: &'static str, command: &'static str, name: String| {
            plain(self.t(label), running.then(|| Msg::PlayerDo(command, name)))
        };
        let mut list = column![].spacing(8);
        let online = self.active.as_ref().filter(|_| self.is_running()).map(|a| a.players.as_slice()).unwrap_or_default();
        if online.is_empty() {
            list = list.push(text(self.t("noPlayers")).color(MUTED));
        }
        for name in online {
            list = list.push(container(row![
                self.face(name, 32),
                text(name.as_str()).size(18),
                space::horizontal(),
                act("op", "op", name.clone()), act("kick", "kick", name.clone()), act("ban", "ban", name.clone()),
            ].spacing(8).align_y(Alignment::Center)).padding(12).style(card));
        }
        let typed = self.player.clone();
        let manual = column![
            input(self.t("playerName"), &self.player).padding(10).on_input(|v| Msg::Input(Field::Player, v)),
            row![
                act("op", "op", typed.clone()), act("deop", "deop", typed.clone()), act("whitelistAdd", "whitelist add", typed.clone()),
                act("ban", "ban", typed.clone()), act("unban", "pardon", typed),
            ].spacing(8).wrap(),
        ].spacing(8);
        let pseudo = column![
            text(self.t("pseudo")),
            row![self.face(&server.op, 40), input("Steve", &server.op).padding(10).on_input(|v| Msg::Input(Field::Pseudo, v))].spacing(8).align_y(Alignment::Center),
            text(self.t("pseudoHint")).color(MUTED),
        ].spacing(6);
        scroll(column![list, container(manual).padding(16).style(card), container(pseudo).padding(16).style(card)].spacing(12))
    }

    /// Source choice, search box, results and installed files for one kind of content.
    fn library<'a>(&'a self, server: &'a Server, kind: Kind) -> Column<'a, Msg> {
        let mut page = column![].spacing(10);
        let sources = row![
            chip("Modrinth", self.source == Source::Modrinth, Msg::Source(Source::Modrinth)),
            chip("CurseForge", self.source == Source::CurseForge, Msg::Source(Source::CurseForge)),
            space::horizontal(),
        ].spacing(6).align_y(Alignment::Center);
        page = page.push(if kind == Kind::ResourcePack { sources } else { sources.push(plain(self.t("importFile"), Some(Msg::Import))) });
        if self.source == Source::CurseForge && self.config.curseforge_key.is_empty() {
            page = page.push(container(column![
                text(self.t("needKey")),
                row![
                    input("API key", &self.config.curseforge_key).padding(8).secure(true).on_input(|v| Msg::Input(Field::CfKey, v)),
                    plain(self.t("getKey"), Some(Msg::Open("https://console.curseforge.com/"))),
                ].spacing(8),
            ].spacing(8)).padding(12).style(card));
        }
        page = page.push(row![
            input(self.t("search"), &self.query).padding(10).on_input(|v| Msg::Input(Field::Query, v)).on_submit(Msg::Search),
            primary(self.t("search"), Some(Msg::Search)),
        ].spacing(8));
        for hit in &self.hits {
            let logo: Element<Msg> = match self.icons.get(&hit.icon) {
                Some(handle) => image(handle.clone()).width(48).height(48).into(),
                None => self.texture("content", 48),
            };
            page = page.push(container(row![
                logo,
                column![
                    text(hit.title.clone()).size(17),
                    text(hit.description.clone()).color(MUTED),
                    text(format!("↓ {}", hit.downloads)).size(13).color(MUTED),
                ].spacing(3).width(Fill),
                plain(self.t("install"), (!self.busy).then(|| Msg::Install(hit.clone()))),
            ].spacing(12).align_y(Alignment::Center)).padding(12).style(card));
        }
        let files = content::installed(server, kind);
        if !files.is_empty() {
            page = page.push(text(self.t("installed")).size(17));
            for name in files {
                let off = name.ends_with(".disabled");
                page = page.push(row![
                    text(name.clone()).color(if off { MUTED } else { TEXT }).width(Fill),
                    plain(self.t(if off { "enable" } else { "disable" }), Some(Msg::Toggle(name.clone()))),
                    danger(self.t("remove"), Some(Msg::Remove(name))),
                ].spacing(8).align_y(Alignment::Center));
            }
        }
        page
    }

    fn content<'a>(&'a self, server: &'a Server) -> Element<'a, Msg> {
        let main = if server.loader.plugins() { Some((Kind::Plugin, "plugins")) } else { server.loader.mods().then_some((Kind::Mod, "mods")) };
        let mut kinds = row![].spacing(6);
        if let Some((kind, label)) = main {
            kinds = kinds.push(chip(self.t(label), self.kind == kind, Msg::Kind(kind)));
        }
        kinds = kinds.push(chip(self.t("modpacks"), self.kind == Kind::Modpack, Msg::Kind(Kind::Modpack)));
        let page = if main.is_none() && self.kind != Kind::Modpack {
            column![text(self.t("vanillaNoContent")).color(MUTED)]
        } else {
            self.library(server, self.kind)
        };
        column![kinds, scroll(page)].spacing(10).into()
    }

    fn world_tab<'a>(&'a self, server: &'a Server) -> Element<'a, Msg> {
        let menu = row([(World::Rules, "gameRules"), (World::Datapacks, "datapacks"), (World::Pack, "resourcePack"), (World::Backups, "backups")]
            .into_iter().map(|(w, k)| chip(self.t(k), self.world == w, Msg::World(w)))).spacing(6);
        let page: Column<Msg> = match self.world {
            World::Rules => self.rules(server),
            World::Datapacks => self.library(server, Kind::Datapack),
            World::Pack => {
                let url = self.props.get("resource-pack").map_or("", String::as_str);
                let required = self.props.get("require-resource-pack").is_some_and(|v| v == "true");
                column![
                    text(format!("{} : {}", self.t("current"), if url.is_empty() { "—" } else { url })),
                    switch(required).label(self.t("packRequired")).on_toggle(Msg::PackRequired),
                    row![
                        input(self.t("packUrl"), &self.pack_url).padding(8).on_input(|v| Msg::Input(Field::PackUrl, v)),
                        plain(self.t("useLink"), Some(Msg::PackLink)),
                    ].spacing(8),
                    row![plain(self.t("packFile"), Some(Msg::PackFile)), danger(self.t("packNone"), Some(Msg::PackNone))].spacing(8),
                    rule::horizontal(1),
                    self.library(server, Kind::ResourcePack),
                ].spacing(10)
            }
            World::Backups => {
                let mut page = column![
                    row![primary(self.t("backupNow"), (!self.busy).then_some(Msg::Backup))],
                    self.number("autoBackup", server.backup_hours, 0, 48, 1, server.backup_hours.to_string(), Msg::BackupHours),
                    self.number("keepBackups", server.backup_keep, 1, 30, 1, server.backup_keep.to_string(), Msg::BackupKeep),
                ].spacing(12);
                for path in backups(server) {
                    let stamp = path.file_stem().and_then(|s| s.to_str()).and_then(|s| s.parse().ok()).unwrap_or(0);
                    let size = fs::metadata(&path).map_or(0, |m| m.len()) / 1_048_576;
                    page = page.push(row![
                        text(format!("{}  ·  {size} MB", date(stamp))).width(Fill),
                        plain(self.t("restore"), (!self.busy && !self.is_running()).then_some(Msg::Restore(path))),
                    ].spacing(8).align_y(Alignment::Center));
                }
                page
            }
        };
        column![menu, scroll(page)].spacing(10).into()
    }

    fn rules<'a>(&'a self, server: &'a Server) -> Column<'a, Msg> {
        let mut page = column![text(self.t("rulesHint")).color(MUTED)].spacing(6);
        for (rule_name, number) in mc::gamerules(&server.version) {
            let entry = mc::GAMERULES.iter().find(|r| r.0 == rule_name || r.1 == rule_name);
            let label = entry.and_then(|(old, new, _)| {
                self.rules_text.get(&format!("gamerule.minecraft.{new}")).or_else(|| self.rules_text.get(&format!("gamerule.{old}")))
            }).cloned().unwrap_or_else(|| humanize(rule_name));
            let value = server.gamerules.get(rule_name);
            let key = rule_name.to_string();
            let control: Element<Msg> = if number {
                let key = key.clone();
                input(self.t("default"), value.map_or("", String::as_str)).width(120).padding(6)
                    .on_input(move |v| {
                        let digits: String = v.chars().filter(char::is_ascii_digit).take(9).collect();
                        Msg::Rule(key.clone(), (!digits.is_empty()).then_some(digits))
                    }).into()
            } else {
                let options: Vec<Choice> = [("", "default"), ("true", "on"), ("false", "off")]
                    .into_iter().map(|(v, k)| Choice(v.into(), self.t(k).into())).collect();
                let current = options.iter().find(|c| c.0 == value.map_or("", String::as_str)).cloned();
                choose(options, current, move |c: Choice| Msg::Rule(key.clone(), (!c.0.is_empty()).then_some(c.0)))
                    .width(120).padding(6).into()
            };
            page = page.push(row![text(label).width(Fill), control].spacing(12).align_y(Alignment::Center));
        }
        page
    }

    fn number<'a>(&'a self, label: &str, value: u32, min: u32, max: u32, step: u32, shown: String, msg: fn(u32) -> Msg) -> Element<'a, Msg> {
        column![
            row![text(self.t(label)), space::horizontal(), text(shown)],
            gauge(min..=max.max(min), value, msg).step(step),
        ].spacing(6).into()
    }

    fn address_pick<'a>(&'a self, s: &'a Server) -> Column<'a, Msg> {
        column![
            text(self.t("addressName")),
            row![
                input(self.t("randomName"), &s.address_name).padding(10).on_input(|v| Msg::Input(Field::Address, v)),
                text("."),
                choose(&SUFFIXES[..], SUFFIXES.iter().copied().find(|x| *x == s.suffix), |v: &str| Msg::Suffix(v.to_string())).padding(10),
            ].spacing(8).align_y(Alignment::Center),
        ].spacing(6)
    }

    fn machine<'a>(&'a self, s: &'a Server) -> Column<'a, Msg> {
        column![
            self.number("memory", s.ram_mb, 1024, self.max_ram.max(1024), 512, format!("{:.1} / {:.0} GB", s.ram_mb as f32 / 1024.0, self.max_ram as f32 / 1024.0), Msg::Ram),
            self.number("cores", s.cores, 1, self.max_cores, 1, format!("{} / {}", s.cores, self.max_cores), Msg::Cores),
            self.number("diskLimit", s.disk_gb, 2, 500, 1, format!("{} GB", s.disk_gb), Msg::Disk),
        ].spacing(16)
    }

    fn software_pick<'a>(&'a self, s: &'a Server) -> Column<'a, Msg> {
        let loaders = row(Loader::ALL.into_iter().map(|l| {
            let on = s.loader == l;
            // Purpur's logo does not draw with this renderer.
            let logo: Element<Msg> = match self.assets.loaders.get(l.id()).filter(|_| l != Loader::Purpur) {
                Some(logo) => svg(logo.clone()).width(18).height(18).style(move |_, _| svg::Style { color: Some(if on { BG } else { TEXT }) }).into(),
                None => self.texture("grass", 18),
            };
            button(row![logo, text(l.to_string())].spacing(7).align_y(Alignment::Center))
                .padding([7, 10]).on_press(Msg::Loader(l)).style(move |_, status| pill(on, status)).into()
        })).spacing(4).wrap();
        let version: Element<Msg> = if self.versions.is_empty() {
            text(self.t("loading")).color(MUTED).into()
        } else {
            choose(self.versions.as_slice(), Some(s.version.clone()), |v| Msg::Input(Field::Version, v)).padding(8).into()
        };
        column![text(self.t("software")), loaders, text(self.t("mcVersion")), version].spacing(8)
    }

    fn wizard<'a>(&'a self, d: &'a Server) -> Element<'a, Msg> {
        let folder = if d.dir.as_os_str().is_empty() { app_dir().join("servers") } else { d.dir.clone() };
        let mut software = self.software_pick(d);
        if let Some(pack) = &self.modpack {
            software = column![text(pack.file_name().unwrap_or_default().to_string_lossy().into_owned()).color(ORANGE)];
        }
        let form = column![
            text(self.t("newServer")).size(24),
            column![text(self.t("name")), input("", &d.name).padding(10).on_input(|v| Msg::Input(Field::Name, v))].spacing(6),
            software,
            row![plain(self.t("fromModpack"), Some(Msg::PickModpack))],
            self.machine(d),
            self.address_pick(d),
            row![text(format!("{} : {}", self.t("folder"), folder.display())).color(MUTED).width(Fill), plain(self.t("choose"), Some(Msg::PickFolder))].spacing(8).align_y(Alignment::Center),
            column![text(self.t("pseudo")), input("Steve", &d.op).padding(10).on_input(|v| Msg::Input(Field::Pseudo, v)), text(self.t("pseudoHint")).color(MUTED)].spacing(6),
            row![
                checkbox(self.eula).label(self.t("eula")).on_toggle(Msg::Eula),
                plain(self.t("read"), Some(Msg::Open("https://aka.ms/MinecraftEULA"))),
            ].spacing(12).align_y(Alignment::Center),
            row![
                primary(self.t("create"), (self.eula && !self.busy && !d.version.is_empty()).then_some(Msg::Create)),
                plain(self.t("cancel"), (!self.busy).then_some(Msg::CancelNew)),
            ].spacing(8),
        ].spacing(18).max_width(640);
        scroll(container(form).center_x(Fill))
    }

    fn settings_tab<'a>(&'a self, server: &'a Server) -> Element<'a, Msg> {
        let menu = row([(Settings::Game, "game"), (Settings::Network, "network"), (Settings::Machine, "machine"), (Settings::Server, "serverMenu")]
            .into_iter().map(|(s, k)| chip(self.t(k), self.settings == s, Msg::Settings(s)))).spacing(6);
        let page: Column<Msg> = match self.settings {
            Settings::Game => self.game_settings(server),
            Settings::Machine => column![self.machine(server), text(self.t("applyRestart")).color(MUTED),
                switch(server.auto_restart).label(self.t("autoRestart")).on_toggle(Msg::AutoRestart)].spacing(16),
            Settings::Network => self.network_settings(server),
            Settings::Server => {
                let delete: Element<Msg> = if self.confirm_delete {
                    row![danger(self.t("deleteConfirm"), Some(Msg::Delete)), plain(self.t("cancel"), Some(Msg::AskDelete(false)))].spacing(8).into()
                } else {
                    row![danger(self.t("deleteServer"), Some(Msg::AskDelete(true)))].into()
                };
                column![
                    text(self.t("softwareChange")).size(17),
                    self.software_pick(server),
                    text(self.t("reinstallWarn")).color(MUTED),
                    row![primary(self.t("reinstall"), (!self.busy && !self.is_running()).then_some(Msg::Reinstall))],
                    rule::horizontal(1),
                    row![plain(self.t("openFolder"), Some(Msg::OpenFolder))],
                    delete,
                ].spacing(12)
            }
        };
        column![menu, scroll(page.max_width(720))].spacing(10).into()
    }

    fn network_settings<'a>(&'a self, server: &'a Server) -> Column<'a, Msg> {
        let mut page = column![
            switch(server.public_address).label(self.t("publicAddress")).on_toggle(Msg::Public),
            text(self.t("publicWarning")).color(MUTED),
            self.address_pick(server),
            text(self.t("addressRule")).color(MUTED),
        ].spacing(12);
        if self.is_running() && server.public_address {
            page = page.push(row![primary(self.t("applyAddress"), Some(Msg::Claim))]);
        }
        if !server.address.is_empty() {
            page = page.push(self.address_line("address", server.address.clone()));
        }
        page = page
            .push(switch(server.upnp).label(self.t("upnp")).on_toggle(Msg::Upnp))
            .push(row![text(self.t("port")), input("25565", &server.port.to_string()).width(120).padding(8)
                .on_input(|v| Msg::Input(Field::Port, v))].spacing(12).align_y(Alignment::Center))
            .push(rule::horizontal(1))
            .push(text(self.t("customDomain")).size(17))
            .push(input("play.example.com", &server.custom_domain).padding(10).on_input(|v| Msg::Input(Field::Domain, v)));
        let domain = &server.custom_domain;
        if !domain.is_empty() && !server.address.is_empty() {
            let record = format!("_minecraft._tcp.{domain}.  SRV  0 5 {} {}.", server.port, server.address);
            page = page
                .push(text(self.t("customHelp")))
                .push(self.address_line("customDomain", record))
                .push(text(format!("{} {domain}", self.t("customThen"))));
        }
        page
    }

    fn game_settings<'a>(&'a self, server: &Server) -> Column<'a, Msg> {
        let get = |key: &str, default: &str| self.props.get(key).cloned().unwrap_or_else(|| default.to_string());
        let motd = get("motd", "A Minecraft Server");
        let mut page = column![
            text(self.t("motd")),
            input("", &motd.replace('§', "&").replace('\n', "\\n")).padding(10)
                .on_input(|v| Msg::Prop("motd".into(), colour_codes(&v))),
            motd_preview(&motd),
            text(self.t("motdHint")).color(MUTED),
            row![text(self.t("icon")), plain(self.t("chooseImage"), Some(Msg::Icon))].spacing(12).align_y(Alignment::Center),
        ].spacing(8);
        let line = |label: &'static str, control: Element<'static, Msg>| {
            row![text(self.t(label)).width(Fill), control].spacing(12).align_y(Alignment::Center)
        };
        let pick = |key: &'static str, default: &str, options: &[(&str, &str)]| -> Element<'static, Msg> {
            let options: Vec<Choice> = options.iter().map(|(v, k)| Choice(v.to_string(), self.t(k).into())).collect();
            let value = get(key, default);
            let current = options.iter().find(|c| c.0 == value).cloned();
            choose(options, current, move |c: Choice| Msg::Prop(key.into(), c.0)).width(200).padding(6).into()
        };
        page = page.push(line("gamemode", pick("gamemode", "survival", &[("survival", "survival"), ("creative", "creative"), ("adventure", "adventure"), ("spectator", "spectator")])));
        page = page.push(line("difficulty", pick("difficulty", "easy", &[("peaceful", "peaceful"), ("easy", "easy"), ("normal", "normal"), ("hard", "hard")])));
        page = page.push(line("levelType", pick("level-type", "minecraft:normal", &[("minecraft:normal", "normal"), ("minecraft:flat", "flat"), ("minecraft:large_biomes", "largeBiomes"), ("minecraft:amplified", "amplified")])));
        for (key, label, default) in [("max-players", "maxPlayers", "20"), ("view-distance", "viewDistance", "10"), ("simulation-distance", "simulationDistance", "10"),
            ("spawn-protection", "spawnProtection", "16"), ("player-idle-timeout", "idleTimeout", "0"), ("level-seed", "seed", "")] {
            page = page.push(line(label, input(default, &get(key, default)).width(200).padding(6)
                .on_input(move |v| Msg::Prop(key.into(), v)).into()));
        }
        for (key, label, default) in [("online-mode", "onlineMode", true), ("white-list", "whitelist", false), ("hardcore", "hardcore", false),
            ("allow-flight", "allowFlight", false), ("generate-structures", "structures", true), ("enable-command-block", "commandBlocks", false),
            ("force-gamemode", "forceGamemode", false), ("hide-online-players", "hideOnline", false)] {
            let on = get(key, if default { "true" } else { "false" }) == "true";
            page = page.push(line(label, switch(on).on_toggle(move |v| Msg::Prop(key.into(), v.to_string())).into()));
        }
        // Newer versions made PvP a game rule (World tab).
        if mc::parts(&server.version) < (1, 21, 9) {
            let on = get("pvp", "true") == "true";
            page = page.push(line("pvp", switch(on).on_toggle(|v| Msg::Prop("pvp".into(), v.to_string())).into()));
        }
        // Whatever else the server wrote in its file stays editable.
        const SHOWN: &[&str] = &["motd", "gamemode", "difficulty", "level-type", "max-players", "view-distance", "simulation-distance",
            "spawn-protection", "player-idle-timeout", "level-seed", "online-mode", "white-list", "hardcore", "allow-flight",
            "generate-structures", "enable-command-block", "force-gamemode", "hide-online-players", "server-port",
            "resource-pack", "resource-pack-sha1", "require-resource-pack", "pvp"];
        page = page.push(text(self.t("otherSettings")).size(17));
        for (key, value) in self.props.iter().filter(|(k, _)| !SHOWN.contains(&k.as_str())) {
            let name = key.clone();
            page = page.push(row![text(key.as_str()).width(Fill), input("", value).width(260).padding(6)
                .on_input(move |v| Msg::Prop(name.clone(), v))].spacing(12).align_y(Alignment::Center));
        }
        page.push(row![primary(self.t("save"), Some(Msg::SaveProps))])
    }
}

/// "&6Hello\n" typed by a person becomes the section codes the game reads.
fn colour_codes(typed: &str) -> String {
    let mut chars = typed.replace("\\n", "\n").chars().collect::<Vec<_>>();
    for i in 0..chars.len().saturating_sub(1) {
        if chars[i] == '&' && "0123456789abcdefklmnor".contains(chars[i + 1]) {
            chars[i] = '§';
        }
    }
    chars.into_iter().collect()
}

fn motd_preview<'a>(motd: &str) -> Element<'a, Msg> {
    const COLOURS: [u32; 16] = [0x000000, 0x0000aa, 0x00aa00, 0x00aaaa, 0xaa0000, 0xaa00aa, 0xffaa00, 0xaaaaaa,
        0x555555, 0x5555ff, 0x55ff55, 0x55ffff, 0xff5555, 0xff55ff, 0xffff55, 0xffffff];
    let lines = motd.split('\n').take(2).map(|line| {
        let mut parts = row![];
        let (mut colour, mut bold) = (0xaaaaaa, false);
        for (i, piece) in line.split('§').enumerate() {
            let mut piece = piece;
            if i > 0 {
                let Some(code) = piece.chars().next() else { continue };
                piece = &piece[code.len_utf8()..];
                if let Some(n) = code.to_digit(16) { colour = COLOURS[n as usize]; bold = false }
                else if code == 'l' { bold = true }
                else if code == 'r' { colour = 0xaaaaaa; bold = false }
            }
            let c = Color::from_rgb8((colour >> 16) as u8, (colour >> 8) as u8, colour as u8);
            parts = parts.push(text(piece.to_string()).color(c).font(if bold { Font { weight: iced::font::Weight::Bold, ..Font::MONOSPACE } } else { PIXEL }));
        }
        parts.into()
    });
    container(Column::with_children(lines)).padding(10).width(Fill)
        .style(|_| container::Style { background: Some(Background::Color(Color::BLACK)), border: edge(), ..Default::default() })
        .into()
}

fn humanize(rule: &str) -> String {
    let mut out = String::new();
    for c in rule.chars() {
        if c == '_' { out.push(' ') }
        else if c.is_uppercase() { out.push(' '); out.extend(c.to_lowercase()) }
        else { out.push(c) }
    }
    out[..1].to_uppercase() + &out[1..]
}

/// Unix seconds to "2026-12-28 14:05" (UTC). Howard Hinnant's civil-from-days.
fn date(secs: u64) -> String {
    let z = (secs / 86400) as i64 + 719468;
    let era = z / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y}-{m:02}-{d:02} {:02}:{:02} UTC", secs % 86400 / 3600, secs % 3600 / 60)
}

fn picture<'a>(handle: image::Handle, size: u32) -> Element<'a, Msg> {
    image(handle).width(size).height(size).filter_method(image::FilterMethod::Nearest).into()
}

fn scroll<'a>(content: impl Into<Element<'a, Msg>>) -> Element<'a, Msg> {
    scrollable(container(content).padding(iced::Padding::ZERO.right(14)).width(Fill)).height(Fill).into()
}

fn edge() -> iced::Border {
    iced::Border { color: Color::BLACK, width: 2.0, radius: 0.0.into() }
}

fn card(_: &Theme) -> container::Style {
    container::Style { background: Some(Background::Color(SURFACE)), border: edge(), ..Default::default() }
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    Color { r: a.r + (b.r - a.r) * t, g: a.g + (b.g - a.g) * t, b: a.b + (b.b - a.b) * t, a: a.a }
}

/// A game button: light top lip, thick dark bottom, black outline.
fn filled(background: Color, color: Color, status: button::Status) -> button::Style {
    let base = match status {
        button::Status::Hovered => mix(background, Color::WHITE, 0.12),
        button::Status::Disabled => mix(background, Color::BLACK, 0.55),
        _ => background,
    };
    let (mut top, mut bottom) = (mix(base, Color::WHITE, 0.35), mix(base, Color::BLACK, 0.45));
    if status == button::Status::Pressed {
        std::mem::swap(&mut top, &mut bottom);
    }
    let bevel = iced::gradient::Linear::new(iced::Radians(std::f32::consts::PI))
        .add_stop(0.0, top).add_stop(0.09, top).add_stop(0.091, base).add_stop(0.84, base).add_stop(0.841, bottom).add_stop(1.0, bottom);
    let color = if status == button::Status::Disabled { Color { a: 0.5, ..TEXT } } else { color };
    button::Style { background: Some(Background::Gradient(bevel.into())), text_color: color, border: edge(), ..Default::default() }
}

fn pill(on: bool, status: button::Status) -> button::Style {
    filled(if on { ORANGE } else { STONE }, if on { BG } else { TEXT }, status)
}

fn press<'a>(label: &str, msg: Option<Msg>, background: Color, color: Color) -> Element<'a, Msg> {
    button(text(label.to_string())).padding([9, 16]).on_press_maybe(msg)
        .style(move |_, status| filled(background, color, status)).into()
}
fn primary<'a>(label: &str, msg: Option<Msg>) -> Element<'a, Msg> { press(label, msg, ORANGE, BG) }
fn plain<'a>(label: &str, msg: Option<Msg>) -> Element<'a, Msg> { press(label, msg, STONE, TEXT) }
fn danger<'a>(label: &str, msg: Option<Msg>) -> Element<'a, Msg> { press(label, msg, Color::from_rgb8(0x8c, 0x2f, 0x27), TEXT) }
fn chip<'a>(label: &str, on: bool, msg: Msg) -> Element<'a, Msg> {
    button(text(label.to_string())).padding([7, 12]).on_press(msg).style(move |_, status| pill(on, status)).into()
}

fn field(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let mut style = text_input::default(theme, status);
    style.background = Background::Color(Color::BLACK);
    style.border = iced::Border { color: if matches!(status, text_input::Status::Focused { .. }) { ORANGE } else { Color::from_rgb8(0x9a, 0x9a, 0x9a) }, width: 2.0, radius: 0.0.into() };
    style
}

fn input<'a>(placeholder: &str, value: &str) -> iced::widget::TextInput<'a, Msg> {
    text_input(placeholder, value).style(field)
}

fn choose<'a, T, L, V>(options: L, selected: Option<V>, on: impl Fn(T) -> Msg + 'a) -> iced::widget::PickList<'a, T, L, V, Msg>
where T: ToString + PartialEq + Clone + 'a, L: std::borrow::Borrow<[T]> + 'a, V: std::borrow::Borrow<T> + 'a {
    pick_list(options, selected, on)
        .style(|theme, status| {
            let mut style = pick_list::default(theme, status);
            style.background = Background::Color(STONE);
            style.border = edge();
            style
        })
        .menu_style(|theme| {
            let mut style = iced::widget::overlay::menu::default(theme);
            style.border = edge();
            style
        })
}

fn switch<'a>(on: bool) -> iced::widget::Toggler<'a, Msg> {
    toggler(on).size(20).style(|theme, status| {
        let mut style = toggler::default(theme, status);
        style.border_radius = Some(0.0.into());
        style
    })
}

fn gauge<'a>(range: std::ops::RangeInclusive<u32>, value: u32, msg: fn(u32) -> Msg) -> iced::widget::Slider<'a, u32, Msg> {
    slider(range, value, msg).height(22).style(|theme, status| {
        let mut style = slider::default(theme, status);
        style.handle = slider::Handle {
            shape: slider::HandleShape::Rectangle { width: 10, border_radius: 0.0.into() },
            background: Background::Color(STONE), border_width: 2.0, border_color: Color::BLACK,
        };
        style.rail.width = 10.0;
        style.rail.border = edge();
        style
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn small_helpers() {
        assert_eq!(colour_codes("&6Gold & silver\\n&lx"), "§6Gold & silver\n§lx");
        assert_eq!(date(1_798_416_000), "2026-12-28 00:00 UTC");
        assert_eq!(humanize("keep_inventory"), "Keep inventory");
        assert_eq!(slug("My Server !"), "my-server");
    }
}
