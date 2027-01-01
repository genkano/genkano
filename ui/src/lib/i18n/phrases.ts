import { brought } from './brought.svelte';
import { language } from './index';
import { table, translate } from './table';
import type { Translations } from '../model';

/**
 * Ce que le serveur et les extensions livrées écrivent, en français, avec l'anglais.
 * `server.test.ts` relit les sources du serveur : un nouveau message s'ajoute ici.
 * Une partie entre accolades peut elle-même être une phrase connue. Une nouvelle extension
 * du magasin apporte plutôt ses phrases, dans `translations` de sa fiche.
 */
const PHRASES: Record<string, string> = {
	// Mises à jour
	"Genkano n'a pas pu joindre GitHub. Vérifie sa connexion à Internet.":
		'Genkano could not reach GitHub. Check its Internet connection.',
	"Aucune version publiée n'a été trouvée.": 'No published version was found.',
	'Cette installation se met à jour depuis sa machine.':
		'This installation is updated from its machine.',
	'Une mise à jour est déjà en cours.': 'An update is already in progress.',
	"Aucune version précédente n'est gardée.": 'No previous version is kept.',
	"La demande n'a pas pu être écrite : {error}.": 'The request could not be written: {error}.',

	// Comptes et droits
	'Nom ou mot de passe incorrect.': 'Wrong name or password.',
	"Code incorrect. Il s'affiche dans la fenêtre où Genkano a été lancé.":
		'Wrong code. It is shown in the window where Genkano was started.',
	"Trop d'essais. Attends 30 secondes.": 'Too many attempts. Wait 30 seconds.',
	"Écris aussi le code de ton application d'authentification.":
		'Also enter the code from your authenticator app.',
	'Hors de la maison, il faut la double authentification. Active-la dans « Comptes » depuis le réseau de la maison.':
		'Away from home, two-factor authentication is required. Turn it on in “Accounts” from the home network.',
	'Code incorrect, ou déjà utilisé. Attends le suivant.':
		'Wrong code, or already used. Wait for the next one.',
	'Trop de codes faux pour ce compte. Connecte-toi depuis la maison, ou réessaie plus tard.':
		'Too many wrong codes for this account. Sign in from home, or try again later.',
	'Cette demande a expiré. Recommence.': 'This request has expired. Start again.',
	'Cela se change seulement depuis le réseau de la maison.':
		'This can only be changed from the home network.',
	"Le code QR n'a pas pu être dessiné.": 'The QR code could not be drawn.',
	'Le premier compte existe déjà. Connecte-toi.': 'The first account already exists. Sign in.',
	'Le nom doit avoir de 1 à 50 caractères.': 'The name must have 1 to 50 characters.',
	'Le mot de passe doit avoir au moins 8 caractères.':
		'The password must have at least 8 characters.',
	'Ce nom est déjà pris.': 'This name is already taken.',
	'Tu ne peux pas supprimer ton propre compte.': 'You cannot delete your own account.',
	"Le serveur n'a pas pu enregistrer la demande.": 'The server could not save the request.',
	"Le serveur n'a pas pu vérifier le mot de passe.": 'The server could not check the password.',
	'Seul un administrateur peut faire cela.': 'Only an administrator can do that.',
	'Connecte-toi pour continuer.': 'Sign in to continue.',
	"La maison simulée n'a pas de sauvegarde.": 'The simulated home has no backups.',
	"La maison simulée n'a pas de compte.": 'The simulated home has no accounts.',
	'Demande refusée : {error}.': 'Request refused: {error}.',
	'{error} at line {line} column {column}': '{error} at line {line} column {column}',
	'commande illisible : {error}': 'unreadable command: {error}',
	'Cette page ne peut pas piloter la maison.': 'This page cannot control the home.',

	// Accès à distance
	"La maison simulée n'a pas d'accès depuis Internet.":
		'The simulated home has no access from the Internet.',
	'Écris un nom de domaine complet, comme maison.example.com.':
		'Write a full domain name, like home.example.com.',
	"Cloudflare refuse ce jeton. Vérifie qu'il est complet et qu'il a les trois droits demandés sur ce domaine.":
		'Cloudflare refuses this token. Check that it is complete and has the three permissions requested on this domain.',
	"Ce domaine n'est pas dans le compte Cloudflare de ce jeton, ou le jeton n'a pas le droit de le lire.":
		'This domain is not in the Cloudflare account of this token, or the token is not allowed to read it.',
	'Choisis un nom juste sous ton domaine, comme maison.example.com. Cloudflare ne chiffre pas les noms plus longs.':
		'Choose a name just below your domain, like home.example.com. Cloudflare does not encrypt longer names.',
	"Ce nom mène déjà ailleurs. Choisis-en un autre, ou retire-le d'abord des réglages DNS de Cloudflare.":
		'This name already leads elsewhere. Choose another one, or first remove it from the DNS settings at Cloudflare.',
	'Cloudflare ne répond pas. Vérifie la connexion à Internet, puis réessaie.':
		'Cloudflare is not responding. Check the Internet connection, then try again.',
	'Cloudflare a refusé de créer le tunnel. Le journal de Genkano dit pourquoi.':
		'Cloudflare refused to create the tunnel. The Genkano log says why.',
	"L'extension Cloudflare Tunnel est arrêtée. Remets-la en marche dans « Extensions ».":
		'The Cloudflare Tunnel extension is stopped. Turn it back on in “Extensions”.',
	'Genkano ne sait pas installer cloudflared sur ce système. Installe-le avec Homebrew : brew install cloudflared.':
		'Genkano cannot install cloudflared on this system. Install it with Homebrew: brew install cloudflared.',
	"Le programme de Cloudflare n'a pas pu être téléchargé. Genkano réessaie.":
		'The Cloudflare program could not be downloaded. Genkano is trying again.',
	'Le programme de Cloudflare ne démarre pas. Le journal de Genkano dit pourquoi.':
		'The Cloudflare program does not start. The Genkano log says why.',
	'Cloudflare ne prend pas le tunnel. Vérifie que la box laisse sortir le port 7844. Si le tunnel a été effacé chez Cloudflare, enregistre de nouveau ton domaine avec un jeton.':
		'Cloudflare does not accept the tunnel. Check that the router lets port 7844 out. If the tunnel was deleted at Cloudflare, save your domain again with a token.',

	// Appareils reliés par une extension
	"La maison simulée n'a pas de vrais appareils.": 'The simulated home has no real devices.',
	"Cette extension est arrêtée, ou ne relie pas d'appareils du réseau.":
		'This extension is stopped, or does not connect network devices.',
	"Écris l'adresse de l'appareil, comme 192.168.1.40 ou salon.local.":
		'Type the address of the device, such as 192.168.1.40 or living-room.local.',
	'Choisis un nom de {max} caractères au plus.': 'Choose a name of at most {max} characters.',
	"Cette extension relie déjà {max} appareils. Retires-en un d'abord.":
		'This extension already connects {max} devices. Remove one first.',
	"Aucun appareil de ce genre ne répond à cette adresse. Vérifie qu'il est allumé et sur le même réseau.":
		'No device of this kind answers at this address. Check that it is on and connected to the same network.',
	"Ce n'est pas le code affiché en ce moment. Relis-le sur l'écran de l'appareil.":
		'This is not the code currently shown. Read it again on the screen of the device.',
	'des appareils Bluetooth ont de 1 à 8 fabricants, et ne vont pas avec des appareils du réseau':
		'Bluetooth devices have 1 to 8 makers, and do not go with network devices',
	"Écris l'adresse Bluetooth de l'appareil, comme c0:ff:ee:00:11:22.":
		'Write the Bluetooth address of the device, such as c0:ff:ee:00:11:22.',
	"Ajoute d'abord un appareil ESPHome qui sert de relais Bluetooth, près de l'appareil.":
		'First add an ESPHome device that acts as a Bluetooth relay, near the device.',
	"Aucun relais n'entend cet appareil. Vérifie qu'il est allumé, près du relais, et qu'aucun téléphone n'y est connecté.":
		'No relay hears this device. Check that it is on, near the relay, and that no phone is connected to it.',
	"L'appareil ne répond pas. Vérifie qu'il est allumé, puis recommence.":
		'The device is not responding. Check that it is on, then start again.',
	"L'appareil a refusé la demande. Recommence, et accepte-la s'il la montre à l'écran.":
		'The device refused the request. Start again, and accept it if it is shown on its screen.',
	'des appareils locaux ont un service comme « _nom._tcp », et de 1 à {max} ports':
		'local devices need a service such as “_name._tcp”, and 1 to {max} ports',
	"l'appareil s'est déconnecté": 'the device disconnected',
	"l'appareil a refusé la commande": 'the device refused the command',
	"l'appareil n'est pas joignable": 'the device cannot be reached',
	"rien n'est en cours : lance d'abord une lecture depuis une application":
		'nothing is playing: start something from an app first',
	'cet appareil ne règle pas son volume': 'this device cannot set its volume',
	'le téléviseur est inconnu': 'the TV is unknown',
	"le téléviseur n'est pas joignable, il est peut-être éteint":
		'the TV cannot be reached, it may be off',
	'ce téléviseur ne dit pas son volume': 'this TV does not report its volume',
	'ce volume est impossible': 'this volume is impossible',
	'le téléviseur ne sait pas exécuter la commande': 'the TV cannot run the command',

	// Réseaux
	'Zigbee2MQTT ne répond pas.': 'Zigbee2MQTT is not responding.',
	'Choisis un nom de 1 à 100 caractères, sans + ni #, qui ne finit pas par une barre et un nombre.':
		'Choose a name of 1 to 100 characters, without + or #, that does not end with a slash and a number.',
	"Zigbee2MQTT n'a pas pu le faire.": 'Zigbee2MQTT could not do it.',
	'Le serveur Matter ne répond pas.': 'The Matter server is not responding.',
	'Choisis un nom plus court : un appareil Matter en garde 32 lettres au plus, moins avec des accents.':
		'Choose a shorter name: a Matter device keeps at most 32 letters, fewer with accents.',
	"Appareil introuvable ou ajout refusé. Vérifie qu'il est allumé, en mode d'association, et que le code est le sien.":
		'Device not found or refused. Check that it is powered on, in pairing mode, and that the code is the right one.',
	"Le serveur Matter n'a pas pu le faire.": 'The Matter server could not do it.',
	'Le réseau ne répond pas.': 'The network is not responding.',
	"Cet appareil n'est plus dans le réseau.": 'This device is no longer in the network.',
	'Choisis un autre nom.': 'Choose another name.',
	'Un autre appareil porte déjà ce nom.': 'Another device already has this name.',
	"Ce code n'est pas valide. Vérifie chaque caractère.":
		'This code is not valid. Check every character.',
	'La demande a été refusée.': 'The request was refused.',
	"Aucune réponse n'est arrivée à temps.": 'No answer arrived in time.',
	"Cette maison n'a pas de réseau Zigbee.": 'This home has no Zigbee network.',
	"Cette maison n'a pas de réseau Matter.": 'This home has no Matter network.',

	// Appareils ESPHome
	"La maison simulée n'a pas d'appareil ESPHome.": 'The simulated home has no ESPHome devices.',
	"Écris l'adresse de l'appareil, comme 192.168.1.40 ou ecran-salon.local.":
		'Type the address of the device, such as 192.168.1.40 or living-room-screen.local.',
	'Cette clé est incomplète. Copie-la en entier : 44 caractères, avec le signe = à la fin.':
		'This key is incomplete. Copy all of it: 44 characters, with the = sign at the end.',
	"Il y a déjà {count} appareils ESPHome. Retires-en un d'abord.":
		'There are already {count} ESPHome devices. Remove one first.',
	"Cet appareil n'est plus dans la maison.": 'This device is no longer in the home.',
	"Aucun appareil ESPHome ne répond à cette adresse. Vérifie qu'il est allumé et sur le même réseau.":
		'No ESPHome device answers at this address. Check that it is powered on and on the same network.',
	'Cet appareil demande sa clé de chiffrement. Elle est dans son fichier ESPHome.':
		'This device requires its encryption key. It is in its ESPHome file.',
	"Cette clé n'est pas celle de l'appareil.": 'This key is not the one of the device.',
	'Cet appareil ne chiffre pas sa connexion. Laisse la clé vide.':
		'This device does not encrypt its connection. Leave the key empty.',
	"Cet appareil demande un mot de passe, ce qu'ESPHome a abandonné. Mets-le à jour avec une clé de chiffrement.":
		'This device asks for a password, which ESPHome has dropped. Update it with an encryption key.',
	"Ce qui répond à cette adresse n'est pas un appareil ESPHome.":
		'What answers at this address is not an ESPHome device.',
	"L'extension ESPHome est arrêtée.": 'The ESPHome extension is stopped.',
	"L'appareil n'a jamais demandé ce nom.": 'The device never asked for this name.',
	"Cet appareil n'existe plus dans la maison.": 'This device no longer exists in the home.',
	'Demande illisible.': 'Unreadable request.',
	"l'appareil ESPHome n'est pas joignable": 'the ESPHome device cannot be reached',

	// Extensions, écrans et historique
	'Ce fichier est trop gros pour une extension.': 'This file is too big for an extension.',
	"L'extension de cet écran est arrêtée ou retirée.":
		'The extension behind this screen is stopped or removed.',
	'Ce réglage est illisible.': 'This setting is unreadable.',
	"L'extension n'a pas pu préparer cet écran.": 'The extension could not prepare this screen.',
	"Cette valeur n'a pas d'historique.": 'This value has no history.',
	"Cette extension n'est pas installée.": 'This extension is not installed.',
	'Ce nom est réservé à une extension livrée avec Genkano.':
		'This name is reserved for an extension shipped with Genkano.',
	"Cette extension relie un réseau que cette maison n'utilise pas.":
		'This extension connects a network this home does not use.',
	"Le magasin a retiré cette version. Mets-la à jour, ou retire l'extension.":
		'The store withdrew this version. Update it, or remove the extension.',
	'Cette extension est déjà à jour.': 'This extension is already up to date.',
	'Le magasin ne propose pas cette extension.': 'The store does not offer this extension.',
	"Le magasin n'a pas répondu comme prévu. Vérifie la connexion à Internet, ou réessaie plus tard.":
		'The store did not answer as expected. Check the Internet connection, or try again later.',
	"Le programme reçu n'est pas celui que le magasin annonce. Rien n'est installé.":
		'The program received is not the one the store announces. Nothing was installed.',
	'Le programme livré avec Genkano est introuvable.':
		'The program shipped with Genkano cannot be found.',
	"Cette extension est livrée avec Genkano. Elle s'arrête, mais ne se retire pas.":
		'This extension is shipped with Genkano. It can be stopped, but not removed.',
	"Cette extension demande d'autres permissions que celles acceptées. Relis-les.":
		'This extension asks for other permissions than those accepted. Read them again.',
	"Cette version n'est pas signée par l'auteur de celle installée. Demande-lui le bon fichier, ou retire d'abord l'extension.":
		'This version is not signed by the author of the installed one. Ask them for the right file, or remove the extension first.',
	"Il y a déjà {count} extensions. Retires-en une d'abord.":
		'There are already {count} extensions. Remove one first.',
	'Installation refusée : {reason}.': 'Installation refused: {reason}.',
	'Cette carte a changé. Regarde-la de nouveau.': 'This card has changed. Look at it again.',
	"« {name} » exécute déjà les automatisations. Arrête-la d'abord.":
		'“{name}” already runs automations. Stop it first.',
	'Cette extension est trop occupée. Réessaie dans un instant.':
		'This extension is too busy. Try again in a moment.',
	"Le changement n'a pas pu être enregistré sur le disque.":
		'The change could not be saved to disk.',
	// Comptes en ligne
	'La maison simulée ne relie pas de vrai compte.':
		'The simulated home does not connect a real account.',
	'Cette extension est arrêtée, ou ne demande pas de compte.':
		'This extension is stopped, or does not ask for an account.',
	'Cette connexion a expiré. Recommence du début.': 'This connection has expired. Start over.',
	"La connexion n'a pas pu commencer. Recommence.": 'The connection could not start. Start again.',
	"Ce n'est pas l'adresse de la dernière page. Copie-la en entier, du début à la fin.":
		'This is not the address of the last page. Copy it whole, from start to end.',
	"Cette adresse vient d'une autre connexion. Ouvre de nouveau la page du service, puis colle la nouvelle.":
		'This address comes from another connection. Open the service page again, then paste the new one.',
	'Le service a refusé la connexion. Recommence du début.':
		'The service refused the connection. Start over.',
	'Le service ne répond pas. Vérifie la connexion à Internet, ou réessaie plus tard.':
		'The service is not responding. Check the Internet connection, or try again later.',
	"un compte a un service, une façon complète de s'y connecter, et un jeton envoyé à des adresses que la fiche demande":
		'an account has a service, a complete way to sign in to it, and a token sent to addresses the manifest asks for',
	'Ce compte se relie sans page de connexion.': 'This account connects without a sign-in page.',
	'Le service refuse ces informations. Vérifie-les une par une, puis recommence.':
		'The service refuses this information. Check each item, then try again.',
	'Ce compte demande aussi un code de vérification, que Genkano ne sait pas encore donner à ce service.':
		'This account also asks for a verification code, which Genkano cannot give this service yet.',
	"Le service a reçu trop d'essais. Attends une quinzaine de minutes, puis recommence.":
		'The service received too many attempts. Wait about fifteen minutes, then try again.',
	"Ce code n'est pas reconnu. Recopie celui que montre l'application, ou demandes-y un nouveau code.":
		'This code is not recognised. Copy the one the app shows, or ask for a new code there.',
	Courriel: 'Email',
	'Mot de passe': 'Password',
	'Numéro de la clé (Key ID)': 'Key ID',
	'Clé (API Key)': 'API key',
	'Remplis chaque champ.': 'Fill in every field.',
	'Code d’utilisateur': 'User code',
	'Dans l’application Smart Life ou Tuya Smart : Moi, la roue en haut à droite, Compte et sécurité, puis Code d’utilisateur, tout en bas. Ouvre cette page sur un autre écran que ton téléphone : tu y balaieras un code.':
		'In the Smart Life or Tuya Smart app: Me, the gear at the top right, Account and Security, then User Code at the very bottom. Open this page on a screen other than your phone: you will scan a code on it.',
	'Dans l’application, touche le + en haut à droite, puis le lecteur de code. Balaie ce code et accepte la demande. Elle peut nommer Home Assistant : c’est la porte que Tuya ouvre aux maisons comme la tienne.':
		'In the app, tap the + at the top right, then the code scanner. Scan this code and accept the request. It may mention Home Assistant: it is the door Tuya opens to homes like yours.',
	'Tuya ne répond pas. Vérifie la connexion à Internet, ou réessaie plus tard.':
		'Tuya is not responding. Check the Internet connection, or try again later.',
	"Personne n'a balayé le code à temps. Recommence du début.":
		'Nobody scanned the code in time. Start again.',
	'Tuya a donné une réponse illisible. Recommence du début.':
		'Tuya gave an unreadable response. Start again.',
	'Tuya range ce compte sur un serveur inconnu de Genkano ({host}).':
		'Tuya keeps this account on a server unknown to Genkano ({host}).',
	'Tuya ne répond pas': 'Tuya is not responding',
	'Tuya répond trop lentement': 'Tuya is responding too slowly',
	'Tuya répond trop longuement': 'The response from Tuya is too long',
	'Tuya a donné une réponse illisible': 'Tuya gave an unreadable response',
	'trop de demandes en peu de temps': 'too many requests in a short time',
	'Genkano refuse la demande': 'Genkano refuses the request',
	"cet appareil n'est plus dans le compte Tuya": 'this device is no longer in the Tuya account',
	'cet appareil ne sait pas faire cela': 'this device cannot do this',
	"ce volet s'ouvre ou se ferme en entier": 'this cover only opens or closes fully',
	"l'appareil ne donne pas de quoi écrire cette valeur":
		'the device does not say how to write this value',
	"le compte Tuya est à relier de nouveau, dans l'écran Extensions":
		'the Tuya account must be connected again, in the Extensions screen',
	'Tuya a refusé la commande ({code})': 'Tuya refused the command ({code})',
	'Celui de ton compte dans l’application eufy Clean. Un compte ouvert avec Google ou Apple n’a pas de mot de passe et ne se relie pas ainsi.':
		'The one for your account in the eufy Clean app. An account opened with Google or Apple has no password and cannot be connected this way.',
	'Il sert une seule fois, à relier le compte. Genkano ne le garde pas.':
		'It is used only once, to connect the account. Genkano does not keep it.',
	'eufy ne répond pas. Réessaie plus tard.': 'eufy is not responding. Try again later.',
	"eufy a répondu d'une façon que Genkano ne comprend pas encore.":
		'eufy answered in a way Genkano does not understand yet.',
	'eufy refuse ce courriel ou ce mot de passe.': 'eufy refuses this email or password.',
	'le hasard manque sur cet appareil': 'this device has no source of randomness',
	"cet aspirateur n'est plus dans le compte eufy": 'this vacuum is no longer in the eufy account',
	'eufy ne répond pas': 'eufy is not responding',
	"l'aspirateur ne répond pas": 'the vacuum is not responding',
	"l'aspirateur refuse la commande": 'the vacuum refuses the command',
	"l'aspirateur est à sa base": 'the vacuum is at its base',
	'les pièces ne sont pas encore connues': 'the rooms are not known yet',
	"cette pièce n'est plus sur la carte": 'this room is no longer on the map',
	"l'aspirateur nettoie déjà": 'the vacuum is already cleaning',
	"aucune pièce n'est choisie": 'no room is selected',
	"l'aspirateur n'a pas confirmé le nettoyage": 'the vacuum did not confirm the cleaning',
	'Eau propre': 'Clean water',
	'Eau sale': 'Dirty water',
	'Moins de 25 %': 'Less than 25%',
	'De 25 à 50 %': '25 to 50%',
	'De 50 à 75 %': '50 to 75%',
	'Plus de 75 %': 'More than 75%',
	'Pièce actuelle': 'Current room',
	'Nettoyer les pièces choisies': 'Clean the selected rooms',
	Inconnue: 'Unknown',
	'Pas encore reçues': 'Not received yet',
	'Pas encore reçue': 'Not received yet',
	Reçue: 'Received',
	"la connexion en direct d'eufy ne s'ouvre pas (réseau ou certificat)":
		'the live connection to eufy does not open (network or certificate)',
	"la connexion en direct d'eufy refuse ce compte":
		'the live connection to eufy refuses this account',
	"la connexion en direct d'eufy a été coupée": 'the live connection to eufy was lost',
	"L'aspirateur répond, mais son état ne se lit pas":
		'The vacuum responds, but its state cannot be read',
	"Relié à eufy, mais l'aspirateur n'a pas encore répondu":
		'Connected to eufy, but the vacuum has not responded yet',
	"L'aspirateur répond sans son état. Valeurs : {values}":
		'The vacuum responds without its state. Values: {values}',
	'Hilo ne répond pas': 'Hilo is not responding',
	"cet appareil n'est plus dans le compte Hilo": 'this device is no longer in the Hilo account',
	'cette consigne est hors des bornes': 'this setpoint is out of range',
	"ce thermostat climatise en ce moment, sa consigne se règle dans l'application Hilo":
		'this thermostat is cooling right now, its setpoint is changed in the Hilo app',
	"ce thermostat n'a pas encore donné son mode": 'this thermostat has not given its mode yet',
	'Hilo ne sait pas faire cela': 'Hilo cannot do this',
	"le compte Hilo est à relier de nouveau, dans l'écran Extensions":
		'the Hilo account must be connected again, in the Extensions screen',
	'Hilo a refusé la commande (statut {status})': 'Hilo refused the command (status {status})',

	'Wyze ne répond pas': 'Wyze is not responding',
	'Wyze répond trop lentement': 'Wyze is responding too slowly',
	'Wyze répond trop longuement': 'Wyze is sending too long a response',
	'Wyze demande de patienter : trop de demandes': 'Wyze asks to wait: too many requests',
	'Wyze refuse {what} (statut {status})': 'Wyze refuses {what} (status {status})',
	'Wyze refuse {what} (code {code})': 'Wyze refuses {what} (code {code})',
	"Wyze n'a pas donné {what}": 'Wyze did not give {what}',
	'la commande': 'the command',
	'la caméra': 'the camera',
	'le réveil de la caméra': 'the wake-up of the camera',
	"l'appareil ne répond pas à Wyze": 'the device is not responding to Wyze',
	'le compte Wyze est à relier de nouveau': 'the Wyze account must be connected again',
	"cet appareil n'est plus dans le compte Wyze": 'this device is no longer in the Wyze account',
	"cette caméra n'est plus dans le compte Wyze": 'this camera is no longer in the Wyze account',
	'la caméra est hors ligne': 'the camera is offline',
	"la caméra est éteinte dans l'application Wyze": 'the camera is turned off in the Wyze app',
	"Wyze ne donne pas l'image de ce modèle de caméra":
		'Wyze does not provide the picture from this camera model',
	"l'extension qui relie cette caméra est arrêtée":
		'the extension that connects this camera is stopped',
	'le service de la caméra ne répond pas': 'the camera service is not responding',
	'la caméra ne répond pas': 'the camera is not responding',
	'ce navigateur répond de travers': 'this browser gives an unexpected response',
	'trop de caméras sont regardées en même temps': 'too many cameras are being watched at once',
	"cet appareil n'a pas ce réglage": 'this device does not have this setting',
	"ce réglage n'accepte pas cette valeur": 'this setting does not accept this value',
	"Cet appareil n'est pas une caméra.": 'This device is not a camera.',

	'elle a planté': 'it crashed',
	'elle a planté : {error}': 'it crashed: {error}',
	"elle n'a pas répondu à temps": 'it did not respond in time',
	"elle n'a pas pu démarrer : {error}": 'it could not start: {error}',
	'sa signature ne correspond pas, le fichier a été modifié ou abîmé':
		'its signature does not match, the file was changed or damaged',
	'le programme dépasse {size} Mo': 'the program is larger than {size} MB',
	"ce programme n'est pas une extension compatible : {error}":
		'this program is not a compatible extension: {error}',
	"la fiche de l'extension est illisible, {error}":
		'the manifest of the extension is unreadable, {error}',
	"ce n'est pas un programme WebAssembly": 'it is not a WebAssembly program',
	'il contient plusieurs fiches': 'it contains several manifests',
	'il ne contient pas de fiche': 'it contains no manifest',
	'un identifiant a de 1 à {max} lettres minuscules, chiffres ou tirets':
		'an identifier has 1 to {max} lowercase letters, digits or dashes',
	'un nom a de 1 à {max} caractères': 'a name has 1 to {max} characters',
	'une version a de 1 à {max} lettres, chiffres, points, tirets ou plus':
		'a version has 1 to {max} letters, digits, dots, dashes or plus signs',
	'une description a {max} caractères au plus': 'a description has at most {max} characters',
	'une extension joint {max} adresses au plus': 'an extension reaches at most {max} addresses',
	'une extension utilise {max} sujets MQTT au plus': 'an extension uses at most {max} MQTT topics',
	'une extension a {max} écrans au plus, avec chacun son identifiant et un titre de 1 à {title} caractères':
		'an extension has at most {max} screens, each with its own identifier and a title of 1 to {title} characters',
	"l'interface demandée s'écrit en deux nombres, comme 0.12":
		'the requested interface is written as two numbers, such as 0.12',
	'rien ne se commande avec la capacité {capability}':
		'nothing can be controlled with the capability {capability}',
	'un sujet MQTT a de 1 à {max} caractères, « + » remplace un niveau et « # » tous les derniers':
		'an MQTT topic has 1 to {max} characters, “+” stands for one level and “#” for all the last ones',
	"une adresse s'écrit « https://nom », « https://nom:port » ou « tls://nom:port », sans chemin ; « *. » devant un domaine complet désigne ses sous-domaines":
		'an address is written “https://name”, “https://name:port” or “tls://name:port”, without a path; “*.” before a full domain means its subdomains',
	'une caméra se montre chez un site nommé en entier, comme « https://camera.example.com »':
		'a camera is shown by a site named in full, like “https://camera.example.com”',
	"une adresse d'Internet commence par https ; http est réservé au réseau de la maison":
		'an Internet address starts with https; http is reserved for the home network',
	'appareil inconnu': 'unknown device',
	'commande impossible pour cet appareil': 'this device cannot take this command',
	'la maison est occupée': 'the home is busy',
	'historique illisible': 'unreadable history',
	'message illisible': 'unreadable message',

	// Commandes
	"l'extension n'a pas envoyé la commande": 'the extension did not send the command',
	"l'extension qui relie cet appareil est arrêtée":
		'the extension that connects this device is stopped',
	"une commande plus récente l'a remplacée": 'a newer command replaced it',
	"l'appareil n'a pas confirmé la commande": 'the device did not confirm the command',
	'la connexion aux appareils est arrêtée': 'the connection to the devices is stopped',
	"l'appareil a refusé la commande ou ne répond pas":
		'the device refused the command or is not responding',
	"le serveur Matter n'est pas joignable": 'the Matter server cannot be reached',
	"Zigbee2MQTT n'est pas joignable": 'Zigbee2MQTT cannot be reached',
	"l'appareil est inconnu": 'the device is unknown',
	"l'appareil ne sait pas exécuter la commande": 'the device cannot run the command',
	'la commande est illisible': 'the command is unreadable',
	"le serveur s'arrête": 'the server is stopping',
	"l'appareil {device} n'existe pas": 'the device {device} does not exist',
	"l'appareil ne répond pas en ce moment": 'the device is not responding right now',
	"l'appareil n'a pas la capacité {capability}":
		'the device does not have the capability {capability}',
	"{value} est hors de l'intervalle {min} à {max}": '{value} is outside the range {min} to {max}',
	'la consigne la plus basse doit être sous la plus haute':
		'the lowest target must be below the highest',

	// Automatisations et scènes
	"Cet élément n'existe plus.": 'This item no longer exists.',
	"Une scène de cette automatisation n'existe plus.":
		'A scene of this automation no longer exists.',
	"L'automatisation « {name} » utilise cette scène.": 'The automation “{name}” uses this scene.',
	'Les automatisations sont arrêtées. Remets leur extension en marche.':
		'Automations are stopped. Restart their extension.',
	"Les automatisations n'ont pas répondu. Réessaie dans un instant.":
		'The automations did not respond. Try again in a moment.',
	'Réglages impossibles dans cette scène : {refused}.':
		'Settings that cannot work in this scene: {refused}.',
	"cette scène n'existe plus": 'this scene no longer exists',
	"Ce déclencheur n'existe pas.": 'This trigger does not exist.',
	"L'heure du soleil est inconnue ici. Indique d'abord le lieu de la maison.":
		'The time of the sun is unknown here. Set the location of the home first.',
	'le nom doit avoir de 1 à {max} caractères': 'the name must have 1 to {max} characters',
	'il faut au moins un déclencheur': 'at least one trigger is needed',
	'il faut au moins une action': 'at least one action is needed',
	'elle dépasse {max} éléments': 'it has more than {max} parts',
	'elle dépasse {max} niveaux imbriqués': 'it has more than {max} nested levels',
	"cette valeur n'a pas de seuil": 'this value has no threshold',
	'une durée va de 1 seconde à 24 heures': 'a duration goes from 1 second to 24 hours',
	"une heure s'écrit « 07:30 »": 'a time is written “07:30”',
	"les deux heures d'une plage doivent différer": 'the two times of a range must differ',
	'un décalage ne dépasse pas 6 heures': 'an offset is at most 6 hours',
	"ces coordonnées n'existent pas": 'these coordinates do not exist',
	'ce fuseau horaire est inconnu': 'this time zone is unknown',
	"une scène ne règle chaque valeur qu'une fois": 'a scene sets each value only once',
	"le nombre d'exécutions va de 1 à {max}": 'the number of runs goes from 1 to {max}',

	// Sauvegardes
	"Cette copie n'existe plus.": 'This backup no longer exists.',
	"Ce fichier n'est pas une copie de Genkano, ou il est abîmé.":
		'This file is not a Genkano backup, or it is damaged.',
	"Cette copie vient d'une version plus récente de Genkano. Mets d'abord Genkano à jour.":
		'This backup comes from a newer version of Genkano. Update Genkano first.',
	'Ce fichier est trop gros pour une copie de Genkano.':
		'This file is too big for a Genkano backup.',
	"Le fichier n'est pas arrivé en entier.": 'The file did not arrive in full.',
	"La copie n'a pas pu être écrite : {error}.": 'The backup could not be written: {error}.',
	'La copie a été interrompue.': 'The backup was interrupted.',
	'sauvegarde : {error}': 'storage: {error}',
	'plan enregistré illisible : {error}': 'unreadable saved floor plan: {error}',
	"la sauvegarde vient d'une version plus récente de Genkano (format {format})":
		'the storage comes from a newer version of Genkano (format {format})',
	'fichier de sauvegarde : {error}': 'storage file: {error}',
	'contenu inattendu : {error}': 'unexpected content: {error}',
	'sauvegarde interrompue': 'storage interrupted',

	// Tableaux
	"Ce tableau n'existe plus.": 'This dashboard no longer exists.',
	'Seul un administrateur change les tableaux de toute la maison.':
		'Only an administrator changes the dashboards of the whole house.',
	"Il y a déjà {max} tableaux. Supprimes-en un d'abord.":
		'There are already {max} dashboards. Delete one first.',
	'choisis un nom de 1 à {max} caractères': 'choose a name of 1 to {max} characters',
	'un tableau a {max} cartes au plus': 'a dashboard has at most {max} cards',
	"cette valeur n'a pas de courbe": 'this value has no curve',

	// Plan
	'Le plan a été modifié sur un autre écran.': 'The floor plan was changed on another screen.',
	"Le plan n'a pas pu être enregistré sur le disque.": 'The floor plan could not be saved to disk.',
	'la pièce {room} est trop petite': 'the room {room} is too small',
	"la pièce {room} dépasse de l'étage": 'the room {room} extends beyond the floor',
	'la pièce {room} existe déjà': 'the room {room} already exists',
	"l'étage {floor} existe déjà": 'the floor {floor} already exists',
	"l'appareil {device} existe déjà": 'the device {device} already exists',
	"l'appareil {device} est dans la pièce inconnue {room}":
		'the device {device} is in the unknown room {room}',
	"l'appareil {device} est hors de la pièce {room}":
		'the device {device} is outside the room {room}',
	'le contour de la pièce {room} ne correspond pas à sa place':
		'the outline of the room {room} does not match its place',
	"le contour d'une pièce a de 3 à {max} coins": 'the outline of a room has 3 to {max} corners',
	"les murs d'une pièce se croisent": 'the walls of a room cross each other',
	'les pièces {one} et {other} se chevauchent': 'the rooms {one} and {other} overlap',
	'un identifiant ne peut pas être vide': 'an identifier cannot be empty',

	'des traductions vont dans {languages} langues au plus, comme « en », avec {max} phrases de {length} caractères au plus et {holes} trous, les mêmes des deux côtés':
		'translations go in at most {languages} languages, such as “en”, with at most {max} phrases of {length} characters and {holes} holes, the same on both sides',

	// Extensions livrées
	Automatisations: 'Automations',
	'Exécute les automatisations de la maison : déclencheurs, conditions, attentes, horaires et présence.':
		'Runs the automations of the home: triggers, conditions, waits, schedules and presence.',
	Énergie: 'Energy',
	'Montre ce que consomme la maison, par jour, semaine, mois ou année.':
		'Shows what the home consumes, by day, week, month or year.',
	Historique: 'History',
	"Compare les températures, l'humidité et la consommation de toute la maison.":
		'Compares temperatures, humidity and power across the whole home.',
	'Ouvre la maison à Internet sous ton propre nom de domaine, sans ouvrir de port dans la box.':
		'Opens the home to the Internet under your own domain name, without opening a port in the router.',
	'Relie les appareils Matter par matterjs-server.':
		'Connects Matter devices through matterjs-server.',
	'Relie les appareils Zigbee par Zigbee2MQTT.': 'Connects Zigbee devices through Zigbee2MQTT.',
	'Relie les appareils ESPHome, et laisse leurs écrans commander les appareils choisis.':
		'Connects ESPHome devices, and lets their screens control the devices you choose.',
	ESPHome: 'ESPHome',
	Matter: 'Matter',
	Zigbee: 'Zigbee'
};

const KNOWN = table(PHRASES);

/**
 * Traduit ce qui est connu. Le reste garde sa langue : mieux vaut le lire que le perdre.
 * Les phrases d'ici passent devant : une extension ne change pas ce que dit Genkano.
 */
export const english = (text: string): string => translate(text, [KNOWN, brought.phrases]);

/** Un texte écrit par le serveur ou une extension, dans la langue de l'écran. */
export const said = (text: string): string =>
	language === 'en' ? english(text) : translate(text, [brought.phrases]);

/**
 * Le nom ou la description d'une extension. Sa propre fiche suffit : elle se lit ainsi
 * dans le magasin, avant d'être installée.
 */
export function introduced(
	{ shipped, translations }: { shipped: boolean; translations?: Translations },
	text: string
): string {
	const own = translations?.[language];
	if (own && Object.hasOwn(own, text)) return own[text];
	return shipped ? said(text) : text;
}
