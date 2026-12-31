# Installer Genkano

| Façon | Pour qui |
| --- | --- |
| [Une ligne](#en-une-ligne) | La plupart des maisons : Linux ou macOS, avec ou sans clé Zigbee |
| [Docker](#avec-docker) | Une machine Linux qui fait déjà tourner des conteneurs |
| [Paquet Debian](#avec-le-paquet-debian) | Debian ou Ubuntu, avec un Zigbee2MQTT ou un matterjs-server déjà installé |
| [Depuis le code](developper.md#lancer-depuis-le-code) | Essayer ou modifier Genkano |

## En une ligne

Sur Linux 64 bits (x86-64 ou ARM64, Raspberry Pi compris) avec systemd ou OpenRC, ou sur macOS avec Homebrew :

```sh
curl -fsSL https://raw.githubusercontent.com/Genkano/genkano/main/installer/install.sh | bash
```

La dernière version publiée est téléchargée et vérifiée, sans rien compiler. Les options vont à la fin : `| bash -s -- --address 127.0.0.1:8420`. Pour voir d'abord ce qui manque, sans rien changer :

```sh
git clone https://github.com/Genkano/genkano.git && cd genkano
sh installer/install.sh check
```

`sh installer/install.sh install` installe alors la version de ce dossier, en la compilant.

L'installateur ajoute les dépendances absentes, trouve la clé Zigbee, règle Mosquitto et Zigbee2MQTT, puis lance trois services qui reviennent à chaque démarrage. Il affiche à la fin l'adresse et le code du premier compte. La suite est dans [Utiliser](utiliser.md#premier-démarrage).

| Commande | Effet |
| --- | --- |
| `genkanoctl update` | Prend la dernière version. Si elle ne répond pas, remet la précédente avec ses données |
| `genkanoctl rollback` | Revient à la version d'avant la dernière mise à jour |
| `genkanoctl status` | Version, services et adresse |
| `genkanoctl code` | Code du premier compte |
| `genkanoctl logs genkano-zigbee` | Derniers messages d'un service |
| `genkanoctl coordinator` | Choisit la clé Zigbee branchée après l'installation |
| `genkanoctl install --address 127.0.0.1:8420` | Change un réglage |
| `genkanoctl install --matter` | Ajoute le [serveur Matter](#relier-matter) |
| `genkanoctl uninstall` | Retire tout sauf les données, que `--purge` efface aussi |

`genkanoctl help` donne toutes les options : maison simulée, Zigbee2MQTT déjà en marche, clé Zigbee en réseau.

- Le programme est dans `/opt/genkano`, les réglages dans `/etc/genkano` et les données dans `/var/lib/genkano`. Sur macOS, les deux derniers sont sous `/usr/local`.
- Le courtier de Genkano écoute sur le port 18830 de cette machine, avec un mot de passe. Un autre Mosquitto garde son port et ses réglages.
- Zigbee2MQTT et son Node.js ont une version fixe, vérifiée par empreinte. Pour changer Zigbee2MQTT, modifier `installer/zigbee2mqtt/package.json`, puis lancer `npm install --package-lock-only --ignore-scripts` dans ce dossier.
- Une clé à puce EFR32MG21 et CH9102F, comme la Sonoff ZBDongle-E et ses copies, est reconnue à sa puce USB et réglée en `ember`. Son micrologiciel doit être EmberZNet 7.4 ou plus : l'installateur le dit s'il est trop ancien.
- Le port n'est pas ouvert dans le pare-feu : l'installateur donne la commande.

Sur Windows, passer par WSL 2.

## Avec Docker

`installer/container/compose.yaml` lance Genkano, Zigbee2MQTT et leur courtier, sur une machine Linux x86-64 ou ARM64. Copier ce fichier dans un dossier, écrire à côté le nom et le type de la clé Zigbee dans `.env` (le fichier compose explique lequel choisir), puis démarrer :

```sh
echo "COORDINATOR=$(ls /dev/serial/by-id/* | head -n 1)" >.env
echo "ADAPTER=ember" >>.env
docker compose up --detach
docker compose logs genkano   # donne le code du premier compte
```

L'interface est sur `https://ADRESSE-DE-LA-MACHINE:8420`. La maison et ses copies sont dans le volume `genkano_home`. Pour mettre à jour : `docker compose pull && docker compose up --detach`.

Avec un Zigbee2MQTT déjà en marche ailleurs, l'image suffit. Sans option, elle montre la maison simulée :

```sh
docker run --detach --name genkano --publish 8420:8420 --volume genkano:/data \
  ghcr.io/genkano/genkano --zigbee2mqtt courtier.local:1883
```

Un fichier `compose.yaml` écrit pour Rusty Home reste valable : y changer seulement l'image en `ghcr.io/genkano/genkano`. Dans le nouveau fichier, écrire `name: rusty-home` pour retrouver les mêmes volumes.

## Avec le paquet Debian

Pour Debian, Ubuntu et Raspberry Pi OS 64 bits, quand Zigbee2MQTT ou matterjs-server sont déjà installés. Télécharger le fichier `.deb` de la [dernière version](https://github.com/Genkano/genkano/releases/latest), puis :

```sh
sudo apt install ./genkano-linux-*.deb
sudoedit /etc/default/genkano      # relie la vraie maison et ouvre le réseau local
sudo systemctl restart genkano
sudo cat /var/lib/genkano/code     # code du premier compte
```

Installer le fichier d'une version plus récente met à jour sans toucher aux réglages. `apt remove` garde la maison, `apt purge` l'efface avec ses copies. Le paquet et `genkanoctl` ne s'installent pas ensemble.

## Relier Matter

Les appareils Matter passent par [matterjs-server](https://github.com/matter-js/matterjs-server), le serveur Matter de l'Open Home Foundation. `genkanoctl` l'installe à la demande, à côté de Zigbee ou seul :

```sh
sudo genkanoctl install --matter                # avec ce qui est déjà réglé
sudo genkanoctl install --matter --no-zigbee    # Matter seulement
```

À la première installation, ces options vont à la fin de la ligne : `| bash -s -- --matter`. `--no-matter` retire ce serveur, mais garde son réseau dans les données.

- La machine doit être reliée en IPv6 au réseau de la maison. L'adresse locale que Linux et macOS se donnent seuls suffit, sans IPv6 chez le fournisseur Internet.
- Ce serveur n'a pas de mot de passe. Celui de Genkano n'écoute que cette machine, sur le port 18840. Tout programme de cette machine peut donc le joindre.
- Il prend environ 150 Mo de mémoire et 210 Mo de disque. Sa version est fixe, vérifiée par empreinte, dans `installer/matter-server/package.json`.
- Le Bluetooth n'est pas réglé : un appareil neuf rejoint d'abord le réseau avec l'application de son fabricant ou du téléphone, puis se partage avec Genkano par un nouveau code.

Avec un matterjs-server déjà en marche, donner son adresse : `--matter-server hôte:5580` avec `genkanoctl`, ou `--matter hôte:5580` avec Docker (à la ligne `command` du fichier compose) et le paquet Debian (dans `/etc/default/genkano`). Ne pas ouvrir ce serveur au-delà d'un réseau de confiance.

## Relier ESPHome

Il n'y a rien à installer : une maison reliée à Zigbee ou à Matter accepte aussi les appareils ESPHome, depuis l'écran « Appareils ». Pour une maison sans Zigbee ni Matter :

```sh
sudo genkanoctl install --esphome
```

Avec Docker ou le paquet Debian, l'option s'écrit aussi `--esphome`. Genkano joint chaque appareil sur le port 6053. Depuis un conteneur Docker, la recherche sur le réseau ne trouve rien et les noms en `.local` ne marchent pas : écrire l'adresse IP, et la réserver à l'appareil dans la box.

## Relier un courtier Mosquitto existant

Ajouter `set_tcp_nodelay true` à sa configuration : sinon, il retient les changements d'état jusqu'à 40 ms. Son compte se donne dans les variables `MQTT_USERNAME` et `MQTT_PASSWORD`.

## Venir de Rusty Home

Genkano s'est appelé Rusty Home jusqu'à la version 0.1.3. La mise à jour garde la maison, les comptes et les réglages.

- **Avec `rusty-homectl`** : lancer une dernière fois `sudo rusty-homectl update`, ou utiliser l'écran « Mises à jour ». La commande devient `genkanoctl`, et l'ancienne marche encore. Les dossiers et les services de cette maison gardent leur ancien nom, comme `/var/lib/rusty-home` : elle peut ainsi revenir à la version d'avant.
- **Avec Docker** : changer l'image pour `ghcr.io/genkano/genkano`, sans changer de volume.
- **Avec le paquet Debian** : installer le paquet `genkano`. Il remplace `rusty-home` et reprend sa maison et ses réglages.
