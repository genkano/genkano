# Utiliser Genkano

## Premier démarrage

1. Ouvrir l'adresse affichée par l'installation, par exemple `https://192.168.1.20:8420`.
2. Le navigateur prévient que le certificat est inconnu : il a été créé par la maison, pour elle seule. Comparer son empreinte avec celle affichée par l'installation, puis continuer.
3. Saisir le code du premier compte. `genkanoctl code` le redonne ; avec Docker, `docker compose logs genkano`.
4. Choisir un nom et un mot de passe d'au moins 8 caractères. Ce compte est administrateur.

Un administrateur dessine le plan, ajoute les appareils et gère les comptes. Un membre pilote la maison, lance les scènes et compose ses propres tableaux. « Comptes » permet d'ajouter une personne et de changer son propre mot de passe.

La maison simulée montre tout cela sans compte et sans rien commander de réel.

## Ajouter des appareils

Dans « Appareils » :

- **Zigbee** : « Ajouter un appareil » ouvre le réseau pendant 4 minutes. Mettre l'appareil en mode d'association, souvent en gardant son bouton appuyé. Il apparaît dès qu'il entre, puis se renomme. Un appareil déjà associé ailleurs, à Home Assistant par exemple, ne se montre pas : le retirer d'abord là-bas.
- **Matter** : saisir le code de l'appareil, 11 ou 21 chiffres à côté du logo Matter, ou un texte qui commence par `MT:`. Garder l'appareil allumé, cela peut prendre 3 minutes. Un aspirateur robot qui accepte Matter passe par ici. Voir plus bas.
- **ESPHome** : chercher l'appareil sur le réseau ou écrire son adresse, comme `192.168.1.40` ou `ecran-salon.local`, puis sa clé de chiffrement s'il en a une. Elle est dans son fichier ESPHome, sous `api`, puis `encryption`. Lampes, prises, volets, chauffages, serrures et capteurs sont reconnus. Son nom se change dans ce fichier, pas ici.
- **Google Cast**, **Android TV**, **Samsung TV** et **Apple TV** : installer d'abord leur extension depuis le magasin. Voir plus bas.
- **Tuya** (Smart Life) : installer d'abord son extension depuis le magasin, puis relier le compte. Voir plus bas.
- **eufy** : installer d'abord son extension depuis le magasin, puis relier le compte. Voir plus bas.
- **Hilo** : installer d'abord son extension depuis le magasin, puis relier le compte. Voir plus bas.
- **Wyze** : installer d'abord son extension depuis le magasin, puis relier le compte. Voir plus bas.
- **Jura** : installer d'abord son extension depuis le magasin, et poser un relais Bluetooth près de la machine à café. Voir plus bas.

Cet écran signale aussi un appareil muet, une pile faible ou une liaison fragile.

### Choisir les appareils affichés

Un compte en ligne apporte parfois des appareils dont on ne se sert pas. « Choisir les appareils affichés », en haut de « Appareils », donne un interrupteur à chacun, pièce par pièce, et « Tout masquer » s'occupe d'une pièce entière. Le choix vaut pour toute la maison, et seul un administrateur le change.

Un appareil masqué n'est plus sur l'accueil, dans sa pièce, sur le plan ni sur la tablette murale, et « Tout éteindre » n'y touche pas. Il reste relié :

- Les automatisations et les scènes s'en servent toujours, et l'éditeur le propose encore.
- Un détecteur de fumée, de monoxyde de carbone ou de fuite donne toujours l'alerte.
- Les écrans Énergie et Historique le comptent toujours.
- La carte d'un tableau qui le montre déjà reste en place.
- S'il est relié un par un, « Appareils » le garde dans sa liste, avec la mention « Masqué », pour suivre sa pile ou le retirer.

