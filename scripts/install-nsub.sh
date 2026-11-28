#!/bin/sh
# Puts the nsub command on your PATH: a symlink to the nsub inside nanosub.app.
# Usage: scripts/install-nsub.sh [path/to/nanosub.app] [target directory]
# The app defaults to /Applications/nanosub.app, then target/release/nanosub.app of this
# checkout; the directory to the first writable one of /usr/local/bin, /opt/homebrew/bin,
# ~/.local/bin and ~/bin that is on PATH.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
app=${1:-}
if [ -z "$app" ]; then
    for candidate in /Applications/nanosub.app "$HOME/Applications/nanosub.app" "$root/target/release/nanosub.app"; do
        if [ -d "$candidate" ]; then app=$candidate; break; fi
    done
fi
if [ -z "$app" ] || [ ! -e "$app/Contents/SharedSupport/bin/nsub" ]; then
    echo "install-nsub: no nanosub.app with Contents/SharedSupport/bin/nsub found; build one with scripts/make-app.sh or pass its path" >&2
    exit 1
fi
app=$(cd "$app" && pwd)
target=${2:-}
if [ -z "$target" ]; then
    for candidate in /usr/local/bin /opt/homebrew/bin "$HOME/.local/bin" "$HOME/bin"; do
        case ":$PATH:" in *":$candidate:"*) ;; *) continue ;; esac
        if [ -d "$candidate" ] && [ -w "$candidate" ]; then target=$candidate; break; fi
    done
fi
if [ -z "$target" ]; then
    echo "install-nsub: no writable directory on PATH; pass one, for example: $0 \"$app\" ~/bin" >&2
    exit 1
fi
ln -sf "$app/Contents/SharedSupport/bin/nsub" "$target/nsub"
echo "installed $target/nsub -> $app/Contents/SharedSupport/bin/nsub"
