# Rusty Home

Domotique locale en Rust, pilotée depuis le plan de la maison.

Le projet en est à la phase 1 : l'interface pilote une maison simulée ou les appareils d'un Zigbee2MQTT. Le plan se dessine dans l'interface et des comptes locaux protègent la maison.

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

Le programme affiche alors un code : l'interface le demande pour créer le premier compte, administrateur. Un administrateur dessine le plan et gère les comptes, un membre pilote la maison. La maison simulée n'a pas de compte.

Le plan, les comptes et l'historique sont gardés dans `rusty-home.db`, dans le dossier courant ; `--donnees` choisit un autre fichier. Celui de la maison simulée est oublié à l'arrêt.

Le serveur n'écoute que sur cette machine. Pour l'ouvrir au réseau local :

```sh
cargo run --release -p rusty-home-server -- --zigbee2mqtt adresse-du-courtier --adresse 0.0.0.0:8420
```

La connexion est alors chiffrée avec un certificat créé une seule fois à côté de la sauvegarde. Aucune autorité ne le connaît : chaque navigateur demande une confirmation, et l'empreinte affichée au démarrage permet de vérifier que c'est le bon. `--certificat` et `--cle` utilisent un autre certificat. `--sans-chiffrement` laisse passer les mots de passe en clair.

La température, l'humidité et la consommation sont relevées toutes les 10 secondes et résumées toutes les 5 minutes : minimum, moyenne et maximum. Après 31 jours, une ligne par heure suffit, et tout s'efface après 2 ans. Une coupure perd 5 minutes de mesures au plus.

Pour travailler sur l'interface, laisser le serveur ouvert et lancer `npm run dev` dans `ui`. Deux autres commandes aident à chercher un problème :

```sh
cargo run -p rusty-home-sim -- evenements 50
cargo run -p rusty-home-zigbee --example ecouter -- adresse-du-courtier
```

## Organisation

| Dossier | Contenu |
| --- | --- |
| `crates/model` | Plan, pièces, appareils, capacités, états, commandes et événements |
| `crates/server` | Programme `rusty-home` : état de la maison, comptes, sauvegarde SQLite, historique, connexion chiffrée, API `/api/v1` et interface |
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