Pour un appareil qui dit beaucoup de choses, « Informations » donne aussi un interrupteur à chacune : température, humidité, pile, clarté, consommation, couleur, dernier appui ou réglage d'une extension. Une information masquée quitte ses cartes, sa pièce et les courbes de la pièce, avec le réglage qui va avec. Sa commande principale, comme l'interrupteur d'une lampe ou la consigne d'un chauffage, reste toujours. Les automatisations lisent encore l'information, une pile faible est toujours signalée dans « Appareils », et une courbe déjà posée sur un tableau y reste.

### Un écran ESPHome qui commande la maison

Un écran ou un bouton ESPHome fait pour Home Assistant marche aussi ici, sans changer son programme, s'il passe par l'API d'ESPHome (`homeassistant.action`, `platform: homeassistant`). Il demande des noms, comme `light.salon` ou `switch.bureau`. Genkano les montre sous l'appareil, dans « Appareils » : choisir pour chacun la lampe ou la prise à montrer et à commander.

- Tant que rien n'est choisi, l'écran ne voit et ne commande rien.
- Un nom peut n'apparaître qu'au premier appui sur son bouton.
- Un écran peut montrer une serrure, jamais l'ouvrir.
- Un écran programmé pour MQTT, ou sans ESPHome, ne passe pas par ici.

### Aspirateurs robots

Un aspirateur robot qui accepte Matter se lance, se met en pause et rentre à sa base depuis Genkano, sans compte en ligne. Il sert aussi dans les automatisations, par exemple pour nettoyer quand tout le monde est parti.

1. Mettre à jour l'aspirateur dans l'application de sa marque, puis l'y relier au Wi-Fi de la maison.
2. Dans cette application, ouvrir les réglages de l'aspirateur, chercher « Matter » et demander un code d'association. Il ne sert que quelques minutes. Sans ce menu, l'aspirateur n'accepte pas Matter, même si sa fiche technique en parle.
3. Dans Genkano, « Appareils », ajouter un appareil Matter et saisir ce code.

L'aspirateur reste dans l'application de sa marque, qui garde la carte, les pièces et la puissance d'aspiration. Genkano ne les règle pas encore.

Une extension peut ajouter à ses appareils des réglages que Genkano ne connaît pas, comme une puissance d'aspiration. Ils sont sur la fiche de l'appareil, dans sa pièce, ou sous « Réglages » tant qu'il n'a pas de place sur le plan. S'ils sont nombreux, « Tous les réglages » les ouvre dans une fenêtre à onglets. Les automatisations ne s'en servent pas encore.

### Téléviseurs et enceintes

Quatre extensions du magasin parlent aux appareils directement, sur le réseau de la maison, sans compte en ligne :

- **Android TV**, pour les téléviseurs et boîtiers Android TV ou Google TV : allumer, éteindre, régler le volume. Sa carte ajoute Accueil, Retour et Lecture ou pause.
- **Google Cast**, pour les Chromecast, les téléviseurs et les enceintes Google : régler le volume, mettre en pause et reprendre. Sa carte montre le titre en cours, et passe au suivant si l'application le permet.
- **Samsung TV**, pour les téléviseurs Samsung à partir de 2018 : allumer, éteindre, régler le volume. Sa carte ajoute Accueil, Retour et Source.
- **Apple TV**, pour une Apple TV HD ou 4K : la réveiller, la mettre en veille, lancer la lecture, la mettre en pause, et régler le volume quand elle le permet. Sa carte ajoute Accueil, Retour et Lecture ou pause.

Une fois l'extension acceptée, « Appareils » propose d'en ajouter un : allumer l'appareil, le chercher sur le réseau ou écrire son adresse. Un Android TV ou une Apple TV affiche alors un code, à recopier dans Genkano. S'il a disparu, « Afficher un nouveau code » en demande un autre. Un téléviseur Samsung demande un accord sur son écran : choisir Autoriser avec sa télécommande, dans la minute. « Redemander l'accord » montre la demande de nouveau.

