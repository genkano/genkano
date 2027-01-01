# API de Genkano

L'interface utilise cette API, et rien d'autre. Toutes les adresses sont sous `/api/v1`. Ce numéro changera si une réponse ou une demande change d'une façon incompatible. Un champ peut s'ajouter à une réponse sans prévenir : ignorer ceux qu'on ne connaît pas.

- Les demandes et les réponses sont en JSON, sauf les programmes d'extensions et les copies, envoyés tels quels.
- Un refus est un texte en français, à montrer tel quel. `401` : se connecter. `403` : réservé à un administrateur. `404` : introuvable. `409` : l'état ne le permet pas. `422` : demande invalide. `429` : trop d'essais. `502`, `503` et `504` : un appareil, un réseau ou GitHub n'a pas répondu.
- Les températures sont en dixièmes de degré, les distances en centimètres, `at_ms` en millisecondes et `at_s` en secondes depuis 1970.
- `ui/src/lib/model.ts` décrit chaque type.

## Se connecter

La session est un cookie. La maison simulée n'en demande pas.

```sh
curl --insecure --cookie-jar cookies https://ADRESSE:8420/api/v1/session \
  --data '{"name": "Alice", "password": "…"}'
curl --insecure --cookie cookies https://ADRESSE:8420/api/v1/scenes
```

`--insecure` accepte le certificat de la maison sans le vérifier. Donner à un programme son propre compte, de membre si possible.

| Demande | Effet | Rôle |
| --- | --- | --- |
| `GET session` | `open`, `setup`, `signed_out`, ou `signed_in` avec le compte | tous |
| `POST session` | Se connecter : `{"name", "password"}`. Hors de la maison, ajouter `"code"`, les six chiffres du téléphone. Sans lui, la réponse est `428` | tous |
| `DELETE session` | Se déconnecter | tous |
| `POST setup` | Créer le premier compte, depuis la maison : `{"code", "name", "password"}` | tous |
| `PUT password` | Changer son mot de passe : `{"current", "new"}` | membre |
| `POST second-factor` | Préparer la double authentification : `{"password"}`. Rend `{"secret", "size", "path"}`, la clé et le tracé SVG de son code QR, valables 10 minutes | membre, depuis la maison |
| `PUT second-factor` | L'activer avec un premier code : `{"code"}` | membre, depuis la maison |
| `DELETE second-factor` | La désactiver : `{"password"}` | membre, depuis la maison |
| `GET accounts`, `POST accounts` | Lire les comptes, en ajouter un : `{"name", "password", "role"}`, avec `admin` ou `member` | administrateur |
| `DELETE accounts/{numéro}` | Supprimer un autre compte | administrateur |

Hors de la maison, seule une session ouverte avec un code est reconnue. Une demande vient de la maison si son adresse est privée ou, en IPv6, dans le même réseau que le serveur, et si aucun relais n'annonce un visiteur d'ailleurs (`X-Forwarded-For`, `Forwarded`, `CF-Connecting-IP`).

| Demande | Effet | Rôle |
| --- | --- | --- |
| `GET remote` | L'accès depuis Internet : `{"hostname", "status"}`, avec `stopped`, `preparing`, `connecting`, `online`, ou `failing` et `problem` | administrateur |
| `PUT remote` | Ouvrir la maison sous ce nom : `{"hostname", "token"}`, avec un jeton Cloudflare utilisé pour cette seule demande, qui peut prendre une minute | administrateur, depuis la maison |
| `DELETE remote` | Fermer cet accès | administrateur, depuis la maison |

## Suivre et commander la maison

`GET live` ouvre une connexion WebSocket. Le premier message, `snapshot`, contient toute la maison : plan, appareils, valeurs, présence des appareils et réseaux. Les suivants disent ce qui change :

