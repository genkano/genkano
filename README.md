# Rusty Home

Domotique locale en Rust, pilotée depuis le plan de la maison.

Le projet en est à la phase 1 : l'interface pilote une maison simulée ou les appareils d'un Zigbee2MQTT. Le plan se dessine dans l'interface. Il n'y a pas encore de compte.

- [Plan du projet](https://claude.ai/artifact/HbXZ3NfP6H2QoCuydKLMow)
- [Maquettes, direction Plan vivant](https://claude.ai/artifact/SA1jmuQwtnKMBAQBeTsMHF)

## Essayer

Avec Rust 1.100 et Node.js 22, ou plus récents :

```sh
npm --prefix ui ci && npm --prefix ui run build
cargo run --release -p rusty-home-server
```

La maison simulée s'ouvre sur http://127.0.0.1:8420. Pour relier de vrais appareils Zigbee :

```sh
cargo run --release -p rusty-home-server -- --zigbee2mqtt adresse-du-courtier
```

Le plan dessiné est gardé dans `rusty-home.db`, dans le dossier courant ; `--donnees` choisit un autre fichier. Celui de la maison simulée est oublié à l'arrêt.

Le serveur n'écoute que sur cette machine. `--adresse 0.0.0.0:8420` l'ouvre au réseau local, où tout le monde peut alors piloter la maison tant que les comptes n'existent pas.

Pour travailler sur l'interface, laisser le serveur ouvert et lancer `npm run dev` dans `ui`. Deux autres commandes aident à chercher un problème :

```sh
cargo run -p rusty-home-sim -- evenements 50
cargo run -p rusty-home-zigbee --example ecouter -- adresse-du-courtier
```

## Organisation

| Dossier | Contenu |
| --- | --- |
| `crates/model` | Plan, pièces, appareils, capacités, états, commandes et événements |
| `crates/server` | Programme `rusty-home` : état de la maison, sauvegarde SQLite, WebSocket `/api/v1/live`, plan `/api/v1/plan` et interface |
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