- Réserver l'adresse de l'appareil dans la box : s'il en change, il faut l'ajouter de nouveau.
- Genkano ne peut pas allumer un téléviseur qui coupe son réseau en veille. Sur certains, un réglage le garde joignable. Genkano réveille un téléviseur Samsung par le réseau, si son réglage « Power On with Mobile » (réseau, réglages experts) est actif.
- Si un téléviseur Samsung ne montre aucune demande, regarder dans son gestionnaire de connexion des appareils (« Device Connection Manager ») que Genkano n'y est pas refusé.
- Le volume d'un téléviseur Samsung est celui de ses haut-parleurs : une barre de son branchée dessus peut ne pas le suivre.
- Un téléviseur Samsung débranché est montré éteint, car rien ne le distingue d'un téléviseur en veille profonde.
- Si l'Apple TV refuse l'association, ouvrir ses Réglages, puis AirPlay et HomeKit, et permettre l'accès à toute personne sur le même réseau.
- L'Apple TV ne règle le volume que si elle joue le son elle-même, sur un HomePod par exemple. Sinon, c'est celui du téléviseur qui compte.
- L'Apple TV dit ce qu'elle peut faire, pas ce qu'elle fait : avec certaines applications, Genkano ne voit pas une pause faite avec sa télécommande.
- Le volume d'un Android TV se règle par appuis successifs, comme avec sa télécommande.
- Un groupe d'enceintes Google ne se relie pas, chaque enceinte si.
- Depuis un conteneur Docker, la recherche ne trouve rien : écrire l'adresse.

### Tuya et Smart Life

L'extension **Tuya** du magasin apporte les prises, multiprises, ampoules, volets, thermostats et détecteurs d'un compte Smart Life ou Tuya Smart, toutes marques confondues. Tout passe par les serveurs de Tuya : sans Internet, ces appareils ne répondent plus.

Pour la relier, dans « Extensions », depuis un autre écran que le téléphone qui a l'application :

1. Accepter l'extension, puis « Relier ton compte Tuya ».
2. Recopier le code d'utilisateur que montre l'application : Moi, la roue en haut à droite, Compte et sécurité, puis Code d'utilisateur.
3. Balayer le code QR avec le lecteur de l'application, et accepter. La demande peut nommer Home Assistant.

À savoir :

- Tuya ne publie pas de connexion pour Genkano. L'extension utilise celle prévue pour Home Assistant : Tuya peut la changer ou la fermer sans prévenir.
- Une multiprise donne un appareil par prise, et un ventilateur avec lumière en donne deux.
- Les serrures, les portes de garage, les caméras, les sirènes et les aspirateurs ne se commandent pas d'ici.
- La carte « Liaison avec Tuya », dans « Extensions », dit combien d'appareils sont reçus, ce qui bloque, et ceux qui ne sont pas encore pris en charge.

### eufy

L'extension **eufy** du magasin apporte l'aspirateur robot X10 Pro Omni d'un compte eufy : ce qu'il fait, sa batterie, nettoyer, mettre en pause et renvoyer à la base. Tout passe par les serveurs d'eufy : sans Internet, il ne répond plus.

Pour la relier, dans « Extensions » : accepter l'extension, puis écrire le courriel et le mot de passe du compte de l'application eufy Clean. Le mot de passe sert une fois et n'est pas gardé. Un compte ouvert avec Google ou Apple n'a pas de mot de passe et ne se relie pas ainsi.

L'aspirateur apparaît dans « Appareils », avec ses boutons, et dans sa pièce une fois placé sur le plan.

Dans ses réglages, choisir des pièces puis appuyer sur « Nettoyer les pièces choisies ». Ce sont celles de la carte de l'application, et le choix s'efface quand le nettoyage commence. « Pièce actuelle » dit où l'aspirateur se trouve, après sa première sortie. « Eau propre » dit ce qui reste dans le réservoir de la base. « Eau sale » n'apparaît que si la base la mesure.

