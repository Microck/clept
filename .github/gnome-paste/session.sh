#!/bin/bash
# One session as the user clept-proof, with a new home and nothing of the machine's environment.
#   session.sh 46-stock PACKAGE CANDIDATE OUT ATTEMPT      root starts it, once for each session
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} == true && $EUID == 0 ]] || { echo "Only as root on a GitHub machine." >&2; exit 2; }
name=$1 package=$2 candidate=$3 out=$4/$1 attempt=$5
case $name in 46-stock | 46-candidate | 51-stock | 51-candidate) ;; *) echo "No session $name." >&2; exit 2 ;; esac
[[ $attempt == 1 ]] || { echo "Only the first attempt counts." >&2; exit 2; }
! pgrep -u clept-proof > /dev/null || { echo "Another session still runs." >&2; exit 2; }
kit=$(cd "$(dirname "$0")" && pwd -P)
# Fails if this session ran before.
mkdir "$out"
dpkg-query -W -f '${Package} ${Version}\n' > "$out/packages.txt"
home=$(mktemp -d) run=$(mktemp -d)
chown clept-proof:clept-proof "$out" "$home" "$run"
chmod 700 "$run"
status=0
timeout --kill-after=10 300 runuser -u clept-proof -- env -i \
    HOME="$home" USER=clept-proof LOGNAME=clept-proof SHELL=/bin/bash LANG=C.UTF-8 PATH=/usr/bin:/bin \
    XDG_RUNTIME_DIR="$run" XDG_DATA_DIRS="$home/.local/share:/usr/local/share:/usr/share" \
    NO_AT_BRIDGE=1 PROOF_ATTEMPT="$attempt" \
    dbus-run-session -- python3 -I -B "$kit/driver.py" "$name" "$package" "$candidate" "$out" \
    > "$out/driver.log" 2>&1 || status=$?
# What is left of this session ends before the next. The user exists only for the proof, and pkill gives 1 for nobody left.
left=0
pkill -KILL -u clept-proof || left=$?
((left <= 1))
for _ in {1..50}; do
    pgrep -u clept-proof > /dev/null || break
    sleep 0.1
done
! pgrep -u clept-proof > /dev/null || { echo "Programs of $name do not end." >&2; exit 1; }
# Only now, so that nothing of the session can write it. The next one cannot change the record either.
chown -R root:root "$out"
chmod -R u+rwX,go+rX,go-w "$out"
echo "$status" > "$out/exit.txt"
rm -rf "$home" "$run"
find /tmp /var/tmp /dev/shm -xdev -user clept-proof -delete
echo "$name ended with $status. The judge decides."