| `type` | Contenu |
| --- | --- |
| `event` | Dans `event` : `state_changed`, `action_triggered`, `availability_changed` ou `command_updated`, avec l'appareil et `data` |
| `snapshot` | Toute la maison de nouveau, quand la liste des appareils ou le plan change, ou après un retard |
| `hidden` | Les appareils que les écrans ne montrent pas. Ils restent dans `home`, avec leurs valeurs |
| `concealed` | Les informations que les écrans ne montrent pas, par appareil : `{"salon.climat": ["battery"]}`. Leurs valeurs arrivent toujours |
| `cameras` | Les appareils à voir en direct |
| `controls` | Les réglages que les extensions décrivent, par appareil : `id`, `name`, `kind` (`switch`, `choice`, `number`, `button` ou `text`), `value`, et parfois `confirm`, ce qu'il faut accepter avant |
| `reading` | La nouvelle valeur d'un de ces réglages : `device`, `control` et `value` |
| `maps` | Les plans que les extensions dessinent, par appareil : `width` et `height` en centimètres, `zones` (`name`, `outline`, et parfois `control`, le réglage qui choisit la pièce) et `marks` |
| `marks` | Les nouveaux repères d'un de ces plans : `device` et `marks`, chacun avec `sign` (`device` ou `base`), `at` et parfois `heading`, en degrés depuis le haut |
| `network`, `matter`, `esphome`, `linked`, `offline` | L'état des réseaux et des programmes qui relient les appareils |
| `theme`, `cards`, `screens`, `automated` | L'apparence, les extensions, et si les automatisations sont exécutées |
| `phrases` | Un nombre qui change avec les traductions apportées par les extensions, à relire avec `GET phrases/{langue}` |
| `rejected` | Une commande refusée, avec sa raison |
| `alive` | Toutes les dix secondes. Son absence trahit une connexion coupée |

Une commande s'envoie sur la même connexion :

```json
{"device": "salon.plafonnier", "command": "set_brightness", "value": 40}
```

| Commande | Valeur |
| --- | --- |
| `set_power` | `true` ou `false` |
| `set_brightness`, `set_cover_position` | De 0 à 100 ; un volet ouvert est à 100 |
| `set_color_temperature` | En mireds |
| `set_color` | `{"hue": 240, "saturation": 100}`, de 0 à 359 degrés et de 0 à 100. La luminosité se règle à part |
| `set_target_temperature` | En dixièmes de degré, entre les limites de l'appareil |
| `set_heating_mode` | `off`, `auto` ou `heat` |
| `set_lock` | `true` verrouille |

Un réglage décrit par une extension se change avec son identifiant, sans `command`. Un nombre s'écrit sans virgule, d'après `decimals` : 15 vaut 1,5 avec une décimale. Un bouton n'a pas de valeur :

```json
{"device": "robot:1", "control": "suction", "value": "max"}
```

Son avancement revient dans `command_updated` : `requested`, `sent`, puis `confirmed` ou `failed` avec une raison.

`GET devices/{id}/live` ouvre une autre connexion WebSocket, qui met un navigateur en relation avec une caméra (WebRTC). Elle répond 404 pour un autre appareil.

| `type` | Sens | Contenu |
| --- | --- | --- |
| `ready` | Reçu | La caméra attend une offre. `ice_servers` est à donner à `RTCPeerConnection` |
| `offer` | Envoyé | `sdp`, la description du navigateur |
| `answer` | Reçu | `sdp`, celle de la caméra |
| `candidate` | Les deux | `candidate`, un chemin à essayer, comme `RTCIceCandidateInit` |
| `failed` | Reçu | La caméra ne se montrera pas, et pourquoi dans `reason` |

L'image ne passe pas par Genkano : après `answer`, elle continue même si cette connexion se ferme.

## Maison

