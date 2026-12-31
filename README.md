# Rusty Home

Domotique locale en Rust, pilotée depuis le plan de la maison.

Le projet en est à la phase 2 : l'interface pilote une maison simulée, les appareils d'un Zigbee2MQTT ou ceux d'un serveur Matter. Le plan se dessine dans l'interface, un administrateur y ajoute, renomme et retire les appareils, et des comptes locaux protègent la maison.

- [Plan du projet](https://claude.ai/artifact/HbXZ3NfP6H2QoCuydKLMow)
- [Maquettes, direction Plan vivant](https://claude.ai/artifact/SA1jmuQwtnKMBAQBeTsMHF)

## Installer

Sur Linux (x86-64 ou ARM64, Raspberry Pi 64 bits compris) avec systemd ou OpenRC, ou sur macOS avec Homebrew :

```sh
git clone https://github.com/vtalbot/rusty-home.git && cd rusty-home
sh installer/install.sh check     # montre ce qui manque, sans rien changer
sh installer/install.sh install
```

L'installateur ajoute les dépendances absentes, compile Rusty Home, trouve la clé Zigbee, règle Mosquitto et Zigbee2MQTT, puis lance trois services qui reviennent à chaque démarrage. Il affiche à la fin l'adresse et le code du premier compte. Ensuite :

| Commande | Effet |
| --- | --- |
| `rusty-homectl update` | Prend la dernière version. Si elle ne répond pas, remet la précédente avec ses données |
| `rusty-homectl rollback` | Revient à la version d'avant la dernière mise à jour |
| `rusty-homectl status` | Version, services et adresse |
| `rusty-homectl logs rusty-home-zigbee` | Derniers messages d'un service |
| `rusty-homectl coordinator` | Choisit la clé Zigbee branchée après l'installation |
| `rusty-homectl install --address 127.0.0.1:8420` | Change un réglage |
| `rusty-homectl uninstall` | Retire tout sauf les données, que `--purge` efface aussi |

`rusty-homectl help` donne toutes les options : maison simulée, Zigbee2MQTT déjà en marche, clé Zigbee en réseau.

- Le programme est dans `/opt/rusty-home`, les réglages dans `/etc/rusty-home` et les données dans `/var/lib/rusty-home`. Sur macOS, les deux derniers sont sous `/usr/local`.
- Le courtier de Rusty Home écoute sur le port 18830 de cette machine, avec un mot de passe. Un autre Mosquitto garde son port et ses réglages.
- Zigbee2MQTT et son Node.js ont une version fixe, vérifiée par empreinte. Pour changer Zigbee2MQTT, modifier `installer/zigbee2mqtt/package.json`, puis lancer `npm install --package-lock-only --ignore-scripts` dans ce dossier.
- Une clé à puce EFR32MG21 et CH9102F, comme la Sonoff ZBDongle-E et ses copies, est reconnue à sa puce USB et réglée en `ember`. Son micrologiciel doit être EmberZNet 7.4 ou plus : l'installateur le dit s'il est trop ancien.
- Le port n'est pas ouvert dans le pare-feu : l'installateur donne la commande.

Le workflow « Publier », lancé sur `main` avec une étiquette comme `v1.2.3`, égale à la version de `Cargo.toml`, publie sur GitHub des archives prêtes à l'emploi. Une seule ligne installe alors la dernière version, sans rien compiler :

```sh
curl -fsSL https://raw.githubusercontent.com/vtalbot/rusty-home/main/installer/install.sh | bash
```

Les options vont à la fin : `| bash -s -- --address 127.0.0.1:8420`.

### Avec Docker

`installer/container/compose.yaml` lance Rusty Home, Zigbee2MQTT et leur courtier, sur une machine Linux x86-64 ou ARM64. Copier ce fichier dans un dossier, écrire à côté le nom et le type de la clé Zigbee dans `.env` (le fichier compose explique lequel choisir), puis démarrer :

```sh
echo "COORDINATOR=$(ls /dev/serial/by-id/* | head -n 1)" >.env
echo "ADAPTER=ember" >>.env
docker compose up --detach
docker compose logs rusty-home   # donne le code du premier compte
```

L'interface est sur `https://ADRESSE-DE-LA-MACHINE:8420`. La maison et ses copies sont dans le volume `rusty-home_home`. Pour mettre à jour : `docker compose pull && docker compose up --detach`.

Avec un Zigbee2MQTT déjà en marche ailleurs, l'image suffit. Sans option, elle montre la maison simulée :

```sh
docker run --detach --name rusty-home --publish 8420:8420 --volume rusty-home:/data \
  ghcr.io/vtalbot/rusty-home --zigbee2mqtt courtier.local:1883
```

### Avec le paquet Debian

Pour Debian, Ubuntu et Raspberry Pi OS 64 bits, quand Zigbee2MQTT ou matterjs-server sont déjà installés. Télécharger le fichier `.deb` de la [dernière version](https://github.com/vtalbot/rusty-home/releases/latest), puis :

```sh
sudo apt install ./rusty-home-linux-*.deb
sudoedit /etc/default/rusty-home      # relie la vraie maison et ouvre le réseau local
sudo systemctl restart rusty-home
sudo cat /var/lib/rusty-home/code     # code du premier compte
```

Installer le fichier d'une version plus récente met à jour sans toucher aux réglages. `apt remove` garde la maison, `apt purge` l'efface avec ses copies. Le paquet et `rusty-homectl` ne s'installent pas ensemble.

L'image et les paquets paraissent avec chaque version, à partir de celle qui suit la 0.1.0.

## Essayer

Avec Rust 1.100 et Node.js 22, ou plus récents :

```sh
npm --prefix ui ci && npm --prefix ui run build
rustup target add wasm32-wasip2
cargo build --release -p zigbee -p matter -p automation -p energy -p history --target wasm32-wasip2 --manifest-path extensions/Cargo.toml
cargo run --release -p rusty-home-server
```

La maison simulée s'ouvre sur http://127.0.0.1:8420. Les extensions livrées apportent les écrans Énergie et Historique, exécutent les automatisations, et relient les appareils. Pour relier de vrais appareils Zigbee :

```sh
cargo run --release -p rusty-home-server -- --zigbee2mqtt adresse-du-courtier
```

Si le courtier est Mosquitto, ajouter `set_tcp_nodelay true` à sa configuration : sinon, il retient les changements d'état jusqu'à 40 ms.

Pour relier des appareils Matter, installer [matterjs-server](https://github.com/matter-js/matterjs-server), le serveur Matter de l'Open Home Foundation, sur une machine reliée en IPv6 au réseau de la maison :

```sh
cargo run --release -p rusty-home-server -- --matter adresse-du-serveur
```

Son port habituel est 5580, et les deux options vont ensemble. Ce serveur n'a pas de mot de passe : ne pas l'ouvrir au-delà de la machine ou d'un réseau de confiance. Sans Bluetooth, il n'ajoute que des appareils déjà présents sur le réseau, partagés depuis une autre application.

Avec de vrais appareils, le programme affiche un code : l'interface le demande pour créer le premier compte, administrateur. Un administrateur dessine le plan et gère les comptes, un membre pilote la maison. La maison simulée n'a pas de compte.

Le plan, les comptes et l'historique sont gardés dans `rusty-home.db`, dans le dossier courant ; `--data` choisit un autre fichier. Celui de la maison simulée est oublié à l'arrêt.

Chaque nuit à partir de 3 h, une copie de ce fichier va dans `rusty-home.backups`, à côté ; `--backups` choisit un autre dossier. Elle est relue en entier avant d'être gardée : les sept dernières nuits, puis la première copie de chaque semaine pendant cinq semaines. L'écran Sauvegardes en fait une à la demande, en télécharge, en ajoute et en restaure. Restaurer copie d'abord l'état actuel, puis redémarre le programme. Les sessions ouvertes, le certificat et les réseaux Zigbee et Matter ne sont pas dans ces copies.

Le serveur n'écoute que sur cette machine. Pour l'ouvrir au réseau local :

```sh
cargo run --release -p rusty-home-server -- --zigbee2mqtt adresse-du-courtier --address 0.0.0.0:8420
```

La connexion est alors chiffrée avec un certificat créé une seule fois à côté de la sauvegarde. Aucune autorité ne le connaît : chaque navigateur demande une confirmation, et l'empreinte affichée au démarrage permet de vérifier que c'est le bon. `--certificate` et `--key` utilisent un autre certificat. `--no-encryption` laisse passer les mots de passe en clair.

La température, l'humidité et la consommation sont relevées toutes les 10 secondes et résumées toutes les 5 minutes : minimum, moyenne et maximum. Après 31 jours, une ligne par heure suffit, et tout s'efface après 2 ans. Une coupure perd 5 minutes de mesures au plus.

L'écran « Apparence » change le thème de toute la maison : la teinte des fonds, son intensité, la couleur des pièces allumées et la forme des coins. Un administrateur essaie sur son écran, puis enregistre pour tous. Les textes restent lisibles dans chaque thème, un test le vérifie. Le choix du jour ou de la nuit appartient à chaque écran.

L'écran « Mises à jour », réservé aux administrateurs, signale une nouvelle version, l'installe et montre chaque étape. Pour le savoir, Rusty Home demande une fois par jour à GitHub le numéro de la dernière version, sans rien envoyer sur la maison. La version d'avant reste gardée : l'écran ou `rusty-homectl rollback` y revient. Si elle ne lit pas les données actuelles, la maison redevient celle d'avant la mise à jour, et l'état quitté reste copié sur la machine. L'installation par un bouton demande `rusty-homectl` et systemd ; ailleurs, l'écran signale la nouvelle version et rappelle la commande.

Avec Docker ou le paquet Debian, une copie est aussi faite avant chaque changement de format des données. Pour revenir en arrière, remettre l'ancienne image ou l'ancien paquet, puis restaurer la copie dont le nom finit par `-update.db` si l'ancienne version refuse les données.

Une tablette fixée au mur a son propre mode, dans « Apparence », sur cette tablette seulement : un accueil sans menu avec l'heure, le plan ou un tableau, et les scènes. Sans geste, elle passe au noir et ne montre que l'heure, qui se déplace pour ne pas marquer l'écran. Le premier appui la réveille sans rien commander, et une alarme de fumée, de gaz ou d'eau la réveille aussi. Elle garde l'écran allumé si le navigateur le permet, ce qui demande une connexion chiffrée, et recharge l'interface après une mise à jour du serveur. Chacun peut la toucher : la connecter avec un compte de membre. Si le navigateur accepte le certificat du serveur, Rusty Home peut aussi s'ajouter à l'écran d'accueil d'un téléphone ou d'une tablette.

L'interface est en français et en anglais. Elle suit la langue du navigateur, et « Apparence » permet d'en choisir une autre pour cet écran seulement. Les noms des pièces, des appareils et des scènes restent ceux que la maison leur a donnés, et une extension installée garde la langue de son auteur. L'installateur et le terminal parlent français.

L'écran Énergie additionne la puissance que donnent les prises et les appareils, par heure, jour, mois et année, et la compare à la durée d'avant. Une coupure n'est pas devinée : elle ne compte pas. Un compteur général s'ajouterait à ses propres appareils, car rien ne le distingue encore. L'écran Historique compare jusqu'à six courbes sur la même échelle.

Ces deux écrans sont des extensions livrées, `extensions/energy` et `extensions/history`. Rusty Home relève et garde les mesures, l'extension les calcule et décrit l'écran, puis Rusty Home le dessine. L'énergie est gardée heure par heure pendant deux ans, comme le reste de l'historique.

Chaque personne compose ses tableaux de bord avec des cartes : appareil, pièce, scène, courbe ou étage. Un tableau reste privé, même pour un administrateur, sauf si un administrateur le montre à toute la maison. L'API est `/api/v1/boards`.

Rusty Home exécute des automatisations : un déclencheur (valeur, bouton, appareil muet, heure, soleil, présence), des conditions et des actions, avec délais, choix et scènes. L'écran « Automatisations » les montre comme des phrases : un administrateur en touche les mots pour les changer, et peut copier l'état d'une pièce pour en faire une scène. L'API fait de même. Sur la maison simulée :

```sh
curl http://127.0.0.1:8420/api/v1/automations --data '{
  "name": "Lumière du couloir",
  "triggers": [{"on": "state", "device": "palier.presence", "test": {"comparison": "equal", "capability": "occupancy", "value": true}}],
  "actions": [
    {"do": "command", "device": "palier.plafonnier", "command": "set_power", "value": true},
    {"do": "wait", "seconds": 120},
    {"do": "command", "device": "palier.plafonnier", "command": "set_power", "value": false}
  ],
  "mode": {"type": "restart"}
}'
```

| Adresse, sous `/api/v1` | Usage |
| --- | --- |
| `automations`, `automations/{numéro}` | Lire, ajouter (`POST`), remplacer (`PUT`) ou effacer (`DELETE`) une automatisation |
| `automations/{numéro}/traces` | Ce qu'elle a fait ou non, et pourquoi, du plus récent au plus ancien. Les 20 derniers lancements et les 20 derniers refus sont gardés en mémoire, jusqu'au prochain arrêt du serveur |
| `automations/trial` | Joue une automatisation sans rien envoyer (`POST`) : `{"automation": {…}, "trigger": 0, "time": "22:30", "forced": false}`. La réponse est une trace |
| `scenes`, `scenes/{numéro}` | De même pour une scène : `{"name": "Film", "commands": [{"device": "salon.plafonnier", "command": "set_brightness", "value": 20}]}` |
| `scenes/{numéro}/run` | Applique la scène (`POST`), ouvert aux membres |
| `place` | L'endroit de la maison (`PUT`) : `{"latitude": 48.86, "longitude": 2.35, "time_zone": "Europe/Paris"}` |
| `presence` | La personne connectée se dit présente ou partie (`PUT`) : `{"home": false}` |

Sans endroit, les horaires suivent l'heure de la machine et ceux du soleil ne se lancent pas. Personne ne détecte encore les départs : chacun annonce le sien. Un horaire manqué pendant un arrêt ou une veille est perdu.

Une attente survit à un redémarrage du serveur ou à une coupure de courant. Elle continue une fois les appareils revenus, après dix secondes pour recevoir leurs valeurs, ou au bout de cinq minutes s'il en manque. Une attente finie depuis plus de 24 heures est abandonnée, et une automatisation modifiée repart de zéro. Une attente commencée moins d'une seconde avant la coupure peut être perdue. `crates/automation/src/definition.rs` décrit tous les champs.

Le moteur est une extension livrée, `extensions/automation`. Rusty Home garde les automatisations, les scènes, le lieu, la présence et les attentes, donc une sauvegarde les contient toutes ; l'extension les exécute. Arrêtée, elle emporte l'écran « Automatisations », rien n'est perdu, et les scènes d'un tableau de bord marchent encore. Une autre extension peut la remplacer.

Un assistant IA peut lire et piloter l'interface ouverte dans un navigateur, avec les droits de la personne connectée. L'agent d'un navigateur compatible trouve seul les outils de la page (WebMCP) ; un agent qui exécute du code dans la page appelle `await agent.snapshot()`, puis `agent.act(…)`. Déverrouiller, effacer, enregistrer une automatisation ou toucher au réseau et aux extensions demande l'accord d'une personne à l'écran, et les comptes lui sont cachés. C'est une protection contre les gestes involontaires, pas contre un programme hostile déjà présent dans le navigateur.

Pour travailler sur l'interface, laisser le serveur ouvert et lancer `npm run dev` dans `ui`. Une autre commande aide à chercher un problème :

```sh
cargo run -p rusty-home-sim -- events 50
```

## Organisation

| Dossier | Contenu |
| --- | --- |
| `crates/automation` | Moteur d'automatisations, sans horloge ni réseau : déclencheurs, conditions, actions, délais, modes, horaires, soleil et scènes. L'extension `extensions/automation` le relie à la maison |
| `crates/extension` | Extensions WebAssembly : interface (`wit/extension.wit`), permissions, isolation et relance, connexions MQTT et Matter, appareils qu'elles apportent |
| `crates/link` | Ce que partagent Zigbee et Matter : changements, appareils physiques, santé et suivi des commandes |
| `crates/matter` | Ce que dit matterjs-server : appareils, ponts, valeurs, commandes, ajout et retrait. L'extension `extensions/matter` le relie à la maison |
| `crates/model` | Plan, pièces, appareils, capacités, états, commandes et événements |
| `crates/server` | Programme `rusty-home` : état de la maison, comptes, sauvegarde SQLite, historique, connexion chiffrée, API `/api/v1` et interface |
| `crates/sim` | Maison simulée de 20 pièces et 549 entités, toujours identique pour une même graine |
| `crates/zigbee` | Ce que dit Zigbee2MQTT : appareils, valeurs, commandes, ajout et retrait, santé du réseau. L'extension `extensions/zigbee` le relie à la maison |
| `extensions` | Kit Rust pour écrire une extension, les extensions livrées (Zigbee, Matter, Automatisations, Énergie, Historique), et deux exemples : chauffage et fenêtres, volets et chaleur |
| `installer` | Installateur, commande `rusty-homectl`, création des archives, image de conteneur, paquet Debian et version de Zigbee2MQTT |
| `ui` | Interface SvelteKit, composants UI SDK et système visuel Plan vivant |

Les distances du plan sont en centimètres et les températures en dixièmes de degré.

## Extensions

Une extension est un seul fichier WebAssembly, avec sa fiche en JSON dans la section `rusty-home:manifest`. [Le guide](extensions/README.md) explique comment en écrire une en Rust, avec deux exemples complets. Un administrateur l'installe depuis l'écran `/extensions/`, lit ce qu'elle demande, puis choisit ses appareils. L'écran utilise cette API :

| Demande | Effet |
| --- | --- |
| `GET /api/v1/extensions` | Liste les extensions et leur état |
| `POST /api/v1/extensions` | Installe ou met à jour le programme envoyé, sans le démarrer s'il demande une nouvelle permission |
| `PUT /api/v1/extensions/{id}` | Accepte ses permissions et la démarre ou l'arrête : `{"permissions": …, "devices": "all", "enabled": true}` |
| `DELETE /api/v1/extensions/{id}` | La retire |
| `POST /api/v1/extensions/{id}/cards/{carte}/{bouton}` | Appuie sur le bouton d'une de ses cartes, ouvert aux membres |
| `GET /api/v1/extensions/{id}/screens/{écran}` | Demande un de ses écrans, avec `zone` pour l'heure de la personne et les réglages de l'écran, ouvert aux membres |

Une extension peut montrer des cartes, à ajouter aux tableaux de bord. Elle n'en donne que les textes et les boutons : Rusty Home les dessine, et écrit toujours son nom dessus. Elle peut aussi ajouter des écrans à la navigation, dessinés de la même façon. Tous les membres de la maison voient les cartes et les écrans.

Zigbee est une extension livrée avec Rusty Home. Elle démarre seule quand un courtier est donné, et se met à jour avec lui. Un administrateur peut l'arrêter : ses appareils quittent la maison et gardent leur place sur le plan. Son programme `zigbee.wasm` est lu dans le dossier de `--extensions`, par défaut `extensions/target/wasm32-wasip2/release`.

Les extensions compilées sont gardées dans `rusty-home.cache`, à côté de la base : elles redémarrent en quelques millisecondes. Ce dossier peut être effacé quand le serveur est arrêté. Seul le compte du serveur doit pouvoir y écrire, car son contenu est exécuté.

Une extension signée ne se met à jour qu'avec un programme signé par la même clé. Une extension sans signature reste acceptée, et l'écran le dit.

Elle joint seulement les serveurs écrits dans sa fiche. Une adresse d'Internet demande `https`, et son nom ne peut pas mener au réseau de la maison.

## Vérifier

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test --workspace -- --ignored # avec Mosquitto, les paquets de l'essai Matter et la cible wasm32-wasip2
cd ui && npm run lint && npm run check && npm test && npm run build
shellcheck -s sh installer/*.sh installer/*/*.sh installer/debian/p*
```

L'essai Matter, dans `crates/server/tests/matter.rs`, ajoute, pilote et retire des appareils virtuels avec le vrai matterjs-server. Il tourne aussi avec `--ignored`, une fois ses paquets installés :

```sh
npm ci --prefix crates/matter/tests/maison
cargo test -p rusty-home-server --test matter -- --ignored
```

`installer/test.sh` installe, met à jour, casse et retire Rusty Home. Il efface tout : le lancer en root sur une machine jetable. GitHub le fait sur Ubuntu et macOS quand `installer` change.

Les essais de panne, dans `crates/server/tests/failures.rs`, coupent le courtier, le réseau, Zigbee2MQTT et le courant, puis vérifient que la maison se rétablit seule. Ils demandent `mosquitto` :

```sh
cargo test -p rusty-home-server --test failures -- --ignored
```

## Performance

GitHub vérifie à chaque envoi que le programme réel reste sous ces limites, avec 600 entités, 5 écrans ouverts et un courtier Mosquitto. Les mesures viennent d'une machine x86-64 de 4 cœurs ; celles d'un Raspberry Pi 4 restent à faire.

| Mesure | Objectif de la v1 | Limite vérifiée | Mesuré |
| --- | --- | --- | --- |
| Mémoire, au plus | 100 Mo | 50 Mo | 26 Mo |
| dont mémoire propre | aucun | 20 Mo | 8 Mo |
| Du lancement à l'écran complet | 2 s | 500 ms | 20 ms |
| De l'appui à l'envoi de la commande, p95 | 20 ms | 5 ms | 0,3 à 0,7 ms |
| De l'appui à la confirmation affichée, p95 | aucun | 10 ms | 0,6 à 1,4 ms |

La mémoire propre est celle que le système ne peut pas reprendre. Le reste est surtout une copie du programme, que certains noyaux chargent en entier. L'extension Zigbee est comprise, les autres s'ajoutent. La version de développement, non optimisée, a une limite de 70 Mo.

Vérifier un mot de passe prend 46 Mo de plus pendant un court instant.

```sh
cargo test --release -p rusty-home-server --test performance -- --ignored --nocapture
```