Le plan de la maison montre ces pièces, l'aspirateur et sa base. Toucher une pièce la choisit, comme dans les réglages. Il apparaît dans la fiche de l'aspirateur, et sous « Voir le plan » dans « Appareils », dès qu'eufy envoie la carte. C'est la carte de l'aspirateur : elle ne change pas le plan dessiné dans Genkano.

À savoir :

- eufy ne publie pas de connexion pour les maisons connectées. L'extension parle comme son application : eufy peut la changer ou la fermer sans prévenir, et le compte sera peut-être à relier de temps en temps.
- La carte « Liaison avec eufy », dans « Extensions », dit si l'aspirateur répond, et ce qui bloque.
- D'autres aspirateurs récents d'eufy parlent la même langue et apparaissent aussi, sans avoir été essayés. Les plus anciens ne sont pas pris en charge.
- La serpillière, la puissance et le découpage des pièces restent dans l'application.
- La carte « Liaison avec eufy », dans « Extensions », dit ce qui bloque.

### Hilo

L'extension **Hilo** du magasin apporte les thermostats, lumières, gradateurs, prises, chauffe-eau et bornes d'un compte Hilo. Tout passe par les serveurs de Hilo : sans Internet, ces appareils ne répondent plus.

Pour relier le compte, dans « Extensions » :

1. Accepter l'extension, puis « Relier ton compte Hilo ».
2. « Ouvrir la page de connexion Hilo », et s'y connecter comme dans l'application.
3. La connexion finit sur une page de `my.home-assistant.io`, le seul retour que Hilo permet. Ne rien y choisir : copier toute son adresse, et la coller dans Genkano.

Genkano garde l'accès au compte, jamais le mot de passe. L'extension elle-même ne voit pas cet accès.

- Hilo ne publie pas d'interface pour les autres logiciels. L'extension utilise celle de l'application, avec l'identifiant prévu pour Home Assistant : Hilo peut la changer ou la fermer sans prévenir.
- Seul le premier logement du compte est suivi.
- Un thermostat se règle par demi-degré. Un thermostat central ne se règle pas pendant qu'il climatise.
- Les défis, les scènes et la passerelle Hilo ne sont pas montrés.
- La fiche de l'extension dit combien d'appareils elle apporte, combien chauffent et ce qu'ils consomment ensemble. « Voir les appareils » montre chacun en carte : température, chauffe ou repos, et réglage de la température voulue.
- La carte « Liaison avec Hilo », dans « Extensions », dit combien d'appareils sont reçus, ou ce qui bloque.
- Les appareils reçus sont dans « Appareils », et sous le plan tant qu'ils n'y ont pas de place.
- « Oublier le compte Hilo » l'efface d'ici, sans rien changer chez Hilo.

### Wyze

L'extension **Wyze** du magasin montre les caméras d'un compte Wyze en direct et commande ses prises, d'intérieur ou d'extérieur. Une prise extérieure en contient deux, et chacune se commande à part. Tout passe d'abord par les serveurs de Wyze : sans Internet, ces appareils ne répondent plus.

Pour relier le compte, dans « Extensions » :

1. Accepter l'extension, puis « Relier ton compte Wyze ».
2. « Obtenir une clé chez Wyze » ouvre la page de Wyze. S'y connecter avec le compte de l'application, créer une clé, et copier son numéro (Key ID) et la clé (API Key). Une clé vaut un an.
3. Écrire dans Genkano le courriel et le mot de passe du compte, le numéro et la clé, puis « Relier le compte ».

Genkano envoie le tout à Wyze une seule fois, et ne garde ni le mot de passe ni la clé, seulement l'accès que Wyze donne en retour. L'extension elle-même ne voit pas cet accès.

