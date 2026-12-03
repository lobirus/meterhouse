#!/bin/sh
# Installs or upgrades Meterhouse on Ubuntu 22.04 or newer, and on macOS.
#
#   Ubuntu:  curl -fsSL https://github.com/lobirus/meterhouse/releases/latest/download/install.sh | sudo sh
#   macOS:   curl -fsSL https://github.com/lobirus/meterhouse/releases/latest/download/install.sh | sh
#
# Options: --listen ADDRESS:PORT   accept other computers, for example 0.0.0.0:4100
#          --https DOMAIN          HTTPS with a free certificate, for example ai.example.com
#          --uninstall             remove the program, keep settings and data
# Set DATABASE_URL to use your own PostgreSQL.
set -eu

here=$(cd "$(dirname "$0")" && pwd)

# On its own, this script first fetches the download it belongs to.
if [ ! -f "$here/meterhouse" ] || [ ! -f "$here/install.sh" ]; then
    case $(uname -s) in Darwin) name=meterhouse-macos-$(uname -m) ;; *) name=meterhouse-ubuntu-$(uname -m) ;; esac
    folder=$(mktemp -d)
    trap 'rm -rf "$folder"' EXIT
    from=${METERHOUSE_DOWNLOADS:-https://github.com/lobirus/meterhouse/releases/latest/download}
    curl -fsSL -o "$folder/download.tar.gz" "$from/$name.tar.gz"
    tar -C "$folder" -xzf "$folder/download.tar.gz"
    "$folder/$name/install.sh" "$@" </dev/null
    exit
fi

listen=
https=
uninstall=
while [ $# -gt 0 ]; do
    case $1 in
        --listen) listen=${2:?--listen needs an address}; shift ;;
        --https) https=${2:?--https needs a domain}; shift ;;
        --uninstall) uninstall=1 ;;
        *) sed -n '2,11s/^# \{0,1\}//p' "$0"; exit 2 ;;
    esac
    shift
done

say() { printf '\033[1m%s\033[0m\n' "$*"; }
die() { printf 'Error: %s\n' "$*" >&2; exit 1; }

check_program() {
    [ -x "$here/meterhouse" ] || die "the meterhouse program is missing next to this script"
    "$here/meterhouse" --version >/dev/null 2>&1 || die "this download is for another kind of computer"
}

