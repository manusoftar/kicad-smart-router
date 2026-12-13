#!/bin/sh
# Installs the KiCad Smart Router plugin for the current Linux user.
set -eu
source="$(cd "$(dirname "$0")" && pwd)/kicad_smart_router"
plugins="${KICAD_DOCUMENTS_HOME:-${XDG_DATA_HOME:-$HOME/.local/share}}/kicad/10.0/plugins"
target="$plugins/kicad_smart_router"
# Ours if it has any of our files (a failed earlier install leaves no plugin.json).
if [ -e "$target" ] && [ -n "$(ls -A "$target" 2>/dev/null)" ]; then
    if [ ! -f "$target/plugin.json" ] && [ ! -f "$target/run.py" ] \
        && [ ! -d "$target/pcb_optimizer" ] && [ ! -d "$target/kicad_adapter" ]; then
        echo "$target exists and does not look like this plugin; not touching it" >&2
        echo "It contains: $(ls "$target" | head -8 | tr '\n' ' ')" >&2
        exit 1
    fi
fi
rm -rf "$target"
mkdir -p "$plugins"
cp -R "$source" "$target"
echo "Installed in $target"
echo "In KiCad 10: Preferences > Plugins, enable the KiCad API, restart KiCad and open your board."
