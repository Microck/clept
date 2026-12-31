#!/bin/bash
# The whole GNOME 51 diagnostic inside the pinned Ubuntu 26.10 container, in the order of its contract: install, take
# away one false empty folder, start GNOME once without Clept, then the two unchanged sessions if everything held.
set -euo pipefail
# The runner is Ubuntu 24.04 and no container, so nothing below can ever run there.
# shellcheck source=/dev/null
[[ ${GITHUB_ACTIONS:-} == true && ${GITHUB_RUN_ATTEMPT:-} == 1 && $EUID == 0 && -e /.dockerenv && $(. /etc/os-release; echo "$VERSION_ID") == 26.10 ]] \
    || { echo "Only once, as root in the container of a GitHub machine." >&2; exit 2; }
kit=/proof out=/proof/out setup=/proof/setup
[[ -z $(ls -A "$out") && -z $(ls -A "$setup") ]] || { echo "Something ran before." >&2; exit 2; }
# Only writes the exit down. It stays the exit of this script.
trap 'echo "$?" > "$setup/run-exit.txt"' EXIT

# Writes down what is there and stops unless it is clean. The first look also says which files the proof user may have.
look() { # name, empty or absent
    python3 -I -B "$kit/gate.py" look "$setup/$1.json"
    python3 -I -B "$kit/gate.py" clean "$setup/$1.json" "$2" "$setup/1-prepared.json" 2>&1 | tee "$setup/$1.txt"
}

bash "$kit/prepare.sh" 51
dpkg-query -W -f '${Package} ${Version}\n' > "$setup/packages.txt"
look 1-prepared empty
# Installing systemd made this folder, though no login service runs here. GNOME takes it as the sign of one.
rmdir /run/systemd/seats
look 2-removed absent

# One GNOME with the environment that session.sh gives, but without Clept. The end is session.sh's own, too.
mkdir "$setup/start"
home=$(mktemp -d) run=$(mktemp -d)
chown clept-proof:clept-proof "$setup/start" "$home" "$run"
chmod 700 "$run"
status=0
timeout --kill-after=10 240 runuser -u clept-proof -- env -i \
    HOME="$home" USER=clept-proof LOGNAME=clept-proof SHELL=/bin/bash LANG=C.UTF-8 PATH=/usr/bin:/bin \
    XDG_RUNTIME_DIR="$run" XDG_DATA_DIRS="$home/.local/share:/usr/local/share:/usr/share" NO_AT_BRIDGE=1 \
    dbus-run-session -- python3 -I -B "$kit/setup.py" "$setup/start" > "$setup/start/setup.log" 2>&1 || status=$?
left=0
pkill -KILL -u clept-proof || left=$?
((left <= 1))
for _ in {1..50}; do
    pgrep -u clept-proof > /dev/null || break
    sleep 0.1
done
chown -R root:root "$setup/start"
chmod -R u+rwX,go+rX,go-w "$setup/start"
echo "$status" > "$setup/start/exit.txt"
rm -rf "$home" "$run"
find /tmp /var/tmp /dev/shm -xdev -user clept-proof -delete
look 3-after-setup absent
python3 -I -B "$kit/gate.py" setup "$setup/start" 2>&1 | tee "$setup/gate.txt"

for name in 51-stock 51-candidate; do
    bash "$kit/session.sh" "$name" "$kit/clept-0.1.1-linux-x86_64.tar.xz" "$kit/extension.js" "$out" "$GITHUB_RUN_ATTEMPT"
    if [[ $name == 51-stock ]]; then look 4-after-stock absent; else look 5-after-candidate absent; fi
done
