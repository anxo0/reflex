#!/bin/bash
# Hace Reflex Desk.app y ReflexDesk-macos-arm64.dmg con un ejecutable ya compilado:
#
#   MACOSX_DEPLOYMENT_TARGET=13.0 cargo build --release --bin ReflexDesk
#   assets/mac/empaquetar.sh target/release/ReflexDesk salida
#
# Opcional, con una cuenta de desarrollador de Apple:
#   FIRMA      certificado del llavero, por ejemplo «Developer ID Application: Nombre (EQUIPO)».
#              Sin él, la firma es local: macOS avisa al abrirla y olvida los permisos en cada versión.
#   NOTARIA    perfil guardado con `xcrun notarytool store-credentials`, para que no avise.
#   LLAVERO    llavero donde está ese perfil, si no es el de siempre.
set -euo pipefail

exe="$1"
out="$2"
here="$(cd "$(dirname "$0")" && pwd)"
version="$(cat "$here/../../src/desk/VERSION")"
sign="${FIRMA:--}"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# Lo que se arrastra a Aplicaciones, y el acceso a esa carpeta.
app="$work/dmg/Reflex Desk.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$out"
cp "$exe" "$app/Contents/MacOS/ReflexDesk"
chmod 755 "$app/Contents/MacOS/ReflexDesk"
cp "$here/Info.plist" "$app/Contents/Info.plist"
cp -R "$here/en.lproj" "$here/es.lproj" "$app/Contents/Resources/"
cp "$here/../../LICENSE" "$here/../../THIRD_PARTY.md" "$app/Contents/Resources/"
for key in CFBundleShortVersionString CFBundleVersion; do
  plutil -replace "$key" -string "$version" "$app/Contents/Info.plist"
done

# El icono de siempre, con el margen que llevan los de Mac.
icons="$work/ReflexDesk.iconset"
mkdir "$icons"
sips -Z 416 "$here/../desk-icon-512.png" --out "$work/icono.png" >/dev/null
sips -p 512 512 "$work/icono.png" >/dev/null
for size in 16 32 128 256; do
  sips -z $size $size "$work/icono.png" --out "$icons/icon_${size}x${size}.png" >/dev/null
  sips -z $((size * 2)) $((size * 2)) "$work/icono.png" --out "$icons/icon_${size}x${size}@2x.png" >/dev/null
done
cp "$work/icono.png" "$icons/icon_512x512.png"
iconutil -c icns "$icons" -o "$app/Contents/Resources/ReflexDesk.icns"

# Apple solo da el visto bueno con el modo protegido y la hora firmada.
options=()
if [ "$sign" != "-" ]; then options=(--options runtime --timestamp); fi
codesign --force ${options[@]+"${options[@]}"} --sign "$sign" "$app"
codesign --verify --strict "$app"

dmg="$out/ReflexDesk-macos-arm64.dmg"
ln -s /Applications "$work/dmg/Applications"
hdiutil create -quiet -ov -volname "Reflex Desk" -srcfolder "$work/dmg" -fs HFS+ -format UDZO "$dmg"
if [ "$sign" != "-" ]; then codesign --force --timestamp --sign "$sign" "$dmg"; fi
if [ -n "${NOTARIA:-}" ]; then
  xcrun notarytool submit "$dmg" --keychain-profile "$NOTARIA" ${LLAVERO:+--keychain "$LLAVERO"} --wait
  xcrun stapler staple "$dmg"
fi
shasum -a 256 "$dmg"
