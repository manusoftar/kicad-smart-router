#!/bin/sh
# Installs the KiCad Smart Router plugin for the current Linux user.
set -eu
source="$(cd "$(dirname "$0")" && pwd)/kicad_smart_router"
plugins="${KICAD_DOCUMENTS_HOME:-${XDG_DATA_HOME:-$HOME/.local/share}}/kicad/10.0/plugins"
target="$plugins/kicad_smart_router"
if [ -e "$target" ] && [ ! -f "$target/plugin.json" ]; then
    echo "$target exists and is not a plugin; not touching it" >&2
    exit 1
fi
rm -rf "$target"
mkdir -p "$plugins"
cp -R "$source" "$target"
echo "Installed in $target"
echo "In KiCad 10: Preferences > Plugins, enable the KiCad API, restart KiCad and open your board."
