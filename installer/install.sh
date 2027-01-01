#!/bin/sh
# Installe, met à jour et surveille Genkano.
set -eu
umask 022

REPOSITORY=Genkano/genkano
API=${GENKANO_API:-https://api.github.com}

# Le Node.js qui fait tourner Zigbee2MQTT et le serveur Matter, vérifié par son empreinte.
NODE_VERSION=24.24.0
# shellcheck disable=SC2034
{
    NODE_SHA256_linux_x64=dde10a3a9dc4b3a942ecd0aef322dd9ed3ad869eebe7988cfba8101efd6ea937
    NODE_SHA256_linux_arm64=b6f6681e3560e4d61ffbcd6686e25640624276f4b6b28015647bbeee0fb9a5a8
    NODE_SHA256_darwin_x64=584e8ea7a28ae61bd74d550c23883026b6febf7c0def35588a0ff62128875272
    NODE_SHA256_darwin_arm64=a729e07b7a04780eaf657544ab0a6d6c25a64a06f835cbc4caf50d9fe4126e14
}
RUST_MINIMUM=1.100

# Un port à part : un Mosquitto déjà installé garde le sien et ses réglages.
MQTT_PORT=18830
# De même pour le serveur Matter d'une autre domotique, sur le port 5580.
MATTER_PORT=18840
CONTROL=/usr/local/bin/genkanoctl
OLD_CONTROL=/usr/local/bin/rusty-homectl
KEPT_BACKUPS=3

USAGE="Usage : genkanoctl COMMANDE [options]   (ou sh installer/install.sh COMMANDE)

  install                installe Genkano, ou applique de nouveaux réglages
  check                  montre ce qui est présent et ce qui manque, sans rien changer
  update                 passe à la dernière version, et revient en arrière si elle ne démarre pas
  rollback               revient à la version d'avant la dernière mise à jour
  status                 version, services et adresse
  code                   code qui crée le premier compte
  logs [SERVICE]         derniers messages (genkano, genkano-mqtt, genkano-zigbee ou genkano-matter)
  start | stop | restart
  coordinator [PORT]     choisit la clé Zigbee, trouvée toute seule s'il n'y en a qu'une
  uninstall              retire tout sauf les données ; --purge les efface aussi

Options de « install » :
  --address IP:PORT      adresse d'écoute (0.0.0.0:8420 par défaut, 127.0.0.1:8420 pour cette machine seulement)
  --coordinator PORT     clé Zigbee : /dev/serial/by-id/..., ou tcp://hôte:port
  --adapter TYPE         zstack, ember, deconz, zigate, zboss ou zoh, si Zigbee2MQTT ne le devine pas
  --broker HÔTE:PORT     utilise un Zigbee2MQTT déjà en marche derrière ce courtier MQTT
                         (compte dans les variables MQTT_USERNAME et MQTT_PASSWORD)
  --matter               ajoute un serveur Matter, à côté de Zigbee ou seul avec --no-zigbee
  --matter-server HÔTE   utilise un matterjs-server déjà en marche, « hôte » ou « hôte:port »
  --no-matter            retire le serveur Matter ; son réseau reste dans les données
  --no-zigbee            Matter seulement, sans clé ni courtier
  --esphome              ESPHome seulement, sans Zigbee ni Matter
                         (les autres maisons, sauf la simulée, l'ont aussi)
  --simulation           maison simulée, sans Zigbee ni Matter
  --archive FICHIER      installe cette archive au lieu de télécharger ou de compiler
  --yes                  ne pose aucune question"

# --- Messages -----------------------------------------------------------------

say() { printf '%s\n' "$*"; }
step() { printf '\n==> %s\n' "$*"; }
ok() { printf '  ✓ %s\n' "$*"; }
todo() { printf '  + %s\n' "$*"; }
note() { printf '  ! %s\n' "$*"; }
die() { printf 'Erreur : %s\n' "$*" >&2; exit 1; }
has() { command -v "$1" >/dev/null 2>&1; }

# Lit une réponse, même quand le script arrive par un tube.
ask() {
    printf '%s ' "$1" >/dev/tty
    IFS= read -r answer </dev/tty || answer=
}

can_ask() { [ -z "$YES" ] && (: </dev/tty) 2>/dev/null; }

confirm() {
    [ -z "$YES" ] || return 0
    can_ask || die "aucun terminal pour répondre, ajouter --yes pour confirmer"
    ask "$1 [o/N]"
    case $answer in o | O | oui | Oui) ;; *) say "Rien n'a changé."; exit 0 ;; esac
}

# Ne montre les messages d'une commande que si elle échoue.
quietly() {
    if ! ("$@") >"$WORK/messages" 2>&1; then
        cat "$WORK/messages" >&2
        exit 1
    fi
}

# Écrit une valeur pour qu'un shell la relise telle quelle.
quote() { printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"; }

# --- Système ------------------------------------------------------------------

# Genkano s'est d'abord appelé Rusty Home. Une maison installée sous ce nom garde
# ses dossiers et ses services : elle peut ainsi revenir à la version d'avant.
find_name() {
    ID=genkano
    settings=/etc
    [ "$(uname -s)" != Darwin ] || settings=/usr/local/etc
    if [ ! -f "$settings/genkano/install.conf" ] && [ ! -d /opt/genkano/current ]; then
        if [ -f "$settings/rusty-home/install.conf" ] || [ -d /opt/rusty-home/current ]; then ID=rusty-home; fi
    fi
    OPT=/opt/$ID
    SERVICES="$ID-mqtt $ID-zigbee $ID-matter $ID"
}

detect_system() {
    PATH=$PATH:/usr/local/sbin:/usr/sbin:/sbin
    find_name
    ARCH=$(uname -m)
    case $ARCH in
        x86_64 | amd64) ARCH=x64 ;;
        aarch64 | arm64) ARCH=arm64 ;;
        *) die "processeur non pris en charge : $ARCH (il faut x86-64 ou ARM64)" ;;
    esac
    case $(uname -s) in
        Linux) detect_linux ;;
        Darwin) detect_macos ;;
        *) die "système non pris en charge : $(uname -s) (Linux ou macOS ; sous Windows, utiliser WSL 2)" ;;
    esac
    SETTINGS=$ETC/install.conf
    BACKUPS=$VAR/sauvegardes
    UPDATES=$VAR/mises-a-jour
    JOURNAL=/run/$ID-journal
    SYSFS=${GENKANO_SYSFS:-/sys}
    MQTT_CONFIG=$ETC
}

detect_linux() {
    OS=linux
    # shellcheck source=/dev/null
    SYSTEM=$(. /etc/os-release 2>/dev/null && echo "${PRETTY_NAME:-Linux}") || SYSTEM=Linux
    # Un Raspberry Pi peut avoir un noyau 64 bits et des programmes 32 bits.
    if [ "$(getconf LONG_BIT 2>/dev/null || echo 64)" = 32 ]; then
        die "$SYSTEM est en 32 bits. Installer la version 64 bits du système."
    fi
    ETC=/etc/$ID
    VAR=/var/lib/$ID
    SERVER_USER=$ID
    ZIGBEE_USER=$ID-mqtt
    MATTER_USER=$ID-matter
    if [ -d /run/systemd/system ]; then
        INIT=systemd
    elif has openrc-run && has rc-service; then
        INIT=openrc
    else
        INIT=
    fi
    MANAGER=
    # Sur un système en lecture seule, les paquets s'ajoutent autrement.
    [ ! -e /run/ostree-booted ] || return 0
    for manager in apt-get dnf pacman zypper apk; do
        if has "$manager"; then
            MANAGER=$manager
            return 0
        fi
    done
}

detect_macos() {
    OS=macos
    SYSTEM="macOS $(sw_vers -productVersion)"
    ETC=/usr/local/etc/$ID
    VAR=/usr/local/var/$ID
    INIT=launchd
    PATH=$PATH:/opt/homebrew/bin:/opt/homebrew/sbin:/opt/homebrew/opt/mosquitto/sbin:/usr/local/opt/mosquitto/sbin
    MANAGER=
    ! has brew || MANAGER=brew
    # Homebrew refuse root : les services tournent sous le compte qui installe.
    SERVER_USER=${SUDO_USER:-$(id -un)}
    [ ! -f "/Library/LaunchDaemons/home.$ID.plist" ] ||
        SERVER_USER=$(/usr/libexec/PlistBuddy -c 'Print :UserName' "/Library/LaunchDaemons/home.$ID.plist")
    ZIGBEE_USER=$SERVER_USER
    MATTER_USER=$SERVER_USER
}

need_root() {
    [ "$(id -u)" -ne 0 ] || return 0
    has sudo || die "relancer cette commande en tant que root"
    kept=
    for name in GITHUB_TOKEN MQTT_USERNAME MQTT_PASSWORD GENKANO_API; do
        eval "[ -z \"\${$name:-}\" ] || kept=\$kept,$name"
    done
    exec sudo ${kept:+"--preserve-env=${kept#,}"} sh "$0" "$@"
}

# shellcheck disable=SC2012
owner_of() { ls -ld "$1" | awk '{ print $3 }'; }

# Compile ou télécharge sous le compte de la personne, jamais en root.
as_user() {
    user=$1
    shift
    if [ "$user" = "$(id -un)" ]; then
        "$@"
    elif has sudo; then
        sudo -H -u "$user" "$@"
    else
        # shellcheck disable=SC2016
        su -s /bin/sh "$user" -c '"$0" "$@"' "$@"
    fi
}

# shellcheck disable=SC2329 # appelée par « quietly »
install_packages() {
    case $MANAGER in
        apt-get)
            # Au premier démarrage, le système installe souvent ses propres mises à jour.
            apt-get update -qq
            DEBIAN_FRONTEND=noninteractive apt-get -o DPkg::Lock::Timeout=300 install -y -qq --no-install-recommends "$@"
            ;;
        dnf) dnf install -y -q "$@" ;;
        pacman)
            pacman -S --noconfirm --needed "$@" ||
                die "pacman a échoué. Mettre le système à jour avec « pacman -Syu », puis recommencer."
            ;;
        zypper) zypper --non-interactive install --no-recommends "$@" ;;
        apk) apk add --quiet "$@" ;;
        brew) as_user "$SERVER_USER" brew install --quiet "$@" ;;
        *) die "aucun gestionnaire de paquets connu. Installer à la main : $*" ;;
    esac
}

# --- Services -----------------------------------------------------------------