| Demande | Effet | Rôle |
| --- | --- | --- |
| `PUT plan` | Remplacer le plan : `{"revision", "floors", "placements"}`. `revision` vient du dernier `snapshot`, et une autre valeur est refusée | administrateur |
| `PUT devices/hidden` | Masquer des appareils sur tous les écrans, ou les montrer de nouveau : `{"devices": ["salon.prise"], "hidden": true}`. Ils se commandent toujours | administrateur |
| `PUT devices/{id}/details` | Choisir toutes les informations à masquer d'un appareil : `{"hidden": ["battery", "action", "control:suction"]}`. Une capacité, `action` pour le dernier appui, ou `control:` et l'identifiant d'un réglage d'extension. La commande principale (`power`, `brightness`, `cover_position`, `target_temperature`, `lock`, `playing`, `volume`, `vacuum`) est refusée | administrateur |
| `PUT network` | Ouvrir ou fermer le réseau Zigbee : `{"open": true}` | administrateur |
| `PUT network/{adresse}`, `DELETE network/{adresse}` | Renommer (`{"name"}`) ou retirer un appareil Zigbee. `?force=true` retire un appareil qui ne répond plus | administrateur |
| `POST matter` | Ajouter un appareil Matter : `{"code"}` | administrateur |
| `PUT matter/{adresse}`, `DELETE matter/{adresse}` | Renommer ou retirer un appareil Matter | administrateur |
| `GET esphome/found` | Chercher pendant 3 secondes les appareils ESPHome du réseau : `[{"address", "name", "host", "port", "encrypted"}]` | administrateur |
| `POST esphome` | Ajouter un appareil ESPHome : `{"host", "port", "key"}`, les deux derniers facultatifs. Le même appareil ajouté de nouveau change d'adresse et de clé | administrateur |
| `DELETE esphome/{adresse}` | Retirer un appareil ESPHome et oublier sa clé | administrateur |
| `PUT esphome/{adresse}/links` | Choisir l'appareil qui répond à un nom demandé par un écran : `{"name": "light.salon", "device": "salon.plafonnier"}`, ou `null` pour aucun | administrateur |
| `GET extensions/{extension}/peers/found` | Chercher les appareils qu'une extension sait relier, pendant 4 secondes sur le réseau ou 10 par Bluetooth : `[{"name", "model", "host", "added"}]`. Répond 409 si aucun relais Bluetooth n'est ajouté | administrateur |
| `POST extensions/{extension}/peers` | Relier un de ces appareils : `{"host": "192.168.1.40", "name": "Télé du salon"}`, le nom facultatif. Pour un appareil Bluetooth, `host` est son adresse, comme `c0:ff:ee:00:11:22`. La réponse donne son adresse : `{"address", "name"}` | administrateur |
| `PUT extensions/{extension}/peers/{adresse}/code` | Donner le code affiché par l'appareil : `{"code": "4AB3F1"}`, ou `null` pour qu'il affiche un nouveau code, ou une nouvelle demande d'accord | administrateur |
| `DELETE extensions/{extension}/peers/{adresse}` | Oublier l'appareil | administrateur |
| `POST extensions/{extension}/account` | Commencer à relier le compte en ligne que demande une extension en marche. La réponse donne la page où se connecter, bonne 15 minutes : `{"way": "page", "url"}`. Pour un compte que l'extension relie elle-même (`own` dans la fiche), la demande porte ce que la personne a écrit : `{"fields": {"user_code": "…"}}`. La réponse est 204 si le compte est relié, ou un code QR à balayer : `{"way": "scan", "size", "path"}`, son côté en cases et le tracé SVG des noires. Inutile pour un compte à formulaire (`form` dans la fiche) | administrateur |
| `PUT extensions/{extension}/account` | Finir : `{"address"}`, l'adresse complète de la dernière page, ou `{"fields": {"email": "…"}}`, ce que demande le formulaire, ou `{"waiting": true}` après un code QR : la réponse est alors 202 tant que personne ne l'a balayé. Sans cette question pendant 2 minutes, la connexion s'arrête. L'extension redémarre avec le compte | administrateur |
| `DELETE extensions/{extension}/account/linking` | Renoncer à la connexion commencée. Le compte d'avant reste | administrateur |
| `DELETE extensions/{extension}/account` | Oublier le compte | administrateur |
| `GET history?device=…&capability=…&period=…` | Une courbe de `temperature`, `humidity` ou `consumption`, sur `day`, `week` ou `month` | membre |
| `GET place`, `PUT place` | Le lieu : `{"latitude": 48.86, "longitude": 2.35, "time_zone": "Europe/Paris"}` | lire : membre, changer : administrateur |
| `GET presence`, `PUT presence` | Sa propre présence : `{"home": false}` | membre |
| `PUT theme` | L'apparence : `{"hue", "vividness", "light", "corners"}` | administrateur |

Une pièce du plan a une place, `area` (`x`, `y`, `width` et `length`, en centimètres). Si elle n'est pas un rectangle, `outline` donne ses coins dans l'ordre des murs, de 3 à 32 : `[{"x": 0, "y": 0}, …]`. `area` est alors le plus petit rectangle qui les contient. Les murs ne se croisent pas, et deux pièces ne se chevauchent jamais.

## Automatisations, scènes et tableaux

