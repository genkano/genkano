# Installer Rusty Home

| Façon | Pour qui |
| --- | --- |
| [Une ligne](#en-une-ligne) | La plupart des maisons : Linux ou macOS, avec ou sans clé Zigbee |
| [Docker](#avec-docker) | Une machine Linux qui fait déjà tourner des conteneurs |
| [Paquet Debian](#avec-le-paquet-debian) | Debian ou Ubuntu, avec un Zigbee2MQTT ou un matterjs-server déjà installé |
| [Depuis le code](developper.md#lancer-depuis-le-code) | Essayer ou modifier Rusty Home |

L'image Docker et le paquet Debian paraissent avec chaque version publiée après la 0.1.0. S'ils manquent sur la [page des versions](https://github.com/vtalbot/rusty-home/releases), prendre une autre façon.

## En une ligne

Sur Linux 64 bits (x86-64 ou ARM64, Raspberry Pi compris) avec systemd ou OpenRC, ou sur macOS avec Homebrew :

```sh
curl -fsSL https://raw.githubusercontent.com/vtalbot/rusty-home/main/installer/install.sh | bash
```

La dernière version publiée est téléchargée et vérifiée, sans rien compiler. Les options vont à la fin : `| bash -s -- --address 127.0.0.1:8420`. Pour voir d'abord ce qui manque, sans rien changer :

```sh
git clone https://github.com/vtalbot/rusty-home.git && cd rusty-home
sh installer/install.sh check
```

`sh installer/install.sh install` installe alors la version de ce dossier, en la compilant.

L'installateur ajoute les dépendances absentes, trouve la clé Zigbee, règle Mosquitto et Zigbee2MQTT, puis lance trois services qui reviennent à chaque démarrage. Il affiche à la fin l'adresse et le code du premier compte. La suite est dans [Utiliser](utiliser.md#premier-démarrage).

| Commande | Effet |
| --- | --- |
| `rusty-homectl update` | Prend la dernière version. Si elle ne répond pas, remet la précédente avec ses données |
| `rusty-homectl rollback` | Revient à la version d'avant la dernière mise à jour |
| `rusty-homectl status` | Version, services et adresse |
| `rusty-homectl code` | Code du premier compte |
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

Sur Windows, passer par WSL 2.

## Avec Docker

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

## Avec le paquet Debian

Pour Debian, Ubuntu et Raspberry Pi OS 64 bits, quand Zigbee2MQTT ou matterjs-server sont déjà installés. Télécharger le fichier `.deb` de la [dernière version](https://github.com/vtalbot/rusty-home/releases/latest), puis :

```sh
sudo apt install ./rusty-home-linux-*.deb
sudoedit /etc/default/rusty-home      # relie la vraie maison et ouvre le réseau local
sudo systemctl restart rusty-home
sudo cat /var/lib/rusty-home/code     # code du premier compte
```

Installer le fichier d'une version plus récente met à jour sans toucher aux réglages. `apt remove` garde la maison, `apt purge` l'efface avec ses copies. Le paquet et `rusty-homectl` ne s'installent pas ensemble.

## Relier Matter

Installer [matterjs-server](https://github.com/matter-js/matterjs-server), le serveur Matter de l'Open Home Foundation, sur une machine reliée en IPv6 au réseau de la maison, puis donner son adresse à Rusty Home avec `--matter hôte:5580`. Cette option va avec `--zigbee2mqtt`.

- Avec Docker, l'ajouter à la ligne `command` du fichier compose. Avec le paquet Debian, dans `/etc/default/rusty-home`.
- `rusty-homectl` n'installe pas encore ce serveur et ne prend pas encore cette option.
- Ce serveur n'a pas de mot de passe : ne pas l'ouvrir au-delà de la machine ou d'un réseau de confiance.
- Sans Bluetooth, il n'ajoute que des appareils déjà présents sur le réseau, partagés depuis une autre application.

## Relier un courtier Mosquitto existant

Ajouter `set_tcp_nodelay true` à sa configuration : sinon, il retient les changements d'état jusqu'à 40 ms. Son compte se donne dans les variables `MQTT_USERNAME` et `MQTT_PASSWORD`.