service_file() {
    case $INIT in
        systemd) echo "/etc/systemd/system/$1.service" ;;
        openrc) echo "/etc/init.d/$1" ;;
        launchd) echo "/Library/LaunchDaemons/home.$1.plist" ;;
    esac
}

# Un administrateur demande une mise à jour dans l'interface. Le serveur n'a pas
# le droit de se remplacer : systemd surveille sa demande et la traite en root.
watches_updates() { [ "$INIT" = systemd ] && [ "$MODE" != simulation ]; }

write_update_watch() {
    if ! watches_updates; then
        remove_update_watch
        return
    fi
    mkdir -p "$UPDATES/request"
    chown "$SERVER_USER" "$UPDATES/request"
    chmod 700 "$UPDATES/request"
    cat >"/etc/systemd/system/$ID-update.service" <<EOF
[Unit]
Description=Mise à jour de Genkano demandée dans l'interface

[Service]
Type=oneshot
ExecStart=/bin/sh $CONTROL requested
EOF
    cat >"/etc/systemd/system/$ID-update.path" <<EOF
[Unit]
Description=Demandes de mise à jour de Genkano

[Path]
PathExists=$UPDATES/request/wanted

[Install]
WantedBy=multi-user.target
EOF
    systemctl daemon-reload
}

remove_update_watch() {
    [ "$INIT" = systemd ] && [ -f "/etc/systemd/system/$ID-update.path" ] || return 0
    systemctl disable --quiet --now "$ID-update.path"
    rm -f "/etc/systemd/system/$ID-update.path" "/etc/systemd/system/$ID-update.service"
    systemctl daemon-reload
}

# Un administrateur lit les journaux dans l'interface. Le serveur n'a pas le droit
# d'ouvrir celui de la machine : il envoie un nom à cette prise, et un compte
# sans autre droit lui répond avec le journal d'un service de Genkano.
write_journal_reader() {
    if ! watches_updates; then
        remove_journal_reader
        return
    fi
    names=home
    [ "$MODE" != zigbee ] || names="$names mqtt zigbee"
    [ "$MATTER" != local ] || names="$names matter"
    cat >"$ETC/$ID-journal.sh" <<EOF
# Écrit par genkanoctl. L'option --all garde les lignes longues ou en couleurs.
read -r name
case \$name in
    home) unit=$ID ;;
    mqtt | zigbee | matter | update) unit=$ID-\$name ;;
    *) exit 1 ;;
esac
echo "services $names update"
exec journalctl --unit "\$unit.service" --lines 1000 --no-pager --quiet --all --output json --output-fields MESSAGE,PRIORITY
EOF
    chmod 644 "$ETC/$ID-journal.sh"
    cat >"/etc/systemd/system/$ID-journal.socket" <<EOF
[Unit]
Description=Journaux de Genkano montrés dans l'interface

[Socket]
ListenStream=$JOURNAL
SocketUser=$SERVER_USER
SocketMode=0600
Accept=yes
MaxConnections=8
RemoveOnStop=yes

[Install]
WantedBy=sockets.target
EOF
    cat >"/etc/systemd/system/$ID-journal@.service" <<EOF
[Unit]
Description=Lecture d'un journal de Genkano
CollectMode=inactive-or-failed

[Service]
ExecStart=/bin/sh $ETC/$ID-journal.sh
StandardInput=socket
StandardOutput=socket
StandardError=null
DynamicUser=yes
SupplementaryGroups=systemd-journal
RuntimeMaxSec=20
NoNewPrivileges=yes
PrivateDevices=yes
PrivateNetwork=yes
ProtectHome=yes
EOF
    systemctl daemon-reload
    systemctl enable --quiet "$ID-journal.socket"
    # Un changement de réglage ne s'applique qu'à une prise rouverte.
    systemctl restart "$ID-journal.socket" ||
        note "les journaux des services ne se liront pas dans l'interface, seulement avec « genkanoctl logs »"
}

remove_journal_reader() {
    [ "$INIT" = systemd ] && [ -f "/etc/systemd/system/$ID-journal.socket" ] || return 0
    systemctl disable --quiet --now "$ID-journal.socket"
    rm -f "/etc/systemd/system/${ID:?}-journal.socket" "/etc/systemd/system/${ID:?}-journal@.service" \
        "${ETC:?}/${ID:?}-journal.sh"
    systemctl daemon-reload
}

service_known() { [ -f "$(service_file "$1")" ]; }

# Chaque service lance un petit script de réglages, le même sur tous les systèmes.
# write_service NOM DESCRIPTION COMPTE DOSSIER [APRÈS]
write_service() {
    file=$(service_file "$1")
    case $INIT in
        systemd)
            cat >"$file" <<EOF
[Unit]
Description=$2
Wants=network-online.target
After=network-online.target${5:+ $5.service}

[Service]
User=$3
ExecStart=/bin/sh $ETC/$1.sh
WorkingDirectory=$4
Restart=always
RestartSec=5
UMask=0077
NoNewPrivileges=yes
PrivateTmp=yes
ProtectHome=yes
ProtectSystem=strict
ReadWritePaths=$4${6:+ $6}

[Install]
WantedBy=multi-user.target
EOF
            systemctl daemon-reload
            ;;
        openrc)
            cat >"$file" <<EOF
#!/sbin/openrc-run
description="$2"
supervisor=supervise-daemon
command=/bin/sh
command_args="$ETC/$1.sh"
command_user="$3"
directory="$4"
umask=0077
respawn_delay=5
respawn_max=0
output_logger="logger -t $1"
error_logger="logger -t $1"

depend() {
    need net
    use logger
    ${5:+after $5}
}
EOF
            chmod 755 "$file"
            ;;
        launchd)
            cat >"$file" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key><string>home.$1</string>
    <key>UserName</key><string>$3</string>
    <key>ProgramArguments</key><array><string>/bin/sh</string><string>$ETC/$1.sh</string></array>
    <key>WorkingDirectory</key><string>$4</string>
    <key>RunAtLoad</key><true/>
    <key>KeepAlive</key><true/>
    <key>ThrottleInterval</key><integer>5</integer>
    <key>Umask</key><integer>63</integer>
    <key>StandardOutPath</key><string>$VAR/journaux/$1.log</string>
    <key>StandardErrorPath</key><string>$VAR/journaux/$1.log</string>
</dict>
</plist>
EOF
            ;;
    esac
}

# Démarre maintenant et à chaque démarrage de la machine.
service_start() {
    case $INIT in
        systemd) systemctl enable --quiet "$1" && systemctl restart "$1" ;;
        openrc)
            rc-update add "$1" default >/dev/null
            rc-service "$1" restart
            ;;
        launchd)
            service_stop "$1"
            rm -f "$VAR/journaux/$1.log"
            : >"$VAR/journaux/$1.log"
            chown "$SERVER_USER" "$VAR/journaux/$1.log"
            launchctl enable "system/home.$1"
            launchctl bootstrap system "$(service_file "$1")"
            ;;
    esac
}

service_stop() {
    service_known "$1" || return 0
    case $INIT in
        systemd) systemctl stop "$1" ;;
        openrc) ! service_active "$1" || rc-service "$1" stop ;;
        launchd)
            launchctl bootout "system/home.$1" 2>/dev/null || true
            # launchd rend la main avant la fin du programme.
            tries=0
            while launchctl print "system/home.$1" >/dev/null 2>&1 && [ "$tries" -lt 20 ]; do
                sleep 1
                tries=$((tries + 1))
            done
            ;;
    esac
}

service_active() {
    case $INIT in
        systemd) systemctl is-active --quiet "$1" ;;
        openrc) rc-service "$1" status >/dev/null 2>&1 ;;
        launchd) launchctl print "system/home.$1" 2>/dev/null | grep -q 'state = running' ;;
    esac
}

service_remove() {
    service_known "$1" || return 0
    service_stop "$1"
    case $INIT in
        systemd) systemctl disable --quiet "$1" ;;
        openrc) rc-update del "$1" default >/dev/null 2>&1 || true ;;
    esac
    rm -f "$(service_file "$1")"
    [ "$INIT" != systemd ] || systemctl daemon-reload
}

service_log() {
    case $INIT in
        systemd) journalctl --unit "$1" --lines "$2" --no-pager ;;
        openrc) grep " $1" /var/log/messages 2>/dev/null | tail -n "$2" ;;
        launchd) tail -n "$2" "$VAR/journaux/$1.log" ;;
    esac
}

# --- Réglages -----------------------------------------------------------------

load_settings() {
    ADDRESS=0.0.0.0:8420
    MODE=zigbee
    BROKER=
    BROKER_USERNAME=
    BROKER_PASSWORD=
    LOCAL_PASSWORD=
    COORDINATOR=
    ADAPTER=
    # Vide, « local » pour le nôtre, ou l'adresse d'un autre serveur Matter.
    MATTER=
    CHECKOUT=
    if [ -r "$SETTINGS" ]; then
        # shellcheck source=/dev/null
        . "$SETTINGS"
    fi
}

save_settings() {
    mkdir -p "$ETC"
    (
        umask 077
        for name in ADDRESS MODE BROKER BROKER_USERNAME BROKER_PASSWORD LOCAL_PASSWORD COORDINATOR ADAPTER MATTER CHECKOUT; do
            eval "value=\$$name"
            # shellcheck disable=SC2154
            printf '%s=%s\n' "$name" "$(quote "$value")"
        done >"$SETTINGS.nouveau"
    )
    mv "$SETTINGS.nouveau" "$SETTINGS"
}

