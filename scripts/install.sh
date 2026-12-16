#!/usr/bin/env sh
# SYLA Installer for Linux and macOS
# Installs the canonical SYLA compiler (syla) from a verified SYLA release
# archive, or builds it from a SYLA source checkout with --from-source.
# Every downloaded or extracted executable must identify itself as SYLA before
# it is installed. Never downloads or installs the historical Syle compiler and
# never modifies a separate SYLE installation.

set -eu

VERSION="${SYLA_VERSION:-v1.0.0-rc.2}"
REPO="${SYLA_REPO:-MohandasKosanam/syla}"
INSTALL_DIR="${SYLA_INSTALL_DIR:-$HOME/.local/bin}"
LEGACY_VERSION="v1.0.0"
FROM_SOURCE=0

for arg in "$@"; do
  case "$arg" in
    --from-source) FROM_SOURCE=1 ;;
    --help|-h)
      echo "Usage: install.sh [--from-source]"
      echo "Env: SYLA_VERSION (default: v1.0.0-rc.2), SYLA_INSTALL_DIR (default: ~/.local/bin),"
      echo "     SYLA_ARCHIVE (local syla-*.tar.gz with a .sha256 sidecar),"
      echo "     SYLA_NO_PROFILE_UPDATE=1 (do not add INSTALL_DIR to ~/.profile)"
      exit 0
      ;;
  esac
done

verify_syla_binary() {
  bin="$1"
  if [ ! -f "$bin" ]; then
    echo "Expected SYLA executable not found: $bin" >&2
    exit 1
  fi
  chmod +x "$bin" 2>/dev/null || true
  ver="$("$bin" --version 2>&1 | head -n 1 || true)"
  case "$ver" in
    SYLA\ *) ;;
    *)
      echo "Executable does not identify as SYLA ($ver); refusing to install it." >&2
      exit 1
      ;;
  esac
  if printf '%s' "$ver" | grep -qi 'syle'; then
    echo "Executable reports legacy Syle identity ($ver); refusing to install it." >&2
    exit 1
  fi
  printf '%s\n' "$ver"
}

update_profile_path() {
  case ":$PATH:" in
    *":$INSTALL_DIR:"*) return ;;
  esac
  if [ "${SYLA_NO_PROFILE_UPDATE:-0}" = "1" ]; then
    echo "Add \`export PATH=\"$INSTALL_DIR:\$PATH\"\` to your shell profile."
    return
  fi
  PROFILE="$HOME/.profile"
  if touch "$PROFILE" 2>/dev/null && ! grep -Fq "# SYLA installer PATH" "$PROFILE" 2>/dev/null; then
    printf '\n# SYLA installer PATH\nexport PATH="%s:$PATH"\n' "$INSTALL_DIR" >> "$PROFILE" 2>/dev/null || true
    echo "Added $INSTALL_DIR to PATH in $PROFILE (open a new shell to use syla)."
  else
    echo "Add \`export PATH=\"$INSTALL_DIR:\$PATH\"\` to your shell profile."
  fi
}

# If invoked inside a SYLA source checkout (or --from-source requested), build from source.
# An explicit local archive (SYLA_ARCHIVE) takes precedence over checkout auto-detection.
if [ "$FROM_SOURCE" -eq 1 ] || { [ -z "${SYLA_ARCHIVE:-}" ] && [ -f "Cargo.toml" ] && grep -q "syla_cli" "Cargo.toml" 2>/dev/null; }; then
  echo "Building SYLA from local source..."
  cargo build --release --locked --bin syla
  built="target/release/syla"
  version_line="$(verify_syla_binary "$built")"
  echo "Verified local build: $version_line"
  mkdir -p "$INSTALL_DIR"
  cp "$built" "$INSTALL_DIR/syla"
  chmod 755 "$INSTALL_DIR/syla"
  update_profile_path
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
  case "$ARCHIVE" in
    syla-*) ;;
    *) echo "Refusing archive '$ARCHIVE': only canonical 'syla-*' archives can be installed." >&2; exit 1 ;;
  esac
  case "$ARCHIVE" in
    *[Ss][Yy][Ll][Ee]*) echo "Refusing archive '$ARCHIVE': legacy identity." >&2; exit 1 ;;
  esac
  if [ ! -f "$SYLA_ARCHIVE" ] || [ ! -f "$SYLA_ARCHIVE.sha256" ]; then
    echo "Archive or checksum sidecar not found: $SYLA_ARCHIVE" >&2
    exit 1
  fi
  cp "$SYLA_ARCHIVE" "$TMP_DIR/$ARCHIVE"
  cp "$SYLA_ARCHIVE.sha256" "$TMP_DIR/${ARCHIVE}.sha256"
else
  if [ "$VERSION" = "1.0.0" ]; then VERSION="$LEGACY_VERSION"; fi
  if [ "$VERSION" = "$LEGACY_VERSION" ]; then
    echo "Version $LEGACY_VERSION is the historical Syle release and contains no SYLA archives. Use a SYLA release candidate such as v1.0.0-rc.2 (or --from-source)." >&2
    exit 1
  fi
  OS="$(uname -s)"
  ARCH="$(uname -m)"
  case "$OS/$ARCH" in
    Linux/x86_64)   TARGET="x86_64-unknown-linux-gnu" ;;
    Darwin/arm64)   TARGET="aarch64-apple-darwin" ;;
    Darwin/x86_64)  TARGET="x86_64-apple-darwin" ;;
    *)
      echo "Prebuilt binary unavailable for $OS/$ARCH; install Rust and run \`cargo install --path crates/syla_cli\`, or build from source." >&2
      exit 1
      ;;
  esac
  ARCHIVE="syla-${VERSION}-${TARGET}.tar.gz"
  URL="https://github.com/${REPO}/releases/download/${VERSION}/${ARCHIVE}"
  echo "Downloading $URL..."
  if ! curl -fsSL "$URL" -o "$TMP_DIR/$ARCHIVE" 2>/dev/null \
     || ! curl -fsSL "${URL}.sha256" -o "$TMP_DIR/${ARCHIVE}.sha256" 2>/dev/null; then
    echo "No published SYLA release archive was found at $URL. No legacy binary was installed." >&2
    echo "Build from source instead: git clone https://github.com/$REPO.git; cd syla; git checkout syle-autonomous-correction; cargo build --release --locked --bin syla" >&2
    echo "Or pass SYLA_ARCHIVE=<local syla-*.tar.gz>." >&2
    exit 1
  fi
fi

if ! (cd "$TMP_DIR" && (sha256sum -c "${ARCHIVE}.sha256" 2>/dev/null || shasum -a 256 -c "${ARCHIVE}.sha256")); then
  echo "SHA-256 checksum verification failed for $ARCHIVE" >&2
  exit 1
fi
tar -C "$TMP_DIR" -xzf "$TMP_DIR/$ARCHIVE"
version_line="$(verify_syla_binary "$TMP_DIR/syla")"
echo "Verified archive binary: $version_line"
mkdir -p "$INSTALL_DIR"
cp "$TMP_DIR/syla" "$INSTALL_DIR/syla"
chmod 755 "$INSTALL_DIR/syla"
update_profile_path
echo "Installed SYLA (${VERSION}) to $INSTALL_DIR/syla"
"$INSTALL_DIR/syla" --version
