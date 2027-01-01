# Développer Genkano

## Lancer depuis le code

Avec Rust 1.100 et Node.js 22, ou plus récents :

```sh
npm --prefix ui ci && npm --prefix ui run build
rustup target add wasm32-wasip2
cargo build --release -p zigbee -p matter -p esphome -p automation -p energy -p history -p cloudflare --target wasm32-wasip2 --manifest-path extensions/Cargo.toml
cargo run --release -p genkano-server
```

La maison simulée s'ouvre sur http://127.0.0.1:8420. Pour de vrais appareils, ajouter `-- --zigbee2mqtt courtier` `-- --matter serveur` ou `-- --esphome`. Pour l'ouvrir au réseau local, ajouter `--address 0.0.0.0:8420`.

Pour travailler sur l'interface, laisser le serveur ouvert et lancer `npm run dev` dans `ui`. `cargo run -p genkano-sim -- events 50` montre les évènements de la maison simulée.

## Options du serveur

| Option | Effet |
| --- | --- |
| `--zigbee2mqtt COURTIER` | Relie les appareils de ce courtier MQTT. Compte dans `MQTT_USERNAME` et `MQTT_PASSWORD` |
| `--matter SERVEUR` | Relie les appareils de ce serveur Matter. Sans aucune de ces trois options, la maison est simulée |
| `--esphome` | Relie seulement des appareils ESPHome, ajoutés dans l'interface. Inutile avec l'une des deux autres : ils y sont toujours possibles |
| `--address IP:PORT` | Adresse d'écoute, `127.0.0.1:8420` par défaut |
| `--data FICHIER` | La maison, `genkano.db` par défaut |
| `--backups DOSSIER` | Les copies, `genkano.backups` à côté de la maison par défaut |
| `--certificate FICHIER`, `--key FICHIER` | Un autre certificat que celui de la maison |
| `--no-encryption` | N'en crée pas un quand le serveur est ouvert au réseau |
| `--interface DOSSIER` | Interface compilée, `ui/build` par défaut |
| `--extensions DOSSIER` | Extensions livrées, compilées |
| `--code-file FICHIER` | Y écrit le code du premier compte au lieu de l'afficher |
| `--updates DOSSIER` | Où demander une mise à jour à `genkanoctl` |
| `--cloudflared FICHIER` | Le programme `cloudflared` à lancer pour l'accès à distance, au lieu de celui que Genkano télécharge |
| `--store ADRESSE` | Un autre magasin d'extensions : un dossier servi en https, ou en http dans la maison, avec `catalog.json` et les programmes |

Les extensions compilées sont gardées dans `genkano.cache`, à côté de la maison. Ce dossier peut être effacé quand le serveur est arrêté. Seul le compte du serveur doit pouvoir y écrire, car son contenu est exécuté. Il en est de même de `genkano.tunnel`, qui garde `cloudflared` et ses réglages.

## Comment ça marche

Un seul programme Rust garde l'état de la maison et sert l'interface. Les services radio restent des processus séparés.

```mermaid
flowchart LR
  ecrans[Écrans : navigateur, tablette, téléphone] <-->|API et WebSocket| serveur
  subgraph programme[genkano]
    serveur[Serveur : état, comptes, SQLite, copies] <--> hote[Hôte d'extensions, Wasmtime]
    hote <--> livrees[Zigbee, Matter, ESPHome, Automatisations, Énergie, Historique, Cloudflare Tunnel]
    hote <--> autres[Extensions installées]
  end
  hote <-->|MQTT| z2m[Zigbee2MQTT]
  hote <-->|WebSocket| matter[matterjs-server]
  hote <-->|TCP chiffré| esphome[Appareils ESPHome]
```

1. Une personne touche une lampe. L'interface envoie la commande au serveur, qui vérifie la valeur et la session.
2. Le serveur la confie à l'extension qui apporte l'appareil. Elle la traduit, et l'hôte l'envoie : l'extension ne connaît ni l'adresse ni le mot de passe du courtier.
3. L'appareil annonce sa nouvelle valeur. La commande devient confirmée, et tous les écrans la voient. Sans réponse à temps, elle échoue et l'écran le dit.

