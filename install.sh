#!/bin/sh
# Builds wireSHREK and installs it as an ordinary app for you only, no root.
#   ./install.sh            install or update
#   ./install.sh --remove   take it away again
set -eu
cd "$(dirname "$0")"

if [ "$(uname)" = Darwin ]; then
    app="${APPS:-$HOME/Applications}/wireSHREK.app"
    if [ "${1:-}" = --remove ]; then rm -rf "$app"; echo "Removed $app"; exit; fi
    cargo build --release
    rm -rf "$app"
    mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
    cp target/release/wireSHREK "$app/Contents/MacOS/"
    set_dir=$(mktemp -d)/wireSHREK.iconset
    mkdir "$set_dir"
    for s in 16 32 128 256; do
        sips -z $s $s assets/icon.png --out "$set_dir/icon_${s}x$s.png" >/dev/null
    done
    iconutil -c icns "$set_dir" -o "$app/Contents/Resources/wireSHREK.icns"
    cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>wireSHREK</string>
<key>CFBundleIdentifier</key><string>dev.wireSHREK.app</string>
<key>CFBundleExecutable</key><string>wireSHREK</string>
<key>CFBundleIconFile</key><string>wireSHREK</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>0.3.0</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
    codesign --force --sign - "$app"
    echo "Installed. Open wireSHREK from $app"
    exit
fi

bin="${BIN:-$HOME/.local/bin}"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
entry="$data/applications/wireSHREK.desktop"
icon="$data/icons/hicolor/256x256/apps/wireSHREK.png"
if [ "${1:-}" = --remove ]; then
    rm -f "$bin/wireSHREK" "$entry" "$icon"
    rm -rf "$data/wireSHREK"
    echo "Removed wireSHREK"
    exit
fi
cargo build --release
install -Dm755 target/release/wireSHREK "$bin/wireSHREK"
install -Dm644 assets/icon.png "$icon"
mkdir -p "$(dirname "$entry")"
cat > "$entry" <<DESKTOP
[Desktop Entry]
Type=Application
Name=wireSHREK
Comment=See your network traffic flow, live
Exec="$bin/wireSHREK" %f
Icon=wireSHREK
StartupWMClass=wireSHREK
Categories=Network;Monitor;
MimeType=application/vnd.tcpdump.pcap;application/x-pcapng;
Keywords=network;traffic;packets;wifi;
DESKTOP
command -v update-desktop-database >/dev/null && update-desktop-database "$data/applications" 2>/dev/null || true
echo "Installed. Look for wireSHREK in your app launcher."
