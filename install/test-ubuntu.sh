#!/bin/sh
# Installs the built download on clean Ubuntu machines (containers running systemd).
#
#   install/test-ubuntu.sh 22.04 24.04 26.04
set -eu
cd "$(dirname "$0")/.."
arch=$(docker info --format '{{.Architecture}}')
name=meterhouse-ubuntu-$arch

for release in "$@"; do
    echo "== Ubuntu $release"
    box=mh-test-$release
    printf 'FROM ubuntu:%s\nRUN apt-get update -qq && apt-get install -y -qq systemd systemd-sysv dbus >/dev/null\n' "$release" |
        docker build -q -t "$box" - >/dev/null
    docker rm -f "$box" >/dev/null 2>&1 || true
    docker run -d --name "$box" --privileged --cgroupns=private --tmpfs /run --tmpfs /run/lock "$box" /sbin/init >/dev/null
    trap 'docker rm -f "$box" >/dev/null' EXIT
    run() { docker exec "$box" sh -euc "$1"; }
    booted() { i=0; until run 'systemctl is-system-running 2>/dev/null | grep -qE "running|degraded"' || [ $i -ge 40 ]; do i=$((i + 1)); sleep 1; done; }
    healthy() { run 'i=0; until [ "$(curl -s http://127.0.0.1:4100/healthz)" = ok ]; do i=$((i+1)); [ $i -lt 30 ]; sleep 1; done'; }
    booted
    docker cp -q "dist/$name.tar.gz" "$box:/root/m.tar.gz"
    run "cd /root && tar xzf m.tar.gz && ./$name/install.sh >out 2>&1 || { cat out; exit 1; }; grep running out; grep -o 'http://.*/setup#' out"

    run 'printf "\n[providers.host]\ntemplate = \"generic\"\nbase_url = \"http://host.docker.internal:11434/v1\"\n" >>/etc/meterhouse/meterhouse.toml
         systemctl restart meterhouse'
    healthy
    run 'meterhouse key create test@example.com >/root/key 2>/dev/null
         curl -sf http://127.0.0.1:4100/v1/chat/completions -H "authorization: Bearer $(cat /root/key)" -H "content-type: application/json" \
            -d "{\"model\":\"host/gemma3:1b\",\"messages\":[{\"role\":\"user\",\"content\":\"Say hi\"}]}" | grep -o "\"total_tokens\":[0-9]*"
         sleep 1; meterhouse usage | grep -q test@example.com; echo "request recorded"'
    run 'stat -c "%a %U:%G %n" /etc/meterhouse/secrets.env; ps -o user= -C meterhouse; ! runuser -u nobody -- cat /etc/meterhouse/secrets.env 2>/dev/null'

    docker restart "$box" >/dev/null; booted; healthy; echo "survives a reboot"
    run "cd /root && ./$name/install.sh --listen 0.0.0.0:4100 >out 2>&1 && grep running out && grep -q providers.host /etc/meterhouse/meterhouse.toml"
    run "cd /root && ./$name/install.sh --uninstall && ! command -v meterhouse && ! curl -s http://127.0.0.1:4100/healthz"
    run "cd /root && ./$name/install.sh >out 2>&1 && meterhouse usage | grep -q test@example.com"; echo "data survives uninstall and reinstall"
    docker rm -f "$box" >/dev/null
    docker rmi -f "$box" >/dev/null
    trap - EXIT
done
echo "all passed"