# write_settings FOLDER DATABASE_URL: never overwrites existing settings.
write_settings() {
    if [ ! -f "$1/meterhouse.toml" ]; then
        cp "$here/meterhouse.toml" "$1/meterhouse.toml"
    fi
    if [ -n "$listen" ]; then
        sed "s/^listen = .*/listen = \"$listen\"/" "$1/meterhouse.toml" >"$1/meterhouse.toml.new"
        cat "$1/meterhouse.toml.new" >"$1/meterhouse.toml"
        rm "$1/meterhouse.toml.new"
    fi
    if [ -n "$https" ]; then
        awk -v domain="domain = \"$https\"" '
            /^\[/ { here = $0 == "[https]" }
            here && /^domain *=/ { next }
            { print }
            $0 == "[https]" { print domain; done = 1 }
            END { if (!done) print "\n[https]\n" domain }' "$1/meterhouse.toml" >"$1/meterhouse.toml.new"
        cat "$1/meterhouse.toml.new" >"$1/meterhouse.toml"
        rm "$1/meterhouse.toml.new"
    fi
    if [ ! -f "$1/secrets.env" ]; then
        (
            umask 077
            cat >"$1/secrets.env" <<EOF
DATABASE_URL=$2

# Remove the # and add the keys you have.
#OPENAI_API_KEY=
#ANTHROPIC_API_KEY=
#OPENROUTER_API_KEY=
#TOGETHER_API_KEY=
#VERDA_INFERENCE_API_KEY=
#AI_GATEWAY_API_KEY=
EOF
        )
    fi
    if ! grep -q '^METERHOUSE_SECRET=' "$1/secrets.env"; then
        cat >>"$1/secrets.env" <<EOF

# Encrypts the keys and sign-ins saved in the database. They cannot be read without it.
METERHOUSE_SECRET=$(random)
EOF
    fi
}

random() { od -An -tx1 -N24 /dev/urandom | tr -d ' \n'; }

# wait_until_ready FOLDER LOG_COMMAND
wait_until_ready() {
    address=$(sed -n 's/^listen = "\(.*\)"/\1/p' "$1/meterhouse.toml" | head -1)
    port=${address##*:}
    i=0
    until [ "$(curl -s -m 2 "http://127.0.0.1:$port/healthz" 2>/dev/null)" = ok ]; do
        i=$((i + 1))
        [ $i -lt 45 ] || die "Meterhouse did not start. See why with: $2"
        sleep 1
    done
}

# finish FOLDER COMMAND HOST
finish() {
    say "Meterhouse $("$here/meterhouse" --version | cut -d' ' -f2) is running"
    # Works until there is an administrator.
    if link=$(${2#sudo } setup 2>/dev/null); then
        case $address in 0.0.0.0:*) link=$(echo "$link" | sed "s#//localhost:#//$3:#") ;; esac
        printf '\nSet it up in your browser:\n\n    %s\n' "$link"
        if [ "$(uname -s)" = Linux ] && [ "${address%:*}" = 127.0.0.1 ] && [ "${link#https}" = "$link" ]; then
            printf '\nIf your browser is on another computer, run this there first:\n\n    ssh -L %s:127.0.0.1:%s %s@%s\n' \
                "$port" "$port" "${SUDO_USER:-root}" "$3"
        fi
    fi
    cat <<EOF

Or set it up with commands:   $2 help
Or with files:                $1/meterhouse.toml and secrets.env
EOF
}

ubuntu() {
    [ "$(id -u)" -eq 0 ] || die "run this with sudo"
    etc=/etc/meterhouse
    if [ -n "$uninstall" ]; then
        systemctl disable --now meterhouse 2>/dev/null || true
        rm -f /etc/systemd/system/meterhouse.service /usr/local/bin/meterhouse
        systemctl daemon-reload
        say "Meterhouse is removed. Settings are still in $etc and data in PostgreSQL."
        return
    fi
    check_program
    export DEBIAN_FRONTEND=noninteractive
    first=
    url=
    [ -f $etc/secrets.env ] || first=1
    if [ -n "$first" ]; then
        packages="ca-certificates curl"
        [ -n "${DATABASE_URL:-}" ] || packages="$packages postgresql"
        say "Installing $packages"
        apt-get update -qq
        # shellcheck disable=SC2086
        apt-get install -y -qq $packages >/dev/null
        url=${DATABASE_URL:-$(ubuntu_database)}
    fi

    id meterhouse >/dev/null 2>&1 || useradd --system --home-dir /nonexistent --shell /usr/sbin/nologin meterhouse
    install -d -m 750 -o root -g meterhouse $etc
    write_settings $etc "$url"
    chown root:meterhouse $etc/meterhouse.toml $etc/secrets.env
    chmod 640 $etc/meterhouse.toml $etc/secrets.env

    install -m 755 "$here/meterhouse" /usr/local/bin/meterhouse
    cat >/etc/systemd/system/meterhouse.service <<EOF
[Unit]
Description=Meterhouse AI gateway
After=network-online.target postgresql.service
Wants=network-online.target
StartLimitIntervalSec=0

[Service]
User=meterhouse
Environment=METERHOUSE_CONFIG=$etc/meterhouse.toml
ExecStart=/usr/local/bin/meterhouse serve
Restart=always
RestartSec=2
TimeoutStopSec=40
NoNewPrivileges=yes
# For HTTPS on port 443.
AmbientCapabilities=CAP_NET_BIND_SERVICE
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
PrivateDevices=yes

[Install]
WantedBy=multi-user.target
EOF
    systemctl daemon-reload
    systemctl enable -q meterhouse
    systemctl restart meterhouse
    wait_until_ready $etc "sudo journalctl -u meterhouse -n 20"
    finish $etc "sudo meterhouse" "$(hostname -I | cut -d' ' -f1)"
}

# Creates the database and prints its address.
ubuntu_database() {
    systemctl start postgresql
    pg() { (cd / && runuser -u postgres -- psql -v ON_ERROR_STOP=1 -tAq "$@"); }
    i=0
    until pg -c 'SELECT 1' >/dev/null 2>&1; do
        i=$((i + 1))
        [ $i -lt 30 ] || die "PostgreSQL did not start"
        sleep 1
    done
    password=$(random)
    [ "$(pg -c "SELECT 1 FROM pg_roles WHERE rolname = 'meterhouse'")" = 1 ] || pg -c "CREATE ROLE meterhouse LOGIN"
    echo "ALTER ROLE meterhouse PASSWORD '$password'" | pg
    [ "$(pg -c "SELECT 1 FROM pg_database WHERE datname = 'meterhouse'")" = 1 ] ||
        pg -c "CREATE DATABASE meterhouse OWNER meterhouse"
    echo "postgres://meterhouse:$password@127.0.0.1:$(pg -c 'SHOW port')/meterhouse"
}

# agent NAME PROGRAM ARGUMENTS...: a background service that starts when this person logs in.
agent() {
    name=$1
    shift
    plist=$agents/io.meterhouse.$name.plist
    {
        cat <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Label</key><string>io.meterhouse.$name</string>
<key>RunAtLoad</key><true/>
<key>KeepAlive</key><true/>
<key>ThrottleInterval</key><integer>3</integer>
<key>ExitTimeOut</key><integer>40</integer>
<key>StandardOutPath</key><string>$root/$name.log</string>
<key>StandardErrorPath</key><string>$root/$name.log</string>
<key>EnvironmentVariables</key><dict>
<key>METERHOUSE_CONFIG</key><string>$root/meterhouse.toml</string>
<key>LC_ALL</key><string>C</string></dict>
<key>ProgramArguments</key><array>
EOF
        for part in "$@"; do printf '<string>%s</string>\n' "$part"; done
        echo '</array></dict></plist>'
    } >"$plist"
    launchctl bootstrap "gui/$(id -u)" "$plist"
}

# Stops a service and waits until it is really gone, or the next start would fail.
stop_agent() {
    launchctl bootout "gui/$(id -u)/io.meterhouse.$1" 2>/dev/null || return 0
    while launchctl print "gui/$(id -u)/io.meterhouse.$1" >/dev/null 2>&1; do sleep 1; done
}

macos() {
    [ "$(id -u)" -ne 0 ] || die "run this without sudo"
    root=$HOME/.meterhouse
    agents=$HOME/Library/LaunchAgents
    if [ -n "$uninstall" ]; then
        stop_agent gateway
        stop_agent database
        for bin in /opt/homebrew/bin /usr/local/bin; do
            [ "$(readlink $bin/meterhouse)" != "$root/app/meterhouse" ] || rm $bin/meterhouse
        done
        rm -rf "$root/app" "$agents/io.meterhouse.gateway.plist" "$agents/io.meterhouse.database.plist"
        say "Meterhouse is removed. Settings and data are still in $root."
        return
    fi
    check_program
    first=
    [ -f "$root/secrets.env" ] || first=1
    mkdir -p "$root" "$agents"
    chmod 700 "$root"
    stop_agent gateway
    stop_agent database
    rm -rf "$root/app"
    mkdir "$root/app"
    cp -R "$here/meterhouse" "$here/postgres" "$root/app/"

    # A private PostgreSQL that only this person can reach, through a file instead of the network.
    url="postgres:///meterhouse?host=$root"
    if [ -n "${DATABASE_URL:-}" ]; then
        url=$DATABASE_URL
    elif [ -z "$first" ] && [ ! -d "$root/data" ]; then
        : # An earlier install chose its own database.
    else
        pg=$root/app/postgres/bin
        [ -d "$root/data" ] || "$pg/initdb" -D "$root/data" -E UTF8 --no-locale --auth-local=peer --auth-host=reject >/dev/null
        agent database "$pg/postgres" -D "$root/data" -c listen_addresses= -c "unix_socket_directories=$root"
        i=0
        until "$pg/psql" -h "$root" -d postgres -c 'SELECT 1' >/dev/null 2>&1; do
            i=$((i + 1))
            [ $i -lt 30 ] || die "the database did not start. See $root/database.log"
            sleep 1
        done
        "$pg/psql" -h "$root" -d postgres -tAc "SELECT 1 FROM pg_database WHERE datname = 'meterhouse'" | grep -q 1 ||
            "$pg/psql" -h "$root" -d postgres -qc 'CREATE DATABASE meterhouse'
    fi
    write_settings "$root" "$url"
    agent gateway "$root/app/meterhouse" serve
    wait_until_ready "$root" "tail $root/gateway.log"

    command=$root/app/meterhouse
    for bin in /opt/homebrew/bin /usr/local/bin; do
        if [ -w $bin ] && { [ ! -e $bin/meterhouse ] || [ -L $bin/meterhouse ]; }; then
            ln -sf "$root/app/meterhouse" $bin/meterhouse
            command=meterhouse
            break
        fi
    done
    finish "$root" "$command" "$(hostname)"
}

case $(uname -s) in
    Darwin) macos ;;
    Linux)
        # shellcheck disable=SC1091
        . /etc/os-release
        [ "$ID" = ubuntu ] || die "this installer supports Ubuntu 22.04 or newer, not $PRETTY_NAME"
        [ "${VERSION_ID%%.*}" -ge 22 ] || die "Ubuntu 22.04 or newer is needed, this is $VERSION_ID"
        ubuntu
        ;;
    *) die "this installer supports Ubuntu and macOS" ;;
esac
