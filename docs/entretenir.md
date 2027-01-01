# Entretenir Genkano

## Mettre à jour

L'écran « Mises à jour », réservé aux administrateurs, signale une nouvelle version, l'installe et montre chaque étape. Le menu porte une pastille quand il y en a une. Pour le savoir, Genkano demande une fois par jour à GitHub le numéro de la dernière version, sans rien envoyer sur la maison.

Pendant le travail, « Détail en direct » montre ce que fait l'installateur, ligne par ligne. Le détail du dernier changement de version reste ensuite au bas de l'écran, ouvert s'il a échoué. Il ne couvre que ce qui est demandé depuis l'interface : `sudo genkanoctl update` écrit dans le terminal.

| Installation | Mettre à jour | Revenir en arrière |
| --- | --- | --- |
| `genkanoctl` avec systemd | Bouton de l'écran, ou `sudo genkanoctl update` | Bouton de l'écran, ou `sudo genkanoctl rollback` |
| `genkanoctl` sans systemd, macOS | `sudo genkanoctl update` | `sudo genkanoctl rollback` |
| Docker | `docker compose pull && docker compose up --detach` | `VERSION=` avec l'ancien numéro dans `.env`, puis `docker compose up --detach` |
| Paquet Debian | `sudo apt install ./` avec le nouveau fichier | Même commande avec l'ancien fichier et `--allow-downgrades` |

Avec `genkanoctl`, la maison est copiée avant chaque mise à jour. Si la nouvelle version ne répond pas, l'ancienne revient seule avec ses données. Si l'ancienne version ne lit pas les données actuelles, revenir en arrière rend la maison d'avant la mise à jour, et l'état quitté reste copié sur la machine.

Avec Docker ou le paquet Debian, une copie est faite avant chaque changement de format des données. Si l'ancienne version refuse les données, remettre à leur place la copie dont le nom finit par `-update.db`, comme expliqué [plus bas](#restaurer-sans-linterface).

Les extensions se mettent à jour à part, depuis l'écran « Extensions ». Genkano lit une fois par jour le catalogue du magasin sur GitHub, sans rien envoyer sur la maison. Rien ne s'installe sans qu'un administrateur le demande.

Une nouvelle version de Genkano peut ne plus savoir lancer une extension déjà installée. Elle reste alors dans la liste, arrêtée, avec son accord, ses réglages et ses appareils, et « Mettre à jour » la remet en marche dès que le magasin a une version qui convient.

## Sauvegardes

Chaque nuit à partir de 3 h, la maison est copiée, puis la copie est relue en entier avant d'être gardée : les sept dernières nuits, puis la première copie de chaque semaine pendant cinq semaines. L'écran « Sauvegardes » en fait une à la demande, en télécharge, en ajoute et en restaure. Restaurer copie d'abord l'état actuel, puis redémarre : il faut se reconnecter.

Une copie contient le plan, les comptes, les automatisations, les scènes, les tableaux, l'historique, les appareils ESPHome avec leur clé, et les appareils reliés par une extension, comme un téléviseur, avec ce qui prouve à chacun que c'est Genkano, l'accès aux comptes en ligne, comme Hilo, Tuya, Wyze ou eufy, et l'accès à distance. Elle ne contient pas :

- les sessions ouvertes et le certificat ;
- les réseaux Zigbee et Matter, gardés par Zigbee2MQTT et matterjs-server. Sans leur propre copie, il faudrait associer de nouveau chaque appareil. Avec `genkanoctl`, ils sont dans les dossiers `zigbee` et `matter`, à côté de `serveur` : les copier avec les services arrêtés (`sudo genkanoctl stop`).

Garder de temps en temps une copie ailleurs que sur cette machine. Elle contient les comptes, avec leurs mots de passe sous forme d'empreintes, et en clair les clés des appareils ESPHome, des téléviseurs, des comptes en ligne, du tunnel Cloudflare et de la double authentification : la garder privée.

### Où sont les fichiers

| Installation | Maison | Copies |
| --- | --- | --- |
| `genkanoctl`, Linux | `/var/lib/genkano/serveur/genkano.db` | `/var/lib/genkano/copies` |
| `genkanoctl`, macOS | `/usr/local/var/genkano/serveur/genkano.db` | `/usr/local/var/genkano/copies` |
| Docker | `/data/genkano.db`, dans le volume `genkano_home` | `/data/backups` |
| Paquet Debian | `/var/lib/genkano/genkano.db` | `/var/lib/genkano/backups` |

Le réseau Zigbee installé par `genkanoctl` est dans `zigbee`, à côté de `serveur`.

### Restaurer sans l'interface