L'essai des téléviseurs, dans `crates/server/tests/televisions.rs`, relie un faux Android TV, un faux Chromecast, un faux téléviseur Samsung et une fausse Apple TV par de vraies connexions, sur les ports 6466, 6467, 8001, 8002, 8009 et 9197 de cette machine. Il demande un réseau qui laisse passer la découverte (mDNS) :

```sh
cargo test -p genkano-server --test televisions -- --ignored
```

Celui de Hilo, dans `crates/server/tests/hilo.rs`, relie un compte à un service simulé, puis commande ses appareils :

```sh
cargo test -p genkano-server --test hilo -- --ignored
```

`--test tuya` fait de même avec un service Tuya simulé : code QR, demandes chiffrées et messages MQTT. `--test eufy` relie un compte eufy simulé et commande son aspirateur, par un courtier qui demande un certificat.

Celui de Wyze, dans `crates/server/tests/wyze.rs`, relie un compte par un formulaire, commande une prise et met un écran en relation avec une caméra simulée :

```sh
cargo test -p genkano-server --test wyze -- --ignored
```

## Organisation

| Dossier | Contenu |
| --- | --- |
| `crates/android-tv` | La télécommande réseau d'Android TV : code affiché, touches, volume et alimentation. L'extension `extensions/android-tv` le relie à la maison |
| `crates/apple-tv` | La télécommande réseau d'une Apple TV : code affiché, clés, chiffrement, veille, lecture et volume, et une Apple TV simulée pour les essais. L'extension `extensions/apple-tv` le relie à la maison |
| `crates/automation` | Moteur d'automatisations, sans horloge ni réseau : déclencheurs, conditions, actions, délais, modes, horaires, soleil et scènes. L'extension `extensions/automation` le relie à la maison |
| `crates/cast` | Ce que disent les appareils Google Cast : volume, application et lecture en cours. L'extension `extensions/cast` le relie à la maison |
| `crates/cloudflare` | La préparation d'un tunnel chez Cloudflare, étape par étape : domaine, tunnel, nom. L'extension `extensions/cloudflare` le relie à la maison ; `crates/server/src/tunnel.rs` lance ensuite `cloudflared` |
| `crates/esphome` | Ce que disent les appareils ESPHome : leurs messages, ce qu'ils contiennent, leurs commandes, et ce que leurs écrans demandent à la maison. L'extension `extensions/esphome` le relie à la maison |
| `crates/extension` | Extensions WebAssembly : interface (`wit/extension.wit`), permissions, isolation et relance, connexions MQTT, Matter, ESPHome, aux appareils du réseau (`peers.rs`) et aux appareils Bluetooth par les relais ESPHome (`bluetooth.rs`), comptes en ligne (`account.rs`, `linking.rs`, `stream.rs`), octets vers Internet (`sockets.rs`), appareils qu'elles apportent |
| `crates/tuya` | Ce que dit le service Tuya : compte, chiffrement, produits, appareils, changements annoncés et commandes. L'extension `extensions/tuya` le relie à la maison |
| `crates/wyze` | Ce que dit le service Wyze : appareils, prises et caméras. L'extension `extensions/wyze` le relie à la maison |
| `crates/eufy` | Ce que dit le service eufy : connexion au compte, courtier, aspirateurs et commandes. L'extension `extensions/eufy` le relie à la maison |
| `crates/hilo` | Ce que dit le service Hilo : appareils, valeurs, connexion ouverte et commandes. L'extension `extensions/hilo` le relie à la maison |
| `crates/link` | Ce que partagent les extensions qui relient des appareils : changements, appareils physiques, santé, suivi des commandes, et `Controller`, pour un appareil joint sur le réseau |
| `crates/matter` | Ce que dit matterjs-server : appareils, ponts, valeurs, commandes, ajout et retrait. L'extension `extensions/matter` le relie à la maison |
| `crates/model` | Plan, pièces, appareils, capacités, états, commandes et événements |
| `crates/samsung-tv` | La télécommande réseau des téléviseurs Samsung : accord à l'écran, touches, état, volume et réveil. L'extension `extensions/samsung-tv` le relie à la maison |
| `crates/server` | Programme `genkano` : état de la maison, comptes, sauvegarde SQLite, historique, connexion chiffrée, API `/api/v1` et interface |
| `crates/sim` | Maison simulée de 20 pièces et 569 entités, toujours identique pour une même graine |
| `crates/zigbee` | Ce que dit Zigbee2MQTT : appareils, valeurs, commandes, ajout et retrait, santé du réseau. L'extension `extensions/zigbee` le relie à la maison |
| `extensions` | Kit Rust pour écrire une extension, les extensions livrées (Zigbee, Matter, ESPHome, Automatisations, Énergie, Historique, Cloudflare Tunnel), celles du magasin (Google Cast, Android TV, Samsung TV, Apple TV, Hilo, Tuya, Wyze, eufy), et deux exemples : chauffage et fenêtres, volets et chaleur |
| `installer` | Installateur, commande `genkanoctl`, création des archives, image de conteneur, paquet Debian et version de Zigbee2MQTT |
| `ui` | Interface SvelteKit, composants UI SDK et système visuel Plan vivant |