parse_options() {
    ARCHIVE=
    PACKAGE=
    ONLY_IF_NEWER=
    YES=
    new_coordinator=
    new_adapter=
    PURGE=
    while [ $# -gt 0 ]; do
        case $1 in
            --address | --coordinator | --adapter | --broker | --matter-server | --archive | --package | --paquet)
                [ $# -ge 2 ] || die "il manque la valeur de $1"
                ;;
        esac
        case $1 in
            --address) ADDRESS=$2; shift ;;
            --coordinator) COORDINATOR=$2; new_coordinator=1; MODE=zigbee; shift ;;
            --adapter) ADAPTER=$2; new_adapter=1; shift ;;
            --broker)
                MODE=courtier
                BROKER=$2
                BROKER_USERNAME=${MQTT_USERNAME:-}
                BROKER_PASSWORD=${MQTT_PASSWORD:-}
                shift
                ;;
            --simulation) MODE=simulation; MATTER= ;;
            --esphome) MODE=esphome; MATTER= ;;
            --matter) MATTER=local; case $MODE in simulation | esphome) MODE=matter ;; esac ;;
            --matter-server) MATTER=$2; case $MODE in simulation | esphome) MODE=matter ;; esac; shift ;;
            --no-matter) MATTER= ;;
            --no-zigbee) [ "$MODE" = esphome ] || MODE=matter ;;
            --archive) ARCHIVE=$2; shift ;;
            # Options internes : la mise à jour confie la suite à la nouvelle version.
            # Leurs noms français viennent de la première version de genkanoctl.
            --package | --paquet) PACKAGE=$2; shift ;;
            --published) CHECKOUT= ;;
            --if-newer | --si-nouveau) ONLY_IF_NEWER=1 ;;
            --purge) PURGE=1 ;;
            --yes | --oui) YES=1 ;;
            *) die "option inconnue : $1 (« help » les liste)" ;;
        esac
        shift
    done
    [ "$MODE" != matter ] || [ -n "$MATTER" ] ||
        die "il ne reste rien à relier : ajouter --matter, --coordinator, --broker, --esphome ou --simulation"
    case $MATTER in
        *[!A-Za-z0-9.:_-]* | :* | *: | *:*:* | -*) die "serveur Matter invalide : $MATTER (par exemple pi.local:5580)" ;;
    esac
    # Le type d'une ancienne clé ne vaut pas pour une nouvelle.
    if [ -n "$new_coordinator" ] && [ -z "$new_adapter" ]; then ADAPTER=; fi
    case $ADDRESS in
        *[!0-9.:]* | :* | *: | *:*:*) die "adresse invalide : $ADDRESS (par exemple 0.0.0.0:8420)" ;;
        *:*) ;;
        *) die "il manque le port dans l'adresse : $ADDRESS" ;;
    esac
    PORT=${ADDRESS##*:}
    HOST=${ADDRESS%:*}
    [ "$PORT" -ge 1024 ] && [ "$PORT" -le 65535 ] || die "le port doit être entre 1024 et 65535 : $PORT"
    case $ADAPTER in
        '' | zstack | ember | deconz | zigate | zboss | zoh) ;;
        *) die "adaptateur inconnu : $ADAPTER" ;;
    esac
}

# --- Clé Zigbee ---------------------------------------------------------------

# Une clé par ligne. Le nom by-id ne change pas quand on déplace la clé.
list_coordinators() {
    if [ "$OS" = macos ]; then
        # Zigbee2MQTT ne reconnaît une clé que sous son nom « tty ».
        set -- /dev/tty.usbserial* /dev/tty.usbmodem* /dev/tty.SLAB_USBtoUART* /dev/tty.wchusbserial*
    elif [ -d /dev/serial/by-id ]; then
        set -- /dev/serial/by-id/*
    else
        set -- /dev/ttyUSB* /dev/ttyACM*
    fi
    for port in "$@"; do
        [ ! -e "$port" ] || printf '%s\n' "$port"
    done
}

find_coordinator() {
    [ -z "$COORDINATOR" ] || return 0
    ports=$(list_coordinators)
    [ -n "$ports" ] || return 0
    if [ "$(printf '%s\n' "$ports" | wc -l)" -eq 1 ]; then
        COORDINATOR=$ports
    elif can_ask; then
        say "Plusieurs ports série sont branchés :"
        printf '%s\n' "$ports" | awk '{ print "  " NR ") " $0 }'
        ask "Numéro de la clé Zigbee (vide pour la choisir plus tard) :"
        case $answer in
            '' | *[!0-9]*) ;;
            *) COORDINATOR=$(printf '%s\n' "$ports" | sed -n "${answer}p") ;;
        esac
    fi
}

# Le fabricant et le modèle USB d'un port, par exemple 1a86:55d4.
usb_id() {
    if [ "$OS" = macos ]; then
        # macOS ne relie pas simplement un port à sa puce : ne conclure que s'il est seul.
        [ "$(list_coordinators | wc -l)" -eq 1 ] || return 0
        ! ioreg -p IOUSB -l -w 0 | grep -q '"idProduct" = 21972' || echo 1a86:55d4
        return
    fi
    folder=$(readlink -f "$SYSFS/class/tty/$(basename "$(readlink -f "$1")")/device" 2>/dev/null) || return 0
    # Selon le pilote, la puce est un à trois dossiers plus haut.
    while [ -n "$folder" ] && [ "$folder" != / ]; do
        if [ -f "$folder/idVendor" ]; then
            echo "$(cat "$folder/idVendor"):$(cat "$folder/idProduct")"
            return
        fi
        folder=$(dirname "$folder")
    done
}

# Zigbee2MQTT reconnaît une clé à sa puce USB et à son nom. Les copies de la Sonoff
# ZBDongle-E ont la même puce, mais pas toujours le nom : le type est alors donné ici.
find_adapter() {
    case $COORDINATOR in /dev/*) ;; *) return 0 ;; esac
    [ -z "$ADAPTER" ] && [ -e "$COORDINATOR" ] || return 0
    case $(usb_id "$COORDINATOR") in 1a86:55d4) ADAPTER=ember ;; esac
}

check_coordinator() {
    case $COORDINATOR in
        '') ;;
        tcp://*) [ -n "$ADAPTER" ] || die "une clé Zigbee en réseau demande aussi --adapter" ;;
        mdns://*) ;;
        /dev/*) [ -e "$COORDINATOR" ] || note "$COORDINATOR n'est pas branché en ce moment" ;;
        *) die "clé Zigbee invalide : $COORDINATOR (/dev/..., tcp://hôte:port ou mdns://nom)" ;;
    esac
}

# Donne au service le droit d'ouvrir la clé, par le groupe qui la possède.
allow_coordinator() {
    [ "$OS" = linux ] && [ -e "$COORDINATOR" ] || return 0
    group=$(stat -L -c %G "$COORDINATOR")
    case $group in
        root | UNKNOWN) note "$COORDINATOR n'appartient à aucun groupe : Zigbee2MQTT ne pourra peut-être pas l'ouvrir" ;;
        *) if has usermod; then usermod -a -G "$group" "$ZIGBEE_USER"; else addgroup "$ZIGBEE_USER" "$group"; fi ;;
    esac
}

# --- Vérifications ------------------------------------------------------------

version_at_least() {
    printf '%s %s\n' "$1" "$2" | awk '{
        split($1, a, "."); split($2, b, ".")
        exit !(a[1] > b[1] || (a[1] == b[1] && a[2] >= b[2]))
    }'
}

# D'où vient le programme : archive donnée, dossier de sources, ou GitHub.
detect_origin() {
    ORIGIN=github
    if [ -n "$PACKAGE" ]; then
        ORIGIN=package
    elif [ -n "$ARCHIVE" ]; then
        [ -f "$ARCHIVE" ] || die "archive introuvable : $ARCHIVE"
        ORIGIN=archive
        CHECKOUT=
    elif [ -f "$0" ]; then
        here=$(dirname "$(readlink -f "$0")")
        if [ -f "$here/package.sh" ] && [ -f "$here/../Cargo.toml" ]; then
            CHECKOUT=$(dirname "$here")
        elif [ -f "$here/VERSION" ]; then
            # Nouveaux réglages : la version installée reste en place.
            ORIGIN=package
            PACKAGE=$here
        fi
    fi
    [ "$ORIGIN" != github ] || [ -z "$CHECKOUT" ] || ORIGIN=sources
}

# Zigbee2MQTT et le serveur Matter sont des programmes Node.js.
needs_node() { [ "$MODE" = zigbee ] || [ "$MATTER" = local ]; }

installed_version() { cat "$OPT/current/VERSION" 2>/dev/null || true; }

# Remplit MISSING avec les paquets absents.
check_dependencies() {
    MISSING=
    require curl curl
    require tar tar
    require gzip gzip
    if [ "$MANAGER" = apk ] && [ ! -e /var/log/messages ] && [ ! -e /etc/init.d/syslog ]; then
        todo "syslog, pour le journal, à installer avec apk"
        MISSING="$MISSING busybox-openrc"
    fi
    if [ "$MODE" = zigbee ]; then
        require mosquitto mosquitto
    fi
    if needs_node; then
        if [ "$MANAGER" = apk ]; then
            # Node.js ne publie pas de version pour toutes les Alpine.
            require node nodejs
            require npm npm
        elif [ -x "$OPT/node/$NODE_VERSION/bin/node" ]; then
            ok "Node.js $NODE_VERSION, réservé à Genkano"
        else
            todo "Node.js $NODE_VERSION, réservé à Genkano, à télécharger"
        fi
    fi
    [ "$ORIGIN" = sources ] || return 0
    require git git
    if ! has cc; then
        case $MANAGER in
            apt-get) require cc gcc libc6-dev ;;
            apk) require cc gcc musl-dev ;;
            brew) die "outils de compilation absents. Lancer « xcode-select --install », puis recommencer." ;;
            *) require cc gcc ;;
        esac
    fi
    # Un autre compte que root n'a pas forcément les mêmes programmes.
    builder=$(owner_of "$CHECKOUT/Cargo.toml")
    rust=$(user_shell "$builder" 'cargo --version' | awk '{ print $2 }')
    # Les extensions livrées demandent une cible que rustup sait ajouter.
    # shellcheck disable=SC2016
    wasm=$(user_shell "$builder" '[ ! -d "$(rustc --print sysroot)/lib/rustlib/wasm32-wasip2" ] && ! command -v rustup || echo oui')
    if [ -n "$rust" ] && [ -n "$wasm" ] && version_at_least "$rust" "$RUST_MINIMUM"; then
        ok "Rust $rust"
        BUILD_RUST=
    else
        todo "Rust, dans target/outils, à télécharger"
        BUILD_RUST=1
    fi
    node=$(user_shell "$builder" 'node --version' | tr -d v)
    if [ -n "$node" ] && version_at_least "$node" 22.12; then
        ok "Node.js $node, pour compiler l'interface"
        BUILD_NODE=
    elif [ "$MANAGER" = apk ]; then
        require node nodejs
        require npm npm
        BUILD_NODE=
    else
        todo "Node.js $NODE_VERSION, dans target/outils, à télécharger"
        BUILD_NODE=1
    fi
}

# Le résultat d'une commande dans l'environnement habituel d'un compte.
# Un « . » sur un fichier absent arrêterait le shell.
user_shell() {
    as_user "$1" sh -c "[ ! -f \"\$HOME/.cargo/env\" ] || . \"\$HOME/.cargo/env\"; $2" 2>/dev/null || true
}

# require COMMANDE PAQUET...
require() {
    if has "$1"; then
        ok "$1"
        return
    fi
    todo "$1, à installer avec ${MANAGER:-?}"
    shift
    MISSING="$MISSING $*"
}

check_machine() {
    ok "$SYSTEM, $ARCH"
    [ -n "$INIT" ] || die "ni systemd ni OpenRC n'est en marche. Sous WSL, ajouter « systemd=true » sous « [boot] » dans /etc/wsl.conf."
    ok "services gérés par $INIT"
    case $ORIGIN in sources) needed=4000 ;; *) needed=700 ;; esac
    [ "$MATTER" != local ] || needed=$((needed + 300))
    folder=$OPT
    while [ ! -d "$folder" ]; do folder=$(dirname "$folder"); done
    free=$(df -Pm "$folder" | awk 'NR == 2 { print $4 }')
    if [ "$ORIGIN" = sources ]; then
        source_free=$(df -Pm "$CHECKOUT" | awk 'NR == 2 { print $4 }')
        [ "$source_free" -ge "$free" ] || free=$source_free
    fi
    [ "$free" -ge "$needed" ] || die "il faut $needed Mo libres sur le disque, il en reste $free"
    ok "$free Mo libres"
    if [ ! -d "$OPT/current" ]; then
        ! port_used "$PORT" || die "le port $PORT est déjà utilisé, en choisir un autre avec --address"
        [ "$MODE" != zigbee ] || ! port_used "$MQTT_PORT" || die "le port $MQTT_PORT est déjà utilisé"
        [ "$MODE" != zigbee ] || ! foreign_zigbee2mqtt || die "un Zigbee2MQTT est déjà installé, et une clé Zigbee ne se partage pas.
Pour l'utiliser, relancer avec --broker localhost:1883, et son compte dans MQTT_USERNAME et MQTT_PASSWORD."
    fi
    [ "$MATTER" != local ] || service_known "$ID-matter" || ! port_used "$MATTER_PORT" ||
        die "le port $MATTER_PORT est déjà utilisé"
}

port_used() {
    has curl || return 1
    code=0
    curl -s -o /dev/null --noproxy '*' --max-time 2 "http://127.0.0.1:$1" || code=$?
    [ "$code" -ne 7 ]
}

# Le serveur Matter s'arrête aussitôt sur un noyau sans IPv6.
has_ipv6() { [ "$OS" != linux ] || [ -e /proc/net/if_inet6 ]; }

# Les appareils Matter se joignent par l'adresse IPv6 d'une carte réseau. Ce
# fichier du noyau a toujours une taille nulle : il faut le lire.
has_ipv6_address() { [ "$OS" != linux ] || grep -qv ' lo$' /proc/net/if_inet6 2>/dev/null; }

foreign_zigbee2mqtt() { [ -d /opt/zigbee2mqtt ] || [ -f /etc/systemd/system/zigbee2mqtt.service ]; }

describe_plan() {
    case $MODE in
        simulation) ok "maison simulée, sans Zigbee ni Matter" ;;
        matter) ok "sans Zigbee" ;;
        esphome) ok "appareils ESPHome seulement, à ajouter dans l'interface" ;;
        courtier) ok "Zigbee2MQTT existant, par le courtier $BROKER" ;;
        zigbee)
            check_coordinator
            if [ -n "$COORDINATOR" ]; then
                ok "clé Zigbee : $COORDINATOR${ADAPTER:+, de type $ADAPTER}"
            else
                note "aucune clé Zigbee choisie : Zigbee2MQTT attendra « genkanoctl coordinator »"
            fi
            ;;
    esac
    case $MATTER in
        '') ;;
        local)
            ok "serveur Matter sur cette machine"
            if ! has_ipv6; then
                note "IPv6 est désactivé sur cette machine : le serveur Matter ne démarrera pas sans lui"
            elif ! has_ipv6_address; then
                note "cette machine n'a aucune adresse IPv6 : le serveur Matter ne trouvera pas d'appareil"
            fi
            ;;
        *) ok "serveur Matter existant : $MATTER" ;;
    esac
    case $ORIGIN in
        sources) ok "programme compilé depuis $CHECKOUT" ;;
        archive) ok "programme de l'archive $ARCHIVE" ;;
        github) ok "dernière version publiée sur GitHub" ;;
    esac
    ok "adresse d'écoute : $ADDRESS"
}

# --- Téléchargements ----------------------------------------------------------

sha256_of() { if has sha256sum; then sha256sum "$1"; else shasum -a 256 "$1"; fi | awk '{ print $1 }'; }

# Installe le Node.js officiel dans DOSSIER.
fetch_node() {
    [ ! -x "$1/bin/node" ] || return 0
    system=$OS
    [ "$system" != macos ] || system=darwin
    name=node-v$NODE_VERSION-$system-$ARCH
    say "Téléchargement de Node.js $NODE_VERSION"
    curl -fsSL -o "$WORK/node.tar.gz" "https://nodejs.org/dist/v$NODE_VERSION/$name.tar.gz"
    eval "expected=\$NODE_SHA256_${system}_$ARCH"
    # shellcheck disable=SC2154
    [ "$(sha256_of "$WORK/node.tar.gz")" = "$expected" ] || die "l'empreinte de Node.js ne correspond pas"
    rm -rf "$1.nouveau"
    mkdir -p "$1.nouveau"
    tar -xzf "$WORK/node.tar.gz" -C "$1.nouveau" --strip-components 1
    mv "$1.nouveau" "$1"
    rm "$WORK/node.tar.gz"
}

# github ADRESSE TYPE FICHIER. Le jeton passe par l'entrée, invisible des autres comptes.
github() {
    if [ -n "$TOKEN" ]; then printf 'header = "Authorization: Bearer %s"\n' "$TOKEN"; fi |
        curl -fsSL -K - -H "Accept: $2" -o "$3" "$1"
}

find_token() {
    TOKEN=${GITHUB_TOKEN:-}
    [ -n "$TOKEN" ] || TOKEN=$(user_shell "${SUDO_USER:-$(id -un)}" 'gh auth token')
}

# Une valeur par ligne, pour se passer d'un lecteur de JSON.
# shellcheck disable=SC2020
json_lines() { tr ',{' '\n\n' <"$WORK/release.json"; }

find_release() {
    find_token
    github "$API/repos/$REPOSITORY/releases/latest" application/vnd.github+json "$WORK/release.json" ||
        die "aucune version publiée trouvée : vérifier la connexion à Internet, ou réessayer plus tard."
    RELEASE=$(json_lines | sed -n 's/^ *"tag_name": *"v\{0,1\}\([^"]*\)".*/\1/p' | head -n 1)
    [ -n "$RELEASE" ] || die "réponse de GitHub illisible"
}

