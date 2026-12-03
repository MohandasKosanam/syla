#!/usr/bin/env sh
# Syle (v1.0.0) Installer for Linux and macOS
# Supports either prebuilt GitHub release download or local `cargo build --release`.

set -eu

VERSION="${SYLE_VERSION:-v1.0.0}"
REPO="${SYLE_REPO:-MohandasKosanam/syle-a}"
INSTALL_DIR="${SYLE_INSTALL_DIR:-$HOME/.local/bin}"
FROM_SOURCE=0

for arg in "$@"; do
  case "$arg" in
    --from-source) FROM_SOURCE=1 ;;
    --help|-h)
      echo "Usage: install.sh [--from-source]"
      echo "Env: SYLE_VERSION (default: v1.0.0), SYLE_INSTALL_DIR (default: ~/.local/bin)"
      exit 0
      ;;
  esac
done

mkdir -p "$INSTALL_DIR"

# If invoked inside a Syle source checkout (or --from-source requested), build from source.
if [ "$FROM_SOURCE" -eq 1 ] || [ -f "Cargo.toml" ] && grep -q "syle_cli" "Cargo.toml" 2>/dev/null; then
  echo "Building Syle from local source..."
  cargo build --release --bin syle
  cp "target/release/syle" "$INSTALL_DIR/syle"
  chmod +x "$INSTALL_DIR/syle"
  echo "Installed Syle to $INSTALL_DIR/syle"
  "$INSTALL_DIR/syle" --version
  exit 0
fi

OS="$(uname -s)"
ARCH="$(uname -m)"
case "$OS/$ARCH" in
  Linux/x86_64)   TARGET="x86_64-unknown-linux-gnu" ;;
  Darwin/arm64)   TARGET="aarch64-apple-darwin" ;;
  Darwin/x86_64)  TARGET="x86_64-apple-darwin" ;;
  *)
    echo "Prebuilt binary unavailable for $OS/$ARCH; install Rust and run \`cargo install --path crates/syle_cli\`."
    exit 1
    ;;
esac

ARCHIVE="syle-${VERSION}-${TARGET}.tar.gz"
URL="https://github.com/${REPO}/releases/download/${VERSION}/${ARCHIVE}"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

echo "Downloading $URL..."
curl -fsSL "$URL" -o "$TMP_DIR/$ARCHIVE"
curl -fsSL "${URL}.sha256" -o "$TMP_DIR/${ARCHIVE}.sha256"

(cd "$TMP_DIR" && (sha256sum -c "${ARCHIVE}.sha256" 2>/dev/null || shasum -a 256 -c "${ARCHIVE}.sha256"))
tar -C "$TMP_DIR" -xzf "$TMP_DIR/$ARCHIVE"
cp "$TMP_DIR/syle" "$INSTALL_DIR/syle"
chmod +x "$INSTALL_DIR/syle"

echo "Installed Syle (${VERSION}) to $INSTALL_DIR/syle"
case ":$PATH:" in
  *":$INSTALL_DIR:"*) ;;
  *) echo "Add \`export PATH=\"$INSTALL_DIR:\$PATH\"\` to your shell profile." ;;
esac
"$INSTALL_DIR/syle" --version