Les distances du plan sont en centimètres et les températures en dixièmes de degré.

Les règles à suivre dans le code sont dans [CLAUDE.md](../CLAUDE.md), l'API dans [api.md](api.md), et l'écriture d'une extension dans [son guide](../extensions/README.md).

## Assistant IA

Un assistant IA peut lire et piloter l'interface ouverte dans un navigateur, avec les droits de la personne connectée. L'agent d'un navigateur compatible trouve seul les outils de la page (WebMCP) ; un agent qui exécute du code dans la page appelle `await agent.snapshot()`, puis `agent.act(…)`. Déverrouiller, effacer, enregistrer une automatisation ou toucher au réseau et aux extensions demande l'accord d'une personne à l'écran, et les comptes lui sont cachés. C'est une protection contre les gestes involontaires, pas contre un programme hostile déjà présent dans le navigateur.

## Vérifier

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test --workspace -- --ignored # avec Mosquitto, les paquets de l'essai Matter et la cible wasm32-wasip2
cd ui && npm run lint && npm run check && npm test && npm run build
shellcheck -s sh installer/*.sh installer/*/*.sh installer/debian/p*
```

GitHub lance les essais tous ensemble, avec [cargo-nextest](https://nexte.st), en deux fois moins de temps. L'essai de charge reste à part, parce que ses mesures demandent une machine libre. Les réglages sont dans `.config/nextest.toml`, et la même commande marche ici :

```sh
cargo nextest run --workspace --run-ignored all --no-fail-fast -E 'not binary(performance)'
```

Chaque essai a son propre programme, et d'autres tournent en même temps : un port se demande à `free_port`, jamais en dur, sauf celui qu'un vrai appareil impose, qu'un seul essai utilise.

L'essai Matter, dans `crates/server/tests/matter.rs`, ajoute, pilote et retire des appareils virtuels avec le vrai matterjs-server. Il tourne aussi avec `--ignored`, une fois ses paquets installés :

```sh
npm ci --prefix crates/matter/tests/maison
cargo test -p genkano-server --test matter -- --ignored
```

L'essai ESPHome, dans `crates/server/tests/esphome.rs`, joue un écran simulé. Un second relie un vrai programme ESPHome, compilé pour cette machine, si `ESPHOME_SCREEN` donne son chemin. GitHub ne le lance pas :

```sh
pip install esphome
esphome compile crates/esphome/tests/ecran.yaml
ESPHOME_SCREEN=crates/esphome/tests/.esphome/build/ecran-salon/.pioenvs/ecran-salon/program \
  cargo test -p genkano-server --test esphome -- --ignored