# L'adresse d'un fichier de la version trouvée par find_release.
asset_url() {
    json_lines | awk -F'"' -v wanted="$1" '
        $2 == "url" && $4 ~ /\/releases\/assets\// { url = $4 }
        $2 == "name" && $4 == wanted { print url; exit }'
}

fetch_release() {
    archive=genkano-$OS-$ARCH.tar.gz
    url=$(asset_url "$archive")
    if [ -z "$url" ]; then
        # Jusqu'à la 0.1.3, les archives portent l'ancien nom.
        archive=rusty-home-$OS-$ARCH.tar.gz
        url=$(asset_url "$archive")
    fi
    sums=$(asset_url SHA256SUMS)
    [ -n "$url" ] && [ -n "$sums" ] || die "la version $RELEASE n'a pas d'archive pour cette machine ($OS-$ARCH)"
    say "Téléchargement de Genkano $RELEASE"
    github "$url" application/octet-stream "$WORK/$archive"
    github "$sums" application/octet-stream "$WORK/SHA256SUMS"
    expected=$(awk -v name="$archive" '$2 == name { print $1 }' "$WORK/SHA256SUMS")
    [ -n "$expected" ] && [ "$(sha256_of "$WORK/$archive")" = "$expected" ] ||
        die "l'empreinte de l'archive ne correspond pas"
    unpack "$WORK/$archive"
}

unpack() {
    mkdir -p "$WORK/archive"
    tar -xzf "$1" -C "$WORK/archive"
    PACKAGE=$WORK/archive/genkano
    [ -d "$PACKAGE" ] || PACKAGE=$WORK/archive/rusty-home
    [ -f "$PACKAGE/VERSION" ] && [ -f "$PACKAGE/install.sh" ] || die "ce n'est pas une archive de Genkano : $1"
}

build() {
    builder=$(owner_of "$CHECKOUT/Cargo.toml")
    tools=$CHECKOUT/target/outils
    as_user "$builder" mkdir -p "$tools"
    if [ -n "$BUILD_NODE" ]; then
        fetch_node "$tools/node"
        chown -R "$builder" "$tools/node"
    fi
    if [ -n "$BUILD_RUST" ]; then
        say "Téléchargement de Rust"
        curl --proto '=https' --tlsv1.2 -fsSL -o "$WORK/rustup.sh" https://sh.rustup.rs
        chmod 755 "$WORK"
        quietly as_user "$builder" env "CARGO_HOME=$tools/cargo" "RUSTUP_HOME=$tools/rustup" "TMPDIR=$tools" \
            sh "$WORK/rustup.sh" -y -q --profile minimal --default-toolchain stable --no-modify-path
    fi
    # Compter 1 Go par compilation en parallèle évite de saturer un Raspberry Pi.
    if [ "$OS" = macos ]; then
        memory=$(($(sysctl -n hw.memsize) / 1073741824))
        cores=$(sysctl -n hw.ncpu)
    else
        memory=$(awk '/^MemTotal/ { print int($2 / 1000000) }' /proc/meminfo)
        cores=$(getconf _NPROCESSORS_ONLN)
    fi
    [ "$memory" -ge 1 ] || memory=1
    [ "$cores" -le "$memory" ] || cores=$memory
    say "Compilation de Genkano, plusieurs minutes sur une petite machine"
    # shellcheck disable=SC2016
    as_user "$builder" env "CARGO_BUILD_JOBS=$cores" "tools=$tools" "BUILD_RUST=$BUILD_RUST" sh -c '
        [ ! -f "$HOME/.cargo/env" ] || . "$HOME/.cargo/env"
        if [ -n "$BUILD_RUST" ]; then
            export CARGO_HOME="$tools/cargo" RUSTUP_HOME="$tools/rustup"
            PATH=$tools/cargo/bin:$PATH
        fi
        PATH=$tools/node/bin:$PATH exec sh "$0" --output "$1"
    ' "$CHECKOUT/installer/package.sh" "$CHECKOUT/target/paquet"
    unpack "$CHECKOUT/target/paquet/genkano-$OS-$ARCH.tar.gz"
}

