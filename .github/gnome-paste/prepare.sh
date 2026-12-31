#!/bin/bash
# Installs one GNOME and makes the normal user for the proof. Root, on a disposable GitHub machine only.
#   prepare.sh 46    on the ubuntu-24.04 machine itself
#   prepare.sh 51    inside the pinned Ubuntu 26.10 container, from Ubuntu's archive of one fixed moment
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} == true && $EUID == 0 ]] || { echo "Only as root on a GitHub machine." >&2; exit 2; }
want=$1
# shellcheck source=/dev/null
. /etc/os-release
options=()
case $want-$VERSION_ID in
46-24.04) ;;
51-26.10)
    # The host's certificates are mounted here, so nothing comes from the moving archive first.
    at=20261230T000000Z
    options=(-o Acquire::https::CAInfo=/host-ca.crt)
    rm -f /etc/apt/sources.list /etc/apt/sources.list.d/*
    cat > /etc/apt/sources.list.d/snapshot.sources <<END
Types: deb
URIs: https://snapshot.ubuntu.com/ubuntu/$at
Suites: stonking stonking-updates stonking-security
Components: main universe
Signed-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg
END
    ;;
*) echo "GNOME $want does not belong to Ubuntu $VERSION_ID." >&2; exit 2 ;;
esac
export DEBIAN_FRONTEND=noninteractive
apt-get "${options[@]}" update
apt-get "${options[@]}" install -y --no-install-recommends \
    gnome-shell xwayland gnome-keyring mousepad xclip dbus dbus-bin dbus-daemon dconf-gsettings-backend libglib2.0-bin \
    libegl1 libgl1-mesa-dri libegl-mesa0 libfontconfig1 libwayland-client0 libxkbcommon0 libxkbcommon-x11-0 \
    fonts-dejavu-core adwaita-icon-theme python3 python3-pil procps passwd util-linux tar xz-utils
gnome-shell --version | grep -E "^GNOME Shell $want(\.|$)"
useradd --create-home --user-group --shell /bin/bash clept-proof
# The proof user finds every program that the driver starts, with the PATH that session.sh gives it.
# shellcheck disable=SC2016
runuser -u clept-proof -- env -i PATH=/usr/bin:/bin sh -euc '
    for tool in dbus-run-session dbus-daemon dbus-monitor gdbus gsettings gnome-shell gnome-keyring-daemon Xwayland mousepad xclip \
        python3 tar xz sh; do command -v "$tool" || { echo "No $tool." >&2; exit 1; }; done
    python3 -I -c "from PIL import Image"
    test -r /usr/share/fonts/truetype/dejavu/DejaVuSans.ttf
    gsettings list-keys org.gnome.shell | grep -qx welcome-dialog-last-shown-version
    gsettings list-keys org.xfce.mousepad.preferences.file | grep -qx add-last-end-of-line'
command -v pkill pgrep runuser timeout find
# As GNOME Shell's own checks in a container do.
[[ -d /tmp/.X11-unix ]] || mkdir /tmp/.X11-unix
chmod 1777 /tmp/.X11-unix
if [[ $want == 51 && ! -S /run/dbus/system_bus_socket ]]; then
    mkdir -p /run/dbus
    dbus-daemon --system --fork
fi