```

L'accès à distance, dans `crates/server/tests/remote.rs`, est essayé avec un faux `cloudflared` : l'essai entre lui-même par la porte du tunnel. Changer la version de `cloudflared`, c'est changer `VERSION` et les deux empreintes dans `crates/server/src/tunnel.rs` ; un essai avec `--ignored` télécharge les deux programmes et les vérifie. Rien n'essaie un vrai compte Cloudflare.

`installer/test.sh` installe, met à jour, casse et retire Genkano. Il efface tout : le lancer en root sur une machine jetable. GitHub le fait sur Ubuntu et macOS quand `installer` change.

Les essais de panne, dans `crates/server/tests/failures.rs`, coupent le courtier, le réseau, Zigbee2MQTT et le courant, puis vérifient que la maison se rétablit seule. Ils demandent `mosquitto` :

```sh
cargo test -p genkano-server --test failures -- --ignored
```

## Publier une version

1. Changer la version dans `Cargo.toml`, puis relancer `cargo check` ici et dans `extensions` pour les deux `Cargo.lock`. Fusionner dans `main`.
2. Sur GitHub, lancer le workflow « Publier » sur `main`, avec l'étiquette `v1.2.3`, égale à cette version.

GitHub compile, puis publie les archives, l'image de conteneur et les paquets Debian, et crée l'étiquette à la fin. Relancer le workflow avec une étiquette qui existe déjà reprend sa publication.

### Publier des extensions

Une extension se publie sans nouvelle version de Genkano :

1. Changer `version` dans son `manifest.json`, en trois nombres. Sans cela, rien n'est publié pour elle. Un changement dans `crates/zigbee`, `crates/matter`, `crates/esphome` ou `crates/automation` change aussi l'extension qui l'utilise. Fusionner dans `main`.
2. Dans [le dépôt du magasin](https://github.com/Genkano/store), proposer sa fiche avec la nouvelle `version` et le `commit` de `main`.

Le magasin compile l'extension, la contrôle, puis l'ajoute au catalogue quand ses relecteurs sont d'accord. Le catalogue garde la dernière version de chaque extension pour chaque interface de `extension.wit`, et chaque maison prend la plus récente qu'elle sait lancer. Une nouvelle version de Genkano, même avec une nouvelle interface, n'oblige pas à publier de nouveau les extensions : l'hôte relie par leurs noms celles qui sont faites pour une autre version (`crates/extension/src/named.rs`). Il annonce aussi les versions retirées, que chaque maison arrête à sa lecture suivante.

Pour essayer un magasin sur sa machine, avec un catalogue vide au départ :

```sh
: > vide.json
cargo run -p genkano-extension --bin publish-extensions -- vide.json magasin extensions/target/wasm32-wasip2/release/*.wasm
python3 -m http.server 8999 --directory magasin
cargo run -p genkano-server -- --store http://127.0.0.1:8999
```

Pour changer la version de Zigbee2MQTT, modifier `installer/zigbee2mqtt/package.json`, lancer `npm install --package-lock-only --ignore-scripts` dans ce dossier, puis changer aussi `installer/container/compose.yaml`.

## Performance

GitHub vérifie à chaque envoi que le programme réel reste sous ces limites, avec 600 entités, 5 écrans ouverts et un courtier Mosquitto. Les mesures viennent d'une machine x86-64 de 4 cœurs ; celles d'un Raspberry Pi 4 restent à faire.

| Mesure | Objectif de la v1 | Limite vérifiée | Mesuré |
| --- | --- | --- | --- |
| Mémoire, au plus | 100 Mo | 50 Mo | 26 Mo |
| dont mémoire propre | aucun | 20 Mo | 8 Mo |
| Du lancement à l'écran complet | 2 s | 500 ms | 20 ms |
| De l'appui à l'envoi de la commande, p95 | 20 ms | 5 ms | 0,3 à 0,7 ms |
| De l'appui à la confirmation affichée, p95 | aucun | 10 ms | 0,6 à 1,4 ms |

La mémoire propre est celle que le système ne peut pas reprendre. Le reste est surtout une copie du programme, que certains noyaux chargent en entier. L'extension Zigbee est comprise, les autres s'ajoutent. La version de développement, non optimisée, a une limite de 80 Mo, dont 24 de mémoire propre.

Vérifier un mot de passe prend 46 Mo de plus pendant un court instant.

```sh
cargo test --release -p genkano-server --test performance -- --ignored --nocapture
```
