#!/bin/sh
# Installs or updates Battlecruiser on Linux: what the build needs, both programs and the entry in the application menu.
set -eu
cd "$(dirname "$0")"

git pull --ff-only

. /etc/os-release
case " $ID ${ID_LIKE:-} " in
*" arch "*)
    missing=$(pacman -T base-devel curl fontconfig libxkbcommon-x11 || true)
    [ -z "$missing" ] || sudo pacman -S --needed $missing
    ;;
*" debian "* | *" ubuntu "*)
    missing=
    for package in build-essential curl pkg-config libfontconfig-dev libxkbcommon-x11-dev; do
        dpkg -s "$package" >/dev/null 2>&1 || missing="$missing $package"
    done
    [ -z "$missing" ] || { sudo apt-get update && sudo apt-get install $missing; }
    ;;
*)
    echo "install.sh does not know the packages of $ID. If the build fails, install a C compiler, pkg-config and the development files of fontconfig and libxkbcommon-x11." >&2
    ;;
esac

cargo_home="${CARGO_HOME:-$HOME/.cargo}"
PATH="$cargo_home/bin:$PATH"
command -v rustup >/dev/null || curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y

cargo install --locked --path crates/bc-daemon
cargo install --locked --path crates/bc-ui

# The menu of the desktop often runs without cargo's directory in its PATH.
bin="${CARGO_INSTALL_ROOT:-$cargo_home}/bin/battlecruiser"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
install -Dm644 crates/bc-ui/assets/logo/icon.png "$data/icons/hicolor/512x512/apps/battlecruiser.png"
install -Dm644 crates/bc-ui/assets/battlecruiser.desktop "$data/applications/battlecruiser.desktop"
sed -i "s|^Exec=.*|Exec=$bin|" "$data/applications/battlecruiser.desktop"