« Voir en direct » est sur la carte de la caméra dans « Appareils », dans sa pièce une fois qu'elle est placée sur le plan, et sur un tableau où elle est ajoutée en grand. L'image va de la caméra à l'écran qui la regarde, sans passer par Genkano, qui n'enregistre rien. Elle s'arrête dès que la page n'est plus visible, pour ménager une caméra sur piles.

- Wyze donne une clé, mais ne décrit pas le reste. L'extension utilise l'interface de son application et de sa page web : Wyze peut la changer ou la fermer sans prévenir.
- Une caméra se montre si elle se montre aussi en direct sur la page web de Wyze. Wyze y montre une seule caméra par mois sans abonnement.
- Un changement fait dans l'application Wyze se voit en une minute environ.
- Une caméra ne s'allume pas et ne s'éteint pas d'ici. Ses enregistrements, ses alertes de mouvement et les autres appareils Wyze ne sont pas montrés.
- Une caméra sur piles, comme la Battery Cam Pro, dort entre deux visites. « Voir en direct » la réveille, même éteinte dans l'application Wyze, et son image prend parfois une trentaine de secondes.
- La clé d'API remplace le code que Wyze demande à la connexion. Si Wyze en demande un quand même, Genkano le dit et ne relie pas le compte.
- La carte « Liaison avec Wyze », dans « Extensions », dit combien d'appareils sont reçus, ou ce qui bloque.
- « Oublier le compte Wyze » l'efface d'ici, sans rien changer chez Wyze.

### Appareils Bluetooth

Genkano joint un appareil Bluetooth par un relais : un ESP32 programmé avec ESPHome, posé à quelques mètres de lui. [Un fichier tout prêt](relais-bluetooth.yaml) convient à un ESP32-S3 ordinaire, et explique comment l'installer. Un relais Bluetooth ESPHome déjà en place pour Home Assistant convient aussi, s'il accepte les connexions (`active: true`).

Ajouter d'abord le relais, comme tout appareil ESPHome, puis l'appareil avec « Chercher par Bluetooth ». Un appareil Bluetooth n'accepte souvent qu'une connexion : fermer son application sur les téléphones.

### Machines à café Jura

L'extension **Jura** du magasin commande une machine à café par son adaptateur Bluetooth (Smart Connect), sans compte ni Internet. Elle est faite pour la Z8, et n'a encore été essayée qu'avec une machine simulée.

« Tous les réglages » ouvre une fenêtre à cinq onglets :

- **Cafés** : choisir une boisson, régler sa force, son eau, son lait, sa mousse et sa température, puis la préparer.
- **Mes recettes** : enregistrer plusieurs cafés sous un nom, dans l'ordre. « Kim » peut être un Flat White, puis un ristretto. Les quatre premières recettes se lancent aussi d'un appui depuis la fiche de la machine.
- **File** : ce qui coule et ce qui attend. Avant chaque café suivant, la file attend « La tasse est en place », sauf si la recette va tout entière dans la même tasse.
- **Entretien** : ce que la machine demande, et quand le filtre, le nettoyage et le détartrage seront à faire. La date vient du rythme des derniers jours : il en faut au moins deux. Un entretien se lance sur l'écran de la machine.
- **Statistiques** : les boissons préparées, en tout, aujourd'hui et par sorte.

Mettre une tasse avant de lancer un café à distance : Genkano ne la voit pas. Tant que l'extension est en marche, l'application J.O.E. ne peut sans doute pas se connecter à la machine. Une machine protégée par un code n'est pas encore prise en charge.

## Dessiner le plan

« Dessiner le plan » contient les étages, les pièces et la place de chaque appareil. On glisse une pièce, on change sa taille, sa forme et son nom. Passer ensuite à « Appareils » pour les poser dans leur pièce. Rien ne change pour la maison avant « Enregistrer ».

Une pièce n'est pas forcément un rectangle. Une fois choisie, elle montre ses coins et la longueur de ses murs :

