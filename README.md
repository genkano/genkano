# Rusty Home

Domotique locale en Rust, pilotée depuis le plan de la maison.

Le projet en est à la phase 1 : la connexion à Zigbee2MQTT existe, mais l'interface affiche encore une maison simulée.

- [Plan du projet](https://claude.ai/artifact/HbXZ3NfP6H2QoCuydKLMow)
- [Maquettes, direction Plan vivant](https://claude.ai/artifact/SA1jmuQwtnKMBAQBeTsMHF)

## Essayer

Avec Rust 1.100 ou plus récent :

```sh
cargo run -p rusty-home-sim -- maison
cargo run -p rusty-home-sim -- evenements 50
```

Pour afficher les appareils d'un Zigbee2MQTT et leurs changements :

```sh
cargo run -p rusty-home-zigbee --example ecouter -- adresse-du-courtier
```

Pour voir l'interface, avec Node.js 22 ou plus récent :

```sh
cd ui
npm ci
npm run dev
```

## Organisation

| Dossier | Contenu |
| --- | --- |
| `crates/model` | Plan, pièces, appareils, capacités, états, commandes et événements |
| `crates/sim` | Maison simulée de 20 pièces et 502 entités, toujours identique pour une même graine |
| `crates/zigbee` | Connexion à Zigbee2MQTT par MQTT : appareils, valeurs, commandes et reconnexion |
| `ui` | Interface SvelteKit et système visuel Plan vivant |

Les distances du plan sont en centimètres et les températures en dixièmes de degré.

## Vérifier

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test -p rusty-home-zigbee -- --ignored # avec Mosquitto installé
cd ui && npm run lint && npm run check && npm test && npm run build
```
