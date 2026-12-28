# EasyCube

A Minecraft server on your own computer in a few clicks. No account, no host, nothing to configure. The app speaks 17 languages.

## What it does

- Vanilla, Paper, Purpur, Fabric, Quilt, Forge, NeoForge. Java installs itself.
- Mods, plugins, datapacks and modpacks from Modrinth or CurseForge, or your own files.
- RAM, cores, disk limit, console, automatic OP, game rules, MOTD, resource pack, backups.
- 2 servers at most.
- A free address like `pine-river.mc.cube.yt` (`mc` `gg` `ez` `ec`, on `cube.yt` or `paw.lat`), or your own domain. The name is yours while your server is online, not after.

## Build

```
cargo run --release
```

## Good to know

- Your server runs at home: whoever has the address can see your IP.
- What we receive: "this address points to this IP" (off in Settings), and, for the public counters, a random id and the player count of each running server (anonymous, always on). The service is in `dns/`.
- The app opens the port on your router (UPnP) and in the Windows firewall (Windows asks once for permission).
- CurseForge needs a free API key from https://console.curseforge.com/, pasted into the app.
- macOS: Apple Silicon only. The app is not signed: right click, then Open.

The textures are not in this repository: the app takes them from the official game, downloaded from Mojang.
Font: [Monocraft](https://github.com/IdreesInc/Monocraft) (OFL). Not affiliated with Mojang or Microsoft.

Made by Bagyette. Free to use, modify and share, not to sell or rename: see [LICENSE](LICENSE).