obtain_package() {
    case $ORIGIN in
        package) ;;
        archive) unpack "$ARCHIVE" ;;
        sources) build ;;
        github)
            find_release
            fetch_release
            ;;
    esac
    VERSION=$(cat "$PACKAGE/VERSION")
}

# --- Mise en place ------------------------------------------------------------

# Le profil AppArmor d'Ubuntu ne laisse Mosquitto lire que son dossier. D'autres
# systèmes, comme openSUSE, ferment ce dossier au compte de Genkano.
choose_mqtt_folder() {
    [ "$OS" = linux ] || return 0
    [ -z "$(find /etc/mosquitto -prune -perm -005 2>/dev/null)" ] || MQTT_CONFIG=/etc/mosquitto
}

create_user() {
    [ "$OS" = linux ] || return 0
    ! id "$1" >/dev/null 2>&1 || return 0
    if has useradd; then
        useradd --system --user-group --no-create-home --home-dir "$VAR" --shell /bin/false "$1"
    else
        addgroup -S "$1"
        adduser -S -D -H -h "$VAR" -s /bin/false -G "$1" "$1"
    fi
}

# Copie la nouvelle version à côté de l'actuelle, qui tourne encore.
place_version() {
    NEW=$OPT/versions/$VERSION-$STAMP
    mkdir -p "$OPT/versions"
    cp -R "$PACKAGE/." "$NEW"
    chown -R 0:0 "$NEW"
    # Mieux vaut échouer ici que devant une maison arrêtée.
    if ! "$NEW/genkano" --version >/dev/null; then
        rm -rf "$NEW"
        die "le programme ne fonctionne pas sur cette machine"
    fi
    needs_node || return 0

    if [ "$MANAGER" = apk ]; then
        node=$(command -v node)
        # Le serveur Matter refuse un Node.js plus ancien.
        if [ "$MATTER" = local ] && ! version_at_least "$("$node" --version | tr -d v)" 22.13; then
            rm -rf "$NEW"
            die "le Node.js de cette version d'Alpine est trop ancien, il faut la 22.13 ou plus"
        fi
    else
        fetch_node "$OPT/node/$NODE_VERSION"
        node=$OPT/node/$NODE_VERSION/bin/node
    fi
    rm -f "$NEW/node"
    ln -s "$node" "$NEW/node"
    [ "$MODE" != zigbee ] || place_program zigbee2mqtt "de Zigbee2MQTT"
    [ "$MATTER" != local ] || place_program matter-server "du serveur Matter"
}

# place_program DOSSIER NOM : un programme Node.js, installé une seule fois par
# version, à partir des empreintes du dépôt.
place_program() {
    program=$OPT/$1/$(sha256_of "$NEW/$1/package-lock.json" | cut -c 1-16)
    if [ ! -d "$program" ]; then
        say "Installation $2"
        rm -rf "$program.nouveau"
        mkdir -p "$program.nouveau"
        cp "$NEW/$1/package.json" "$NEW/$1/package-lock.json" "$program.nouveau/"
        (
            cd "$program.nouveau"
            PATH=$(dirname "$node"):$PATH
            quietly npm ci --omit=dev --ignore-scripts --no-audit --no-fund --loglevel=error --cache "$WORK/npm"
        )
        mv "$program.nouveau" "$program"
    fi
    rm -rf "${NEW:?}/$1"
    ln -s "$program" "$NEW/$1"
}

# private FICHIER GROUPE : lisible par root et ce groupe seulement.
private() {
    chown "root:$2" "$1"
    chmod 640 "$1"
}

group_of() { id -gn "$1"; }

write_configuration() {
    mkdir -p "$VAR/serveur" "$VAR/copies" "$VAR/journaux" "$BACKUPS"
    chown "$SERVER_USER" "$VAR/serveur" "$VAR/copies"
    # Root y crée les journaux : le serveur ne doit pas pouvoir y placer de lien.
    chown 0:0 "$VAR/journaux"
    chmod 700 "$VAR/serveur" "$VAR/copies" "$BACKUPS"
    if [ "$MODE" = zigbee ]; then
        mkdir -p "$VAR/zigbee"
        chown "$ZIGBEE_USER" "$VAR/zigbee"
        chmod 700 "$VAR/zigbee"
        [ -n "$LOCAL_PASSWORD" ] || LOCAL_PASSWORD=$(od -An -N24 -tx1 /dev/urandom | tr -d ' \n')
    fi
    if [ "$MATTER" = local ]; then
        mkdir -p "$VAR/matter"
        chown "$MATTER_USER" "$VAR/matter"
        chmod 700 "$VAR/matter"
    fi
    save_settings
    if [ "$INIT" = openrc ] && [ ! -e /var/log/messages ]; then
        # Le journal passe par syslog, qui garde une taille limitée.
        rc-update add syslog boot >/dev/null
        rc-service syslog start
    fi
    write_server_script
    write_update_watch
    write_journal_reader
    writable=$VAR/copies
    ! watches_updates || writable="$writable $UPDATES/request"
    write_service "$ID" "Genkano" "$SERVER_USER" "$VAR/serveur" "${ZIGBEE_AFTER:-}" "$writable"
    if [ "$MODE" = zigbee ]; then
        write_mqtt
        write_zigbee
    fi
    [ "$MATTER" != local ] || write_matter
}

write_server_script() {
    set -- --address "$ADDRESS" --interface "$OPT/current/ui" --extensions "$OPT/current/extensions"
    username=
    password=
    case $MODE in
        zigbee)
            username=$ID
            password=$LOCAL_PASSWORD
            set -- "$@" --zigbee2mqtt "127.0.0.1:$MQTT_PORT"
            ;;
        courtier)
            username=$BROKER_USERNAME
            password=$BROKER_PASSWORD
            set -- "$@" --zigbee2mqtt "$BROKER"
            ;;
        esphome) set -- "$@" --esphome ;;
    esac
    case $MATTER in
        '') ;;
        local) set -- "$@" --matter "127.0.0.1:$MATTER_PORT" ;;
        *) set -- "$@" --matter "$MATTER" ;;
    esac
    [ "$MODE" = simulation ] ||
        set -- "$@" --data "$VAR/serveur/$ID.db" --backups "$VAR/copies" --code-file "$VAR/serveur/code"
    ! watches_updates || set -- "$@" --updates "$UPDATES" --journal "$JOURNAL"
    file=$ETC/$ID.sh
    (
        umask 077
        {
            say "# Écrit par genkanoctl. Changer les réglages avec « genkanoctl install »."
            if [ -n "$username" ]; then
                say "export MQTT_USERNAME=$(quote "$username") MQTT_PASSWORD=$(quote "$password")"
            fi
            printf 'exec %s' "$OPT/current/genkano"
            for value in "$@"; do printf ' %s' "$(quote "$value")"; done
            echo
        } >"$file"
    )
    private "$file" "$(group_of "$SERVER_USER")"
}

write_mqtt() {
    group=$(group_of "$ZIGBEE_USER")
    mkdir -p "$MQTT_CONFIG"
    cat >"$MQTT_CONFIG/$ID.conf" <<EOF
# Écrit par genkanoctl.
listener $MQTT_PORT 127.0.0.1
allow_anonymous false
password_file $MQTT_CONFIG/$ID.passwd
persistence false
set_tcp_nodelay true
log_dest stdout
EOF
    rm -f "$MQTT_CONFIG/$ID.passwd"
    (umask 077 && echo "$ID:$LOCAL_PASSWORD" >"$MQTT_CONFIG/$ID.passwd")
    # Remplace le mot de passe par son empreinte, sans le montrer dans la liste des programmes.
    mosquitto_passwd -U "$MQTT_CONFIG/$ID.passwd"
    # Mosquitto n'accepte ce fichier que s'il appartient au compte qui le lance.
    chown "$ZIGBEE_USER:$group" "$MQTT_CONFIG/$ID.passwd"
    say "exec $(command -v mosquitto) -c $MQTT_CONFIG/$ID.conf" >"$ETC/$ID-mqtt.sh"
    write_service "$ID-mqtt" "Courtier MQTT de Genkano" "$ZIGBEE_USER" "$VAR/zigbee"
}

