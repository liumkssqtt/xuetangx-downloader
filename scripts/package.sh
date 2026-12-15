#!/usr/bin/env bash
set -euo pipefail
mkdir -p dist
out="dist/coursebox-$1"
case "$1" in
  windows-x64) cp target/release/coursebox.exe "$out.exe" ;;
  linux-x64) tar -czf "$out.tar.gz" -C target/release coursebox ;;
  macos-intel|macos-arm64)
    if [[ $1 == macos-intel ]]; then arch=x86_64; else arch=arm64; fi
    lipo -verify_arch "$arch" target/release/coursebox
    app=target/package/Coursebox.app
    mkdir -p "$app/Contents/MacOS"
    cp target/release/coursebox "$app/Contents/MacOS/"
    version=$(cargo metadata --no-deps --format-version 1 | jq -r '.packages[0].version')
    cat > "$app/Contents/Info.plist" <<PLIST
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>coursebox</string>
<key>CFBundleIdentifier</key><string>io.github.liumkssqtt.coursebox</string>
<key>CFBundleName</key><string>Coursebox</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
</dict></plist>
PLIST
    codesign --force --sign - "$app"
    hdiutil create -volname Coursebox -srcfolder target/package -format UDZO "$out.dmg"
    ;;
  *) exit 1 ;;
esac