- « En L », « En T » et « Coin coupé » donnent une forme de départ, et « Retourner » la met dans l'autre sens.
- Tirer un mur le déplace, tirer un coin met les murs en biais. Un mur s'arrête contre la pièce voisine.
- « Ajouter un coin » partage un mur en deux. Tirer ensuite une des moitiés fait un décrochement, et un rectangle devient un L.
- Le panneau donne à chaque mur sa longueur exacte. Ce qui est au bout du mur se décale avec lui : on peut recopier ses mesures mur par mur.
- Au clavier, les flèches déplacent le coin ou le mur choisi, et Supprimer retire un coin.

« Mesures sur cet écran » choisit entre les mètres et les pieds et pouces. Le plan reste le même pour toute la maison : chaque écran le lit dans son unité, au centimètre ou au pouce près.

L'accueil montre alors le plan : une pièce allumée prend la couleur de la lumière. Toucher la pièce l'ouvre, toucher sa lampe l'allume ou l'éteint.

## Tableaux de bord

« Nouveau tableau », sur l'accueil, crée une page de cartes : appareil, pièce, scène, courbe, étage ou carte d'une extension. Un tableau reste privé, même pour un administrateur, sauf si un administrateur le montre à toute la maison.

## Automatisations et scènes

Une automatisation se lit comme une phrase, et chaque mot se touche pour le changer :

- **Quand** : une valeur, un bouton, un appareil muet, une heure, le soleil ou la présence.
- **Seulement si** : des conditions, facultatives.
- **Alors** : des commandes, des scènes, des attentes et des choix.

« Essayer sans rien envoyer » raconte ce qui se passerait. « Ce qu'elle a fait » explique ensuite pourquoi elle a agi ou non : les 20 derniers lancements et les 20 derniers refus, jusqu'au prochain arrêt du serveur.

Une scène applique plusieurs réglages d'un seul geste. Elle peut copier l'état actuel d'une pièce.

Ce qu'il faut savoir :

- Le soleil demande le lieu de la maison, à indiquer dans le même écran. Sans lui, les horaires suivent l'heure de la machine.
- Personne ne détecte les départs : chacun annonce le sien avec « Je suis à la maison ».
- Un horaire manqué pendant un arrêt est perdu.
- Une attente survit à un redémarrage ou à une coupure de courant. Elle continue une fois les appareils revenus, et s'abandonne au-delà de 24 heures.

## Énergie et historique

L'écran Énergie additionne la puissance que donnent les prises et les appareils, par heure, jour, mois et année, et la compare à la durée d'avant. Une coupure n'est pas devinée : elle ne compte pas. Un compteur général s'ajouterait à ses propres appareils, car rien ne le distingue encore.

L'écran Historique compare jusqu'à six courbes de température, d'humidité ou de consommation. Les détails sont gardés 31 jours, puis une valeur par heure pendant 2 ans.

## Apparence et langue

« Apparence » change le thème de toute la maison : la teinte des fonds, son intensité, la couleur des pièces allumées et la forme des coins. Un administrateur essaie sur son écran, puis enregistre pour tous. Le choix du jour ou de la nuit, et celui de la langue, appartiennent à chaque écran.

L'interface parle français et anglais. Les noms donnés aux pièces, aux appareils et aux scènes ne sont jamais traduits.

## Tablette murale

« Tablette murale », dans « Apparence », ne concerne que l'écran où on l'active : un accueil sans menu avec l'heure, le plan ou un tableau, et les scènes. Sans geste, l'écran passe au noir et ne montre que l'heure, qui se déplace pour ne pas le marquer. Le premier appui le réveille sans rien commander. Une alarme de fumée, de gaz ou d'eau le réveille aussi.

Chacun peut toucher cette tablette : la connecter avec un compte de membre. L'écran ne reste allumé que si la connexion est chiffrée et que le navigateur le permet.

## Téléphone

