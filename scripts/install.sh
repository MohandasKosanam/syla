#!/usr/bin/env sh
# SYLA (v1.0.0) Installer for Linux and macOS
# Supports either prebuilt GitHub release download or local `cargo build --release`.

set -eu

VERSION="${SYLA_VERSION:-v1.0.0}"
REPO="${SYLA_REPO:-MohandasKosanam/syla}"
INSTALL_DIR="${SYLA_INSTALL_DIR:-$HOME/.local/bin}"
FROM_SOURCE=0

for arg in "$@"; do
  case "$arg" in
    --from-source) FROM_SOURCE=1 ;;
    --help|-h)
      echo "Usage: install.sh [--from-source]"
      echo "Env: SYLA_VERSION (default: v1.0.0), SYLA_INSTALL_DIR (default: ~/.local/bin)"
      exit 0
      ;;
  esac
done

mkdir -p "$INSTALL_DIR"

# If invoked inside a SYLA source checkout (or --from-source requested), build from source.
if [ "$FROM_SOURCE" -eq 1 ] || [ -f "Cargo.toml" ] && grep -q "syla_cli" "Cargo.toml" 2>/dev/null; then
  echo "Building SYLA from local source..."
  cargo build --release --bin syla
  cp "target/release/syla" "$INSTALL_DIR/syla"
  chmod +x "$INSTALL_DIR/syla"
  echo "Installed SYLA to $INSTALL_DIR/syla"
  "$INSTALL_DIR/syla" --version
  exit 0
fi

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

# Local archive mode: SYLA_ARCHIVE points at a built archive and its
# .sha256 sidecar; the checksum is still verified before extraction.
if [ -n "${SYLA_ARCHIVE:-}" ]; then
  ARCHIVE="$(basename "$SYLA_ARCHIVE")"
  if [ ! -f "$SYLA_ARCHIVE" ] || [ ! -f "$SYLA_ARCHIVE.sha256" ]; then
    echo "Archive or checksum sidecar not found: $SYLA_ARCHIVE" >&2
    exit 1
  fi
  cp "$SYLA_ARCHIVE" "$TMP_DIR/$ARCHIVE"
  cp "$SYLA_ARCHIVE.sha256" "$TMP_DIR/${ARCHIVE}.sha256"
else
  OS="$(uname -s)"
  ARCH="$(uname -m)"
  case "$OS/$ARCH" in
    Linux/x86_64)   TARGET="x86_64-unknown-linux-gnu" ;;
    Darwin/arm64)   TARGET="aarch64-apple-darwin" ;;
    Darwin/x86_64)  TARGET="x86_64-apple-darwin" ;;
    *)
      echo "Prebuilt binary unavailable for $OS/$ARCH; install Rust and run \`cargo install --path crates/syla_cli\`." >&2
      exit 1
      ;;
  esac
  ARCHIVE="syla-${VERSION}-${TARGET}.tar.gz"
  URL="https://github.com/${REPO}/releases/download/${VERSION}/${ARCHIVE}"
  echo "Downloading $URL..."
  curl -fsSL "$URL" -o "$TMP_DIR/$ARCHIVE"
  curl -fsSL "${URL}.sha256" -o "$TMP_DIR/${ARCHIVE}.sha256"
fi

if ! (cd "$TMP_DIR" && (sha256sum -c "${ARCHIVE}.sha256" 2>/dev/null || shasum -a 256 -c "${ARCHIVE}.sha256")); then
  echo "SHA-256 checksum verification failed for $ARCHIVE" >&2
  exit 1
fi
tar -C "$TMP_DIR" -xzf "$TMP_DIR/$ARCHIVE"
cp "$TMP_DIR/syla" "$INSTALL_DIR/syla"
chmod +x "$INSTALL_DIR/syla"

echo "Installed SYLA (${VERSION}) to $INSTALL_DIR/syla"
case ":$PATH:" in
  *":$INSTALL_DIR:"*) ;;
  *) echo "Add \`export PATH=\"$INSTALL_DIR:\$PATH\"\` to your shell profile." ;;
esac
"$INSTALL_DIR/syla" --version