write_zigbee() {
    configuration=$VAR/zigbee/configuration.yaml
    # Ensuite, ce fichier appartient à Zigbee2MQTT : il contient la clé du réseau et les appareils.
    if [ ! -f "$configuration" ]; then
        # Un lien laissé là ferait écrire root ailleurs.
        rm -f "$configuration"
        (
            umask 077
            cat >"$configuration" <<EOF
version: 5
mqtt:
  base_topic: zigbee2mqtt
  server: mqtt://127.0.0.1:$MQTT_PORT
serial: {}
frontend:
  enabled: false
homeassistant:
  enabled: false
availability:
  enabled: true
advanced:
  network_key: GENERATE
  pan_id: GENERATE
  ext_pan_id: GENERATE
  log_output:
    - console
  log_namespaced_levels:
    z2m:mqtt: warning
EOF
        )
        chown "$ZIGBEE_USER" "$configuration"
    fi
    file=$ETC/$ID-zigbee.sh
    # Sans réglage, Zigbee2MQTT garde le type de la clé précédente dans son fichier.
    if [ -z "$ADAPTER" ] && grep -q '^  adapter:' "$configuration"; then
        sed '/^serial:/,/^[^ ]/{/^  adapter:/d;}' "$configuration" >"$WORK/configuration.yaml"
        cat "$WORK/configuration.yaml" >"$configuration"
    fi
    (
        umask 077
        cat >"$file" <<EOF
# Écrit par genkanoctl.
export NODE_ENV=production
export ZIGBEE2MQTT_DATA=$VAR/zigbee
export Z2M_ONBOARD_NO_SERVER=1
export ZIGBEE2MQTT_CONFIG_MQTT_SERVER=mqtt://127.0.0.1:$MQTT_PORT
export ZIGBEE2MQTT_CONFIG_MQTT_USER=$ID
export ZIGBEE2MQTT_CONFIG_MQTT_PASSWORD=$LOCAL_PASSWORD
port=$(quote "$COORDINATOR")
# Zigbee2MQTT ne reconnaît une clé que sous son vrai nom, comme /dev/ttyUSB0.
case \$port in /dev/serial/*) [ ! -e "\$port" ] || port=\$(readlink -f "\$port") ;; esac
export ZIGBEE2MQTT_CONFIG_SERIAL_PORT="\$port"
${ADAPTER:+export ZIGBEE2MQTT_CONFIG_SERIAL_ADAPTER=$ADAPTER}
cd $OPT/current/zigbee2mqtt/node_modules/zigbee2mqtt
exec $OPT/current/node index.js
EOF
    )
    private "$file" "$(group_of "$ZIGBEE_USER")"
    write_service "$ID-zigbee" "Zigbee2MQTT de Genkano" "$ZIGBEE_USER" "$VAR/zigbee" "$ID-mqtt"
}

# Ce serveur n'a pas de mot de passe : il n'écoute que cette machine.
write_matter() {
    file=$ETC/$ID-matter.sh
    cat >"$file" <<EOF
# Écrit par genkanoctl.
export NODE_ENV=production
cd $OPT/current/matter-server/node_modules/matter-server
exec $OPT/current/node dist/esm/MatterServer.js --listen-address 127.0.0.1 --port $MATTER_PORT \\
    --storage-path $VAR/matter --default-fabric-label "Genkano" --disable-dashboard --disable-ota --log-level notice
EOF
    private "$file" "$(group_of "$MATTER_USER")"
    write_service "$ID-matter" "Serveur Matter de Genkano" "$MATTER_USER" "$VAR/matter"
}

# --- Bascule ------------------------------------------------------------------

# zigbee_state DOSSIER : ce qui change le comportement de Zigbee2MQTT ou du courtier.
zigbee_state() {
    readlink "$1/zigbee2mqtt" 2>/dev/null || true
    readlink "$1/node" 2>/dev/null || true
    cat "$ETC/$ID-zigbee.sh" "$MQTT_CONFIG/$ID.conf" 2>/dev/null || true
}

# matter_state DOSSIER : de même pour le serveur Matter.
matter_state() {
    readlink "$1/matter-server" 2>/dev/null || true
    readlink "$1/node" 2>/dev/null || true
    cat "$ETC/$ID-matter.sh" 2>/dev/null || true
}

switch_to() {
    ln -s "$1" "$OPT/current.nouveau"
    # « mv » suivrait le lien actuel vers son dossier.
    rm -f "$OPT/current"
    mv "$OPT/current.nouveau" "$OPT/current"
}

start_all() {
    if [ "$MODE" = zigbee ]; then
        if [ -n "$RESTART_ZIGBEE" ] || ! service_active "$ID-mqtt"; then
            service_start "$ID-mqtt"
        fi
        if [ -n "$COORDINATOR" ] && { [ -n "$RESTART_ZIGBEE" ] || ! service_active "$ID-zigbee"; }; then
            service_start "$ID-zigbee"
        fi
    fi
    if [ "$MATTER" = local ] && { [ -n "$RESTART_MATTER" ] || ! service_active "$ID-matter"; }; then
        service_start "$ID-matter"
    fi
    service_start "$ID"
}

# La dernière ligne de démarrage du journal, et le journal depuis cette ligne.
zigbee_start_line() { service_log "$ID-zigbee" 500 2>/dev/null | grep 'Starting Zigbee2MQTT' | tail -n 1 || true; }
zigbee_last_run() {
    service_log "$ID-zigbee" 500 2>/dev/null |
        awk '/Starting Zigbee2MQTT with/ { text = "" } { text = text $0 "\n" } END { printf "%s", text }'
}

# explain_zigbee LIGNE : attend que Zigbee2MQTT parle à la clé, ou dit pourquoi il n'y arrive pas.
# LIGNE est la ligne de démarrage d'avant, pour ne pas lire un ancien échec.
explain_zigbee() {
    say "Connexion à la clé Zigbee"
    tries=0
    while [ "$tries" -lt 60 ]; do
        tries=$((tries + 1))
        sleep 1
        line=$(zigbee_start_line)
        [ -n "$line" ] && [ "$line" != "$1" ] || continue
        run=$(zigbee_last_run)
        case $run in
            *"zigbee-herdsman started"*)
                ok "la clé Zigbee répond"
                return
                ;;
            *"Failed to start zigbee-herdsman"*)
                # La raison s'écrit un peu après, et le service attend 5 secondes avant de recommencer.
                for _ in 1 2 3 4; do
                    sleep 1
                    run=$(zigbee_last_run)
                    case $run in
                        *"EZSP protocol version"* | *"USB adapter discovery error"* | *"ermission denied"*) break ;;
                    esac
                done
                break
                ;;
        esac
    done
    case ${run:-} in
        *"EZSP protocol version"*"is not supported"*)
            note "la clé Zigbee répond, mais son micrologiciel est trop ancien pour Zigbee2MQTT : il faut EmberZNet 7.4 ou plus."
            say "    Avant de le changer, vérifier le modèle exact : un mauvais fichier peut rendre la clé inutilisable."
            say "    https://www.zigbee2mqtt.io/guide/adapters/emberznet.html"
            ;;
        *"USB adapter discovery error"*)
            note "Zigbee2MQTT ne reconnaît pas cette clé. Donner son type : genkanoctl coordinator $COORDINATOR --adapter TYPE"
            ;;
        *"ermission denied"*) note "le compte $ZIGBEE_USER n'a pas le droit d'ouvrir $COORDINATOR" ;;
        *) note "la clé Zigbee ne répond pas. La débrancher 30 secondes, puis la rebrancher. Si cela continue, vérifier son type avec --adapter." ;;
    esac
    say "    Détails : genkanoctl logs $ID-zigbee"
}

# Attend que le serveur Matter écoute, ou dit pourquoi il n'y arrive pas.
explain_matter() {
    say "Démarrage du serveur Matter"
    tries=0
    while [ "$tries" -lt 60 ]; do
        if port_used "$MATTER_PORT"; then
            ok "le serveur Matter répond"
            return
        fi
        # Sans IPv6, attendre ne change rien.
        has_ipv6 || break
        tries=$((tries + 1))
        sleep 1
    done
    if has_ipv6; then
        note "le serveur Matter ne répond pas"
    else
        note "le serveur Matter ne démarre pas : il lui faut IPv6, désactivé sur cette machine"
    fi
    say "    Détails : genkanoctl logs $ID-matter"
}

# Le serveur répond-il ? Le certificat est le nôtre, et l'adresse est locale.
healthy() {
    host=$HOST
    [ "$host" != 0.0.0.0 ] || host=127.0.0.1
    curl -ks -o /dev/null --noproxy '*' --max-time 3 "https://$host:$PORT/api/v1/session" ||
        curl -fs -o /dev/null --noproxy '*' --max-time 3 "http://$host:$PORT/api/v1/session"
}

wait_healthy() {
    tries=0
    until healthy; do
        tries=$((tries + 1))
        [ "$tries" -lt 30 ] || return 1
        sleep 1
    done
    # Un service qui redémarre en boucle peut répondre une fois.
    sleep 2
    healthy && service_active "$ID"
}

save_copy() {
    COPY=$BACKUPS/$STAMP
    # Renommée à la fin : une copie incomplète ne sera jamais restaurée.
    mkdir "$COPY.partiel" &&
        cp -Rp "$VAR/serveur" "$COPY.partiel/serveur" &&
        { [ -z "$RESTART_ZIGBEE" ] || [ ! -d "$VAR/zigbee" ] || cp -Rp "$VAR/zigbee" "$COPY.partiel/zigbee"; } &&
        { [ -z "$RESTART_MATTER" ] || [ ! -d "$VAR/matter" ] || cp -Rp "$VAR/matter" "$COPY.partiel/matter"; } &&
        mv "$COPY.partiel" "$COPY"
}

restore_copy() {
    for name in serveur zigbee matter; do
        [ -d "$COPY/$name" ] || continue
        rm -rf "${VAR:?}/$name"
        cp -Rp "$COPY/$name" "$VAR/$name"
    done
}

# roll_back RAISON : remet la version précédente, ses réglages et ses données.
roll_back() {
    note "$1"
    service_log "$ID" 15 >&2 || true
    service_stop "$ID"
    if [ -z "$PREVIOUS" ]; then
        service_remove "$ID"
        rm -f "$OPT/current"
        die "l'installation a échoué. Les messages ci-dessus disent pourquoi."
    fi
    step "Retour à la version précédente"
    if [ -n "$RESTART_ZIGBEE" ]; then
        service_stop "$ID-zigbee"
        service_stop "$ID-mqtt"
    fi
    [ -z "$RESTART_MATTER" ] || service_stop "$ID-matter"
    switch_to "$PREVIOUS"
    restore_copy
    cp -p "$WORK/reglages/"* "$ETC/"
    # Un nouveau mode a pu ajouter des services : revenir à ceux des anciens réglages.
    load_settings
    PORT=${ADDRESS##*:}
    HOST=${ADDRESS%:*}
    [ "$MODE" != zigbee ] || write_mqtt
    remove_unused_services
    start_all
    wait_healthy || die "la version précédente ne répond pas non plus. Voir « genkanoctl logs »."
    rm -rf "$NEW"
    rm -rf "$COPY.partiel"
    die "$1. La version précédente est de nouveau en marche, avec ses données."
}

remove_unused_services() {
    if [ "$MODE" != zigbee ]; then
        service_remove "$ID-zigbee"
        service_remove "$ID-mqtt"
    fi
    [ "$MATTER" = local ] || service_remove "$ID-matter"
}

# Le format des données, écrit par SQLite au début du fichier.
data_format() { od -An -tu1 -j60 -N4 "$1/$ID.db" 2>/dev/null | tr -d ' '; }

# Retient la version d'avant, sauf si seuls les réglages ont changé.
remember_previous() {
    if [ -n "$PREVIOUS" ] && [ "$(cat "$PREVIOUS/VERSION")" != "$VERSION" ]; then
        forget_previous
        # Cette copie ne suit pas les autres : elle dure autant que cette version.
        if ! cp -Rp "$COPY" "$BACKUPS/avant-mise-a-jour"; then
            note "pas de place pour garder la version précédente"
            forget_previous
            return
        fi
        ln -sfn "$PREVIOUS" "$OPT/previous"
        restores=0
        [ "$(data_format "$COPY/serveur")" = "$(data_format "$VAR/serveur")" ] || restores=1
        mkdir -p "$UPDATES"
        printf 'version=%s\nrestores=%s\n' "$(cat "$PREVIOUS/VERSION")" "$restores" >"$UPDATES/previous"
        chmod 644 "$UPDATES/previous"
    fi
}

forget_previous() {
    rm -f "$OPT/previous" "$UPDATES/previous"
    rm -rf "$BACKUPS/avant-mise-a-jour"
}

# Garde la version précédente et les dernières sauvegardes.
prune() {
    for version in "$OPT"/versions/*; do
        [ "$version" = "$NEW" ] || [ "$version" = "$PREVIOUS" ] ||
            [ "$version" = "$(readlink "$OPT/previous" 2>/dev/null)" ] || rm -rf "$version"
    done
    for folder in "$OPT"/zigbee2mqtt/* "$OPT"/matter-server/* "$OPT"/node/*; do
        [ -e "$folder" ] || continue
        used=
        for version in "$OPT"/versions/*; do
            for link in zigbee2mqtt matter-server node; do
                case $(readlink "$version/$link" 2>/dev/null) in "$folder" | "$folder"/*) used=1 ;; esac
            done
        done
        [ -n "$used" ] || rm -rf "$folder"
    done
    # Les noms sont des dates : l'ordre alphabétique est celui du temps.
    count=0
    for copy in "$BACKUPS"/[0-9]*; do [ ! -d "$copy" ] || count=$((count + 1)); done
    for copy in "$BACKUPS"/[0-9]*; do
        [ "$count" -gt "$KEPT_BACKUPS" ] || break
        rm -rf "$copy"
        count=$((count - 1))
    done
}

# --- Commandes ----------------------------------------------------------------

cmd_install() {
    load_settings
    parse_options "$@"
    for name in genkano rusty-home; do
        [ ! -e "/usr/lib/systemd/system/$name.service" ] ||
            die "Genkano est déjà installé par son paquet Debian. Le retirer d'abord : sudo apt remove $name"
    done
    detect_origin
    # Une version identique ne vaut pas une coupure, sauf pour changer un réglage.
    if [ -n "$ONLY_IF_NEWER" ] && [ "$ORIGIN" = sources ]; then
        version=$(as_user "$(owner_of "$CHECKOUT/Cargo.toml")" sh "$CHECKOUT/installer/package.sh" --version-only)
        case $version in
            *.modifie) ;;
            "$(installed_version)")
                say "Genkano est à jour : $version"
                return
                ;;
        esac
    fi
    step "Vérifications"
    if [ "$MODE" = zigbee ]; then
        find_coordinator
        find_adapter
    fi
    check_machine
    check_dependencies
    describe_plan
    if [ ! -d "$OPT/current" ]; then confirm "Installer Genkano ?"; fi

    if [ -n "$MISSING" ]; then
        step "Installation des dépendances"
        # shellcheck disable=SC2086
        quietly install_packages $MISSING
        ok "installé :$MISSING"
        case $MISSING in
            *mosquitto*)
                # Le paquet lance son propre courtier, qui ne sert pas ici.
                if [ "$INIT" = systemd ]; then systemctl disable --quiet --now mosquitto 2>/dev/null || true; fi
                ;;
        esac
    fi
    step "Préparation de Genkano"
    advance prepare
    obtain_package
    create_user "$SERVER_USER"
    [ "$MODE" != zigbee ] || create_user "$ZIGBEE_USER"
    [ "$MATTER" != local ] || create_user "$MATTER_USER"
    place_version
    ok "Genkano $VERSION"

    step "Démarrage"
    PREVIOUS=$(readlink "$OPT/current" 2>/dev/null || true)
    line_before=$(zigbee_start_line)
    RESTART_ZIGBEE=
    RESTART_MATTER=
    choose_mqtt_folder
    before=$(zigbee_state "$OPT/current")
    matter_before=$(matter_state "$OPT/current")
    mkdir "$WORK/reglages"
    [ -z "$PREVIOUS" ] || cp -p "$ETC"/* "$WORK/reglages/"
    ZIGBEE_AFTER=
    [ "$MODE" != zigbee ] || ZIGBEE_AFTER=$ID-mqtt
    write_configuration
    [ "$MODE" != zigbee ] || [ -z "$COORDINATOR" ] || allow_coordinator
    [ -z "$PREVIOUS" ] || service_stop "$ID"
    # Le réseau Zigbee reste en marche quand rien ne change pour lui.
    if [ "$before" != "$(zigbee_state "$NEW")" ]; then
        RESTART_ZIGBEE=1
        service_stop "$ID-zigbee"
        service_stop "$ID-mqtt"
    fi
    if [ "$matter_before" != "$(matter_state "$NEW")" ]; then
        RESTART_MATTER=1
        service_stop "$ID-matter"
    fi
    advance backup
    [ -z "$PREVIOUS" ] || save_copy || roll_back "la sauvegarde a échoué"
    advance restart
    switch_to "$NEW"
    if ! { start_all && wait_healthy; }; then roll_back "la nouvelle version ne répond pas"; fi
    # Pas avant : un retour en arrière en aurait encore besoin.
    remove_unused_services
    mkdir -p "$(dirname "$CONTROL")"
    ln -sf "$OPT/current/install.sh" "$CONTROL"
    # L'ancienne commande reste, pour les habitudes et les scripts.
    [ "$ID" = genkano ] || ln -sf "$OPT/current/install.sh" "$OLD_CONTROL"
    [ ! -f "/etc/systemd/system/$ID-update.path" ] || systemctl enable --quiet --now "$ID-update.path"
    remember_previous
    prune
    ok "Genkano répond"
    if [ "$MODE" = zigbee ] && [ -n "$COORDINATOR" ] && [ -n "$RESTART_ZIGBEE" ]; then explain_zigbee "$line_before"; fi
    [ "$MATTER" != local ] || [ -z "$RESTART_MATTER" ] || explain_matter
    step "Genkano $VERSION est en marche"
    show_access
    warn_firewall
    [ "$MODE" != zigbee ] || [ -n "$COORDINATOR" ] ||
        note "brancher la clé Zigbee, puis lancer « genkanoctl coordinator »"
    say "  Pour la suite : genkanoctl help"
}

# Télécharge la version publiée, puis lui confie l'installation : un script lu
# dans un tube ne peut pas se relancer avec sudo.
install_from_pipe() {
    PACKAGE=
    for name in tar gzip; do has "$name" || die "$name est nécessaire : l'installer, puis recommencer"; done
    detect_system
    WORK=$(mktemp -d)
    trap 'rm -rf "$WORK"' EXIT
    trap 'exit 130' INT TERM
    find_release
    fetch_release
    sh "$PACKAGE/install.sh" install --package "$PACKAGE" --published "$@" </dev/null
}

cmd_check() {
    load_settings
    parse_options "$@"
    detect_origin
    YES=1
    if [ "$MODE" = zigbee ]; then
        find_coordinator
        find_adapter
    fi
    check_machine
    check_dependencies
    describe_plan
    # Sans être root, la clé montrée est celle qui est branchée, pas celle des réglages.
    if [ "$MODE" = zigbee ] && [ -n "$COORDINATOR" ] &&
        service_known "$ID-zigbee" && ! service_active "$ID-zigbee"; then
        note "Zigbee2MQTT est arrêté. Pour mettre cette clé en service : genkanoctl coordinator"
    fi
}

cmd_update() {
    [ -d "$OPT/current" ] || die "Genkano n'est pas installé"
    load_settings
    parse_options "$@"
    [ -z "$ARCHIVE" ] || exec_installer "$ARCHIVE"
    if [ -n "$CHECKOUT" ]; then
        [ -f "$CHECKOUT/installer/install.sh" ] || die "le dossier des sources a disparu : $CHECKOUT"
        step "Recherche d'une nouvelle version dans $CHECKOUT"
        as_user "$(owner_of "$CHECKOUT/Cargo.toml")" git -C "$CHECKOUT" pull --ff-only ||
            die "« git pull » a échoué dans $CHECKOUT. Corriger ce dossier, puis recommencer."
        rm -rf "$WORK"
        exec sh "$CHECKOUT/installer/install.sh" install --if-newer --yes
    fi
    find_release
    if [ "$RELEASE" = "$(installed_version)" ]; then
        say "Genkano est à jour : $RELEASE"
        return
    fi
    advance download
    fetch_release
    sh "$PACKAGE/install.sh" install --yes --package "$PACKAGE"
}

# La version d'avant s'installe elle-même : elle seule connaît ses réglages.
cmd_rollback() {
    installed "$@"
    older=$(readlink "$OPT/previous" 2>/dev/null || true)
    [ -n "$older" ] && [ -d "$older" ] || die "aucune version précédente n'est gardée"
    current=$(readlink "$OPT/current")
    kept=$BACKUPS/avant-mise-a-jour
    if [ "$MODE" = matter ] && ! grep -q write_matter "$older/install.sh"; then
        die "la version précédente ne sait pas relier Matter, et cette maison n'a que lui"
    fi
    if [ "$MODE" = esphome ] && ! grep -q -- '--esphome' "$older/install.sh"; then
        die "la version précédente ne sait pas relier ESPHome, et cette maison n'a que lui"
    fi
    question="Revenir à Genkano $(cat "$older/VERSION") ?"
    restores=
    if grep -q '^restores=1' "$UPDATES/previous" 2>/dev/null; then
        [ -f "$kept/serveur/$ID.db" ] || die "la copie faite avant la mise à jour a disparu : $kept"
        restores=1
        question="$question Elle ne lit pas les données actuelles : la maison redeviendra celle d'avant la mise à jour."
    fi
    confirm "$question"
    COPY=
    if [ -n "$restores" ]; then
        # La maison actuelle reste à côté, pour la retrouver avec la version récente.
        PREVIOUS=$current
        RESTART_ZIGBEE=
        RESTART_MATTER=
        service_stop "$ID"
        save_copy || { service_start "$ID"; die "la sauvegarde a échoué, rien n'a changé"; }
        rm -rf "${VAR:?}/serveur"
        cp -Rp "$kept/serveur" "$VAR/serveur"
    fi
    if ! sh "$older/install.sh" install --yes --package "$older"; then
        if [ -n "$restores" ]; then
            service_stop "$ID"
            restore_copy
            service_start "$ID"
        fi
        die "la version précédente ne démarre pas. Genkano $(installed_version) est resté en place."
    fi
    # Une version d'avant les demandes de l'interface ne les surveille pas.
    grep -q write_update_watch "$OPT/current/install.sh" 2>/dev/null || remove_update_watch
    grep -q write_journal_reader "$OPT/current/install.sh" 2>/dev/null || remove_journal_reader
    if [ "$MATTER" = local ] && ! grep -q write_matter "$OPT/current/install.sh"; then
        service_remove "$ID-matter"
        note "cette version ne sait pas relier Matter. Son réseau est gardé : le remettre avec --matter après une mise à jour."
    fi
    forget_previous
    [ -z "$COPY" ] || note "la maison d'avant ce retour est gardée dans $COPY"
}

# Traite la demande déposée par le serveur. Il peut écrire n'importe quoi dans
# ce dossier : un seul mot est lu, et rien d'autre n'en est cru.
cmd_requested() {
    installed
    asked=$UPDATES/request/wanted
    wanted=
    if [ -f "$asked" ] && [ ! -L "$asked" ]; then wanted=$(head -c 20 "$asked" | tr -cd '[:lower:]'); fi
    rm -rf "$asked"
    case $wanted in
        update | rollback) ;;
        *) die "demande inconnue" ;;
    esac
    export UPDATE_REQUEST="$wanted"
    tell_updates running
    if sh "$OPT/current/install.sh" "$wanted" --yes; then tell_updates "done"; else
        tell_updates failed
        exit 1
    fi
}

# tell_updates ÉTAT [ÉTAPE] : ce que l'interface montre.
tell_updates() {
    printf 'wanted=%s\nstate=%s\nstep=%s\n' "$UPDATE_REQUEST" "$1" "${2:-}" >"$UPDATES/status.nouveau"
    chmod 644 "$UPDATES/status.nouveau"
    mv "$UPDATES/status.nouveau" "$UPDATES/status"
}

# L'étape en cours, si l'interface a demandé ce travail.
advance() { [ -z "${UPDATE_REQUEST:-}" ] || tell_updates running "$1"; }

exec_installer() {
    unpack "$1"
    sh "$PACKAGE/install.sh" install --yes --package "$PACKAGE"
    exit
}

# L'adresse de cette machine sur le réseau local.
local_address() {
    if [ "$OS" = macos ]; then
        ipconfig getifaddr "$(route -n get default 2>/dev/null | awk '/interface:/ { print $2 }')" 2>/dev/null
    else
        address=$(ip route get 1.1.1.1 2>/dev/null | sed -n 's/.* src \([0-9.]*\).*/\1/p')
        [ -n "$address" ] || address=$(hostname -I 2>/dev/null | awk '{ print $1 }')
        echo "$address"
    fi
}

show_access() {
    host=$HOST
    [ "$host" != 0.0.0.0 ] || host=$(local_address)
    scheme=https
    case $HOST:$MODE in 127.* | *:simulation) scheme=http ;; esac
    ok "Adresse : $scheme://${host:-$(uname -n)}:$PORT"
    if [ -f "$VAR/serveur/code" ] && [ "$MODE" != simulation ]; then
        ok "Code du premier compte : $(cat "$VAR/serveur/code")"
    fi
    certificate=$VAR/serveur/$ID.pem
    if [ "$scheme" = https ] && [ -f "$certificate" ] && has openssl; then
        say "  Le navigateur demandera une confirmation. Empreinte SHA-256 du certificat :"
        say "  $(openssl x509 -in "$certificate" -noout -fingerprint -sha256 | sed 's/.*=//')"
    fi
}

