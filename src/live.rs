//! Real installs against the real APIs: cargo test live -- --ignored --nocapture
use crate::content::{self, Kind, Source};
use crate::core::*;
use crate::mc;
use std::time::{Duration, Instant};

fn boot_and_stop(loader: Loader, version: &str, add: Option<(Kind, &str)>) {
    let dir = app_dir().join("live").join(format!("{}-{version}", loader.id()));
    let server = Server { dir, loader, version: version.into(), ram_mb: 2048, cores: 2, port: 25599, ..Server::default() };
    mc::accept_eula(&server.dir).unwrap();
    mc::install(&server).unwrap_or_else(|e| panic!("{loader} install: {e}"));
    if let Some((kind, query)) = add {
        let hits = content::search(&server, kind, Source::Modrinth, query, "").expect("search");
        let added = content::add(&server, kind, Source::Modrinth, &hits[0].id, "").expect("add");
        println!("{loader}: added {added}");
        assert!(!content::installed(&server, kind).is_empty());
    }
    mc::set_property(&server.dir, "server-port", "25599").unwrap();
    let mut running = mc::Running::start(&server).unwrap();
    let started = Instant::now();
    let mut tail = vec![];
    loop {
        assert!(started.elapsed() < Duration::from_secs(400), "{loader} never ready: {tail:#?}");
        match running.lines.recv_timeout(Duration::from_secs(1)) {
            Ok(line) => {
                if mc::parse_line(&line) == mc::Event::Ready {
                    break;
                }
                tail.push(line);
                if tail.len() > 30 {
                    tail.remove(0);
                }
            }
            Err(_) => assert!(running.exited().is_none(), "{loader} died: {tail:#?}"),
        }
    }
    for (rule, number) in mc::gamerules(version) {
        running.send(&format!("gamerule {rule} {}", if number { "1" } else { "true" }));
    }
    running.send("stop");
    let mut output = String::new();
    while let Ok(line) = running.lines.recv_timeout(Duration::from_secs(60)) {
        output += &line;
        output += "\n";
    }
    let bad: Vec<&str> = output.lines().filter(|l| l.contains("<--[HERE]")).collect();
    println!("{loader} {version}: ready and stopped; rejected rules: {bad:#?}");
}

#[test]
#[ignore]
fn live() {
    let versions = mc::versions().unwrap();
    let latest = std::env::var("MC").unwrap_or_else(|_| versions[0].clone());
    let cases: [(Loader, &str, Option<(Kind, &str)>); 9] = [
        (Loader::Vanilla, &latest, Some((Kind::Datapack, "veinminer"))),
        (Loader::Paper, "1.21.4", Some((Kind::Plugin, "chunky"))),
        (Loader::Purpur, "1.21.4", None),
        (Loader::Fabric, "1.21.4", Some((Kind::Mod, "lithium"))),
        (Loader::Quilt, "1.21.4", None),
        (Loader::Forge, "1.21.4", None),
        (Loader::NeoForge, "1.21.4", Some((Kind::Mod, "jei"))),
        (Loader::Forge, "1.20.1", None),
        (Loader::Vanilla, "1.12.2", None),
    ];
    let only = std::env::var("ONLY").unwrap_or_default();
    let mut failed = vec![];
    for (loader, version, add) in cases {
        let name = format!("{}-{version}", loader.id());
        if !only.is_empty() && !name.contains(&only) {
            continue;
        }
        if std::panic::catch_unwind(|| boot_and_stop(loader, version, add)).is_err() {
            failed.push(name);
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}