1. Arrêter Genkano.
2. Mettre de côté `genkano.db`, et avec lui `genkano.db-journal` s'il existe.
3. Copier la sauvegarde choisie sous le nom `genkano.db`, avec le même propriétaire que l'ancien fichier.
4. Relancer Genkano.

## Quand quelque chose ne va pas

L'écran « Journaux », réservé aux administrateurs, montre les mille derniers messages de Genkano et de ses extensions depuis son démarrage, ou ceux d'une seule extension. « Problèmes » ne garde que les avertissements et les erreurs, et « Copier ces messages » prend ce qui est affiché, pour le coller dans une demande d'aide. Les relire avant : ils peuvent nommer des appareils et des adresses de la maison.

Pour les messages d'avant le démarrage et les autres services, comme Zigbee2MQTT : `genkanoctl status`, puis `genkanoctl logs genkano` ou `genkanoctl logs genkano-zigbee`. Avec Docker : `docker compose logs`. Avec le paquet Debian : `journalctl -u genkano`.

| Ce qu'on voit | Que faire |
| --- | --- |
| « Zigbee2MQTT ne répond pas » | Voir `genkanoctl logs genkano-zigbee`. La clé est-elle branchée ? `genkanoctl coordinator` la choisit de nouveau |
| Un appareil Zigbee n'apparaît pas à l'ajout | Le retirer de son ancien réseau, puis garder son bouton appuyé près de la clé. Une clé ne sert qu'à un programme : arrêter ZHA ou l'autre Zigbee2MQTT s'il utilise la même. `genkanoctl logs genkano-zigbee` montre « joined » quand un appareil entre |
| Un appareil est muet | Vérifier son courant ou sa pile, et le rapprocher d'une prise Zigbee qui relaie le réseau |
| Une commande échoue | L'écran dit pourquoi. Genkano attend la confirmation de l'appareil, il ne suppose jamais qu'elle a réussi |
| Le navigateur refuse la page | L'adresse commence-t-elle par `https` ? Le port 8420 est-il ouvert dans le pare-feu ? L'installateur donne la commande |
| « Trop d'essais » | Attendre 30 secondes |
| « Hors de la maison, il faut la double authentification » alors qu'on est chez soi | Le serveur voit une adresse d'Internet, ou un relais placé devant lui en annonce une. Ouvrir Genkano par son adresse locale |
| L'accès à distance reste en échec | Le réseau doit laisser sortir le port 7844. Si le tunnel a été effacé chez Cloudflare, enregistrer de nouveau le domaine avec un jeton |
| Le téléphone qui donne les codes est perdu | Se connecter depuis la maison avec le mot de passe, puis « Changer de téléphone » dans « Comptes » |
| Une automatisation ne fait rien | « Ce qu'elle a fait » donne la raison. Une automatisation lancée 100 fois en 10 secondes est suspendue |
| « Les automatisations sont arrêtées » | Remettre leur extension en marche, dans « Extensions » |
| La mise à jour a échoué | L'ancienne version tourne toujours. L'écran « Mises à jour » en montre le détail. Sinon, voir `journalctl -u genkano-update` |
| « la sauvegarde … est illisible » | Le fichier est abîmé et n'a pas été modifié : [restaurer une copie](#restaurer-sans-linterface) |

Un mot de passe oublié se remplace en supprimant puis en recréant le compte, par un autre administrateur. S'il n'y en a pas d'autre, restaurer une copie ne suffit pas : elle contient le même mot de passe. Garder deux administrateurs évite ce cas.

## Sécurité

- Hors de la machine, la connexion est chiffrée. `--no-encryption` laisse passer les mots de passe en clair : à garder pour un serveur placé derrière un proxy qui chiffre.
- Cinq mots de passe faux imposent une attente. Une session inutilisée se ferme après 90 jours. Changer son mot de passe ferme les autres sessions.
- Hors de la maison, il faut aussi le code d'un téléphone. Chaque code faux allonge l'attente de ce compte, jusqu'à une journée. Le second facteur, le tunnel et le premier compte ne se règlent que depuis la maison.
- Si le serveur est dans un conteneur dont le réseau cache l'adresse des visiteurs, tous semblent venir de la maison. Le tunnel Cloudflare n'a pas ce défaut : il entre par une porte à part.
- Une copie, une extension et une mise à jour demandent un administrateur.
- Une extension est isolée : elle n'a ni fichiers ni réseau, sauf les serveurs acceptés par un administrateur. Sa signature prouve que deux versions viennent du même auteur, pas qu'il est honnête.
- Les archives téléchargées sont vérifiées par une empreinte publiée au même endroit, sur GitHub. Elles ne sont pas encore signées. Il en va de même pour les extensions du magasin.
- matterjs-server n'a pas de mot de passe : le garder sur la machine ou un réseau de confiance.