warn_firewall() {
    case $HOST in 127.*) return ;; esac
    if has ufw && ufw status 2>/dev/null | grep -q '^Status: active'; then
        note "le pare-feu est actif. Pour ouvrir Genkano au réseau local : sudo ufw allow $PORT/tcp"
    elif has firewall-cmd && firewall-cmd --quiet --state 2>/dev/null; then
        note "le pare-feu est actif. Pour ouvrir Genkano au réseau local :"
        say "    sudo firewall-cmd --permanent --add-port=$PORT/tcp && sudo firewall-cmd --reload"
    fi
}

cmd_status() {
    installed
    say "Genkano $(installed_version)"
    for service in $SERVICES; do
        service_known "$service" || continue
        if service_active "$service"; then ok "$service en marche"; else note "$service arrêté"; fi
    done
    if healthy; then ok "le serveur répond"; else note "le serveur ne répond pas"; fi
    if [ "$MODE" = zigbee ]; then
        if [ -n "$COORDINATOR" ]; then
            ok "clé Zigbee : $COORDINATOR"
        else
            note "aucune clé Zigbee enregistrée : la brancher, puis lancer « genkanoctl coordinator »"
        fi
    fi
    case $MATTER in
        '') ;;
        local) if port_used "$MATTER_PORT"; then ok "le serveur Matter répond"; else note "le serveur Matter ne répond pas"; fi ;;
        *) ok "serveur Matter : $MATTER" ;;
    esac
    show_access
}

