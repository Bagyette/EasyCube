# EasyCube

Un serveur Minecraft sur ton PC en quelques clics. Pas de compte, pas d'hébergeur, rien à configurer.

*A Minecraft server on your own computer in a few clicks. No account, no host. The app speaks 17 languages.*

## Ça fait quoi

- Vanilla, Paper, Purpur, Fabric, Quilt, Forge, NeoForge. Java s'installe tout seul.
- Mods, plugins, datapacks, modpacks depuis Modrinth ou CurseForge, ou tes fichiers.
- RAM, cœurs, stockage, console, OP automatique, game rules, MOTD, pack de ressources, sauvegardes.
- 2 serveurs maximum.
- Une adresse gratuite genre `pine-river.mc.cube.yt` (`mc` `gg` `ez` `ec`, sur `cube.yt` ou `paw.lat`), ou ton domaine. Le nom est à toi tant que ton serveur est en ligne, pas après.

## Compiler

```
cargo run --release
```

## À savoir

- Ton serveur tourne chez toi : ceux qui ont l'adresse peuvent voir ton IP.
- La seule chose qui sort de chez toi pour nous : « cette adresse pointe vers cette IP ». Ça se coupe dans les réglages. Le code du service est dans `dns/`.
- CurseForge demande une clé API gratuite, à coller dans l'appli.
- macOS : Apple Silicon. L'appli n'est pas signée : clic droit puis Ouvrir.

Les textures ne sont pas dans le dépôt : l’appli les prend dans le jeu officiel, téléchargé chez Mojang.
Police [Monocraft](https://github.com/IdreesInc/Monocraft) (OFL). Pas affilié à Mojang ni Microsoft. Voir LICENSE.