| Demande | Effet | Rôle |
| --- | --- | --- |
| `GET automations`, `GET scenes` | Tout lire | membre |
| `POST automations`, `POST scenes` | Ajouter. La réponse donne le numéro : `{"id": 3}` | administrateur |
| `PUT` et `DELETE` sur `automations/{numéro}` ou `scenes/{numéro}` | Remplacer ou effacer | administrateur |
| `GET automations/{numéro}/traces` | Ce qu'elle a fait ou non, et pourquoi, du plus récent au plus ancien | membre |
| `POST automations/trial` | Jouer une automatisation sans rien envoyer : `{"automation": {…}, "trigger": 0, "time": "22:30", "forced": false}`. La réponse est une trace | administrateur |
| `POST scenes/{numéro}/run` | Appliquer la scène | membre |
| `GET boards`, `POST boards`, `PUT boards/{numéro}`, `DELETE boards/{numéro}` | Ses tableaux et ceux de la maison : `{"name", "shared", "cards"}` | membre, administrateur si `shared` |

Une scène : `{"name": "Film", "commands": [{"device": "salon.plafonnier", "command": "set_brightness", "value": 20}]}`. Une automatisation, sur la maison simulée :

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

`crates/automation/src/definition.rs` décrit tous les champs.

## Extensions

`{id}` est l'identifiant écrit dans la fiche de l'extension.

| Demande | Effet |
| --- | --- |
| `GET extensions` | Liste les extensions et leur état. `withdrawn` vaut `true` si le magasin a retiré cette version, qui ne démarre plus. `status` vaut `outdated` si elle est faite pour une autre version de Genkano |
| `POST extensions` | Installe ou met à jour le programme envoyé, sans le démarrer s'il demande une nouvelle permission |
| `PUT extensions/{id}` | Accepte ses permissions et la démarre ou l'arrête : `{"permissions": …, "devices": "all", "enabled": true}` |
| `DELETE extensions/{id}` | La retire. Une extension livrée, mise à jour depuis le magasin, revient à la version de Genkano |
| `GET store` | Ce que propose le magasin, comparé à ce qui est installé, ou `null` avant sa première lecture. `newer` vaut `true` si l'offre remplace la version en place : plus récente, ou la seule qui démarre. `badge` vaut `official`, `verified`, `checked`, `unknown` ou `null` |
| `GET store/published` | Relit le magasin, puis répond comme `GET store` |
| `POST store/{id}` | Installe ou met à jour cette extension depuis le magasin, sans corps. Même réponse que `POST extensions` |
| `POST extensions/{id}/cards/{carte}/{bouton}` | Appuie sur le bouton d'une de ses cartes, ouvert aux membres |
| `GET extensions/{id}/screens/{écran}` | Demande un de ses écrans, avec `zone` pour l'heure de la personne et les réglages de l'écran, ouvert aux membres |
| `GET phrases/{langue}` | Les textes que les extensions installées traduisent dans cette langue, comme `en` : chaque phrase d'origine, puis sa traduction. Ouvert aux membres |

Lire et changer les extensions demande un administrateur. Leurs cartes, leurs écrans et leurs textes sont ouverts aux membres.

## Sauvegardes et mises à jour

Réservé aux administrateurs. La maison simulée n'a pas de sauvegarde.

| Demande | Effet |
| --- | --- |
| `GET backups`, `POST backups` | Lire les copies, en faire une |
| `POST backups/import` | Ajouter une copie : le corps est le fichier |
| `GET backups/{id}`, `DELETE backups/{id}` | Télécharger ou effacer une copie |
| `POST backups/{id}/restore` | Restaurer. Le serveur redémarre et les sessions se ferment |
| `GET logs` | Les messages de Genkano et de ses extensions depuis son démarrage : mille au plus, du plus ancien au plus récent. Avec `since`, en millisecondes, seulement à partir du premier message de ce moment |
| `GET updates` | La version en place, celle d'avant, la dernière publiée et l'avancement |
| `GET updates/published` | Demander à GitHub la dernière version |
| `POST updates` | `{"wanted": "update"}` ou `{"wanted": "rollback"}`. Suivre ensuite `GET updates` |
| `GET updates/log` | Ce que raconte l'installateur pendant la dernière demande faite ici, même après le redémarrage : cinq cents lignes au plus, comme celles de `GET logs`. Vide tant qu'une demande attend d'être prise |