installed() {
    [ -d "$OPT/current" ] || die "Genkano n'est pas installé"
    load_settings
    parse_options "$@"
}

cmd_log() {
    # Un ancien nom de service désigne le même qu'aujourd'hui, et l'inverse aussi.
    service=${1:-$ID}
    case $service in genkano*) service=$ID${service#genkano} ;; rusty-home*) service=$ID${service#rusty-home} ;; esac
    case " $SERVICES " in *" $service "*) ;; *) die "service inconnu : $service" ;; esac
    installed
    service_log "$service" 100
}

cmd_start() {
    installed
    RESTART_ZIGBEE=
    RESTART_MATTER=
    start_all
    wait_healthy || die "Genkano ne répond pas. Voir « genkanoctl logs »."
    ok "Genkano est en marche"
}

cmd_stop() {
    installed
    for service in "$ID" "$ID-zigbee" "$ID-mqtt" "$ID-matter"; do
        ! service_known "$service" || service_stop "$service"
    done
    ok "Genkano est arrêté jusqu'au prochain démarrage de la machine"
}

cmd_coordinator() {
    port=
    case ${1:-} in
        '' | --*) ;;
        *) port=$1; shift ;;
    esac
    load_settings
    [ "$MODE" = zigbee ] || die "cette installation n'utilise pas sa propre clé Zigbee"
    # Une clé peut en remplacer une autre : son type est cherché de nouveau.
    installed --coordinator "$port" "$@"
    find_coordinator
    [ -n "$COORDINATOR" ] || die "aucune clé Zigbee trouvée, ou plusieurs. Ports branchés : $(list_coordinators | tr '\n' ' ')"
    find_adapter
    check_coordinator
    allow_coordinator
    ok "clé Zigbee : $COORDINATOR${ADAPTER:+, de type $ADAPTER}"
    line_before=$(zigbee_start_line)
    service_stop "$ID-zigbee"
    save_settings
    write_zigbee
    service_start "$ID-zigbee"
    explain_zigbee "$line_before"
}

cmd_uninstall() {
    load_settings
    parse_options "$@"
    if [ -n "$PURGE" ]; then
        confirm "Retirer Genkano et effacer le plan, les comptes, l'historique et les réseaux Zigbee et Matter ?"
    else
        confirm "Retirer Genkano ? Les données restent dans $VAR."
    fi
    remove_update_watch
    remove_journal_reader
    for service in "$ID" "$ID-zigbee" "$ID-mqtt" "$ID-matter"; do service_remove "$service"; done
    rm -rf "$OPT"
    rm -f "$CONTROL" "$OLD_CONTROL" "$UPDATES/previous" "$UPDATES/status"
    if [ -n "$PURGE" ]; then
        rm -rf "$VAR" "$ETC"
        rm -f /etc/mosquitto/$ID.conf /etc/mosquitto/$ID.passwd
        if [ "$OS" = linux ]; then
            for user in "$SERVER_USER" "$ZIGBEE_USER" "$MATTER_USER"; do
                if ! id "$user" >/dev/null 2>&1; then continue; fi
                if has userdel; then userdel "$user"; else deluser "$user"; fi
            done
        fi
    fi
    ok "Genkano est retiré. Les paquets installés, comme Mosquitto, restent."
}

main() {
    # Avec « curl ... | bash », le script n'est pas un fichier, et il vient pour installer.
    piped=
    if [ ! -f "$0" ]; then
        piped=1
        case ${1:-} in '' | --[!h]*) set -- install "$@" ;; esac
    fi
    command=${1:-help}
    [ $# -eq 0 ] || shift
    if [ -z "$piped" ]; then :; elif [ "$command" = install ]; then
        install_from_pipe "$@"
        return
    elif [ "$command" != check ] && [ "$command" != help ] && [ "$command" != --help ]; then
        die "par un tube, seules « install » et « check » sont possibles"
    fi
    # La première version de genkanoctl lance celle-ci sous ce nom pour se mettre à jour.
    [ "$command" != installer ] || command=install
    case $command in
        help | --help) say "$USAGE"; return ;;
        check) ;;
        install | update | rollback | requested | status | code | logs | start | stop | restart | coordinator | uninstall)
            need_root "$command" "$@"
            ;;
        *) die "commande inconnue : $command (« help » les liste)" ;;
    esac
    YES=
    detect_system
    case $command in
        install | update | rollback)
            # /tmp est parfois en mémoire, ou interdit aux programmes.
            mkdir -p "$OPT"
            WORK=$(mktemp -d "$OPT/travail.XXXXXX")
            ;;
        *) WORK=$(mktemp -d) ;;
    esac
    trap 'rm -rf "$WORK"; rmdir "$OPT" 2>/dev/null || true' EXIT
    trap 'exit 130' INT TERM
    STAMP=$(date +%Y%m%d-%H%M%S)
    case $command in
        install) cmd_install "$@" ;;
        check) cmd_check "$@" ;;
        update) cmd_update "$@" ;;
        rollback) cmd_rollback "$@" ;;
        requested) cmd_requested ;;
        status) cmd_status ;;
        code)
            installed
            [ -f "$VAR/serveur/code" ] || die "aucun code : le premier compte existe déjà"
            cat "$VAR/serveur/code"
            ;;
        logs) cmd_log "$@" ;;
        start) cmd_start ;;
        stop) cmd_stop ;;
        restart)
            cmd_stop
            cmd_start
            ;;
        coordinator) cmd_coordinator "$@" ;;
        uninstall) cmd_uninstall "$@" ;;
    esac
}

# Tout est lu avant d'agir : la mise à jour peut remplacer ce fichier en marche.
main "$@"
exit