Si le navigateur accepte le certificat du serveur, Genkano s'ajoute à l'écran d'accueil comme une application. Hors de la maison, passer par [l'accès à distance](#accès-à-distance) ou par un VPN vers son réseau : ne pas ouvrir le port 8420 sur Internet.

## Double authentification

Dans « Comptes », chacun peut relier son téléphone : une application d'authentification lit le code QR, puis donne six chiffres qui changent toutes les trente secondes. À la maison, le mot de passe suffit toujours. Hors de la maison, il faut les deux, et un compte sans double authentification ne s'ouvre pas.

Elle s'active, change de téléphone et se désactive depuis le réseau de la maison seulement. Il n'y a donc pas de code de secours à ranger : si le téléphone est perdu, revenir à la maison suffit.

## Accès à distance

Un administrateur ouvre la maison à Internet sous son propre nom, comme `maison.example.com`, par un tunnel Cloudflare. Aucun port ne s'ouvre dans la box. Il faut un domaine dans un compte Cloudflare, même gratuit.

1. Activer la double authentification dans « Comptes ».
2. Chez Cloudflare, créer un [jeton personnalisé](https://dash.cloudflare.com/profile/api-tokens) avec trois droits : Compte, Cloudflare Tunnel, Modifier ; Zone, DNS, Modifier ; Zone, Zone, Lire.
3. Dans « Accès à distance », écrire le nom voulu, un seul niveau sous le domaine, et coller le jeton.

Genkano crée le tunnel et le nom, puis télécharge le programme de Cloudflare, `cloudflared`, et vérifie son empreinte. Le jeton sert une fois et n'est pas gardé : on peut l'effacer chez Cloudflare. Un nom qui mène déjà ailleurs n'est jamais remplacé. Sur macOS, installer d'abord `cloudflared` avec Homebrew.

- Cloudflare chiffre la connexion, mais peut voir ce qui y passe, mots de passe compris. Un VPN évite cela.
- « Fermer l'accès à distance » arrête tout de suite le tunnel. Le tunnel et le nom restent chez Cloudflare, où on peut les effacer.
- La maison continue de marcher sans Internet, depuis son réseau.

## Extensions

Un administrateur ouvre le magasin depuis « Extensions », installe une extension, lit ce qu'elle demande, puis choisit ses appareils. Il peut aussi en installer une depuis un fichier. Elle ne voit et ne commande rien d'autre. Zigbee, Matter, ESPHome, les automatisations, l'énergie, l'historique et Cloudflare Tunnel sont des extensions livrées : on peut les arrêter, pas les retirer.

Le magasin se cherche par mots, sans tenir compte des accents : « télé », « chauffage », « zigbee ». « À installer » montre seulement ce qui manque à la maison, « Installées » ce qui est déjà en place. Toucher une extension ouvre sa description entière et tout ce qu'elle demande, avant de l'installer.

Chaque extension du magasin dit ce qui a été vérifié : « Officielle » si l'équipe de Genkano la maintient, « Vérifiée » si deux personnes ont relu cette version, « Contrôlée » si seuls des tests automatiques l'ont examinée. Si le magasin retire une version dangereuse, la maison l'arrête dans la journée et l'écran « Extensions » le dit. Une extension livrée revient alors à la version de Genkano.

Quand le magasin a une nouvelle version, le menu porte une pastille et l'extension montre « Mettre à jour ». S'il y en a plusieurs, « Tout mettre à jour » les fait une par une, depuis le magasin ou l'écran « Extensions » ; celle qui échoue n'arrête pas les suivantes. Pendant ce temps, « Détail de l'installation » montre ce qui se passe : téléchargement, vérification, préparation, démarrage. Une mise à jour garde l'accord donné ; si elle demande une permission de plus, elle attend un nouvel accord. Une extension livrée se met à jour de la même façon, sans attendre une nouvelle version de Genkano, et « Revenir à la version livrée » annule ce changement.

[Écrire une extension](../extensions/README.md) explique comment en créer une.
