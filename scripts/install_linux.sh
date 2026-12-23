#!/bin/sh
# Register the telinha:// URL handler for the current user, without root.
# Usage: scripts/install_linux.sh [path/to/telinha]
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
binary=${1:-$root/target/release/telinha}
if [ ! -f "$binary" ] || [ ! -x "$binary" ]; then
    echo "Executável não encontrado: $binary" >&2
    exit 1
fi
binary=$(realpath -- "$binary")

# These would need quoting in Exec, which xdg-open does not understand on every desktop.
case $binary in
    *[[:space:]\"\'\\\<\>~\|\&\;\$*?#\(\)\`%]*)
        echo "O caminho não pode ter espaços nem caracteres especiais: $binary" >&2
        exit 1
        ;;
esac

applications=${XDG_DATA_HOME:-$HOME/.local/share}/applications
mkdir -p "$applications"
cat > "$applications/telinha.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=telinha
Exec=$binary %u
Terminal=false
Categories=Network;
MimeType=x-scheme-handler/telinha;
EOF
xdg-mime default telinha.desktop x-scheme-handler/telinha
echo "Links telinha:// agora abrem $binary"
