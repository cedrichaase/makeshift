#!/bin/sh
# Run a command (e.g. `npx tauri ios build …`) against full Xcode without
# touching `xcode-select` (which needs sudo).
#
# Exporting DEVELOPER_DIR is not enough: Tauri's mobile tooling
# (cargo-mobile2) runs xcodebuild with a filtered environment that drops
# DEVELOPER_DIR, but it keeps PATH. So put tiny xcodebuild/xcrun shims that
# set DEVELOPER_DIR first on PATH.
#
#   scripts/with-xcode.sh npx tauri ios build --debug --target aarch64-sim --ci
#
# XCODE defaults to /Applications/Xcode.app.
set -eu
XCODE="${XCODE:-/Applications/Xcode.app}"
DEV="$XCODE/Contents/Developer"
SHIM="${TMPDIR:-/tmp}/makeshift-xcode-shim"
mkdir -p "$SHIM"
for tool in xcodebuild xcrun; do
  cat > "$SHIM/$tool" <<EOF
#!/bin/sh
DEVELOPER_DIR="$DEV" exec /usr/bin/$tool "\$@"
EOF
  chmod +x "$SHIM/$tool"
done
export DEVELOPER_DIR="$DEV"
export PATH="$SHIM:/opt/homebrew/opt/rustup/bin:$PATH"
exec "$@"
