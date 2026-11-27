#!/usr/bin/env sh
set -eu

REPO="iqbalmu/xmres"
BIN_NAME="xmres"

usage() {
  cat <<'EOF'
Install xmres

Usage:
  curl -fsSL https://raw.githubusercontent.com/iqbalmu/xmres/master/install.sh | sh

Environment variables:
  XMRES_VERSION      Optional release tag (e.g. v0.2.0). Defaults to latest release.
  XMRES_INSTALL_DIR  Destination directory (default: ~/.local/bin or /usr/local/bin).
EOF
}

if [ "${1:-}" = "-h" ] || [ "${1:-}" = "--help" ]; then
  usage
  exit 0
fi

detect_target() {
  os="$(uname -s)"
  arch="$(uname -m)"

  case "$os" in
    Linux)  os_part="unknown-linux-gnu" ;;
    Darwin) os_part="apple-darwin" ;;
    *)
      echo "Unsupported OS: $os" >&2
      return 1
      ;;
  esac

  case "$arch" in
    x86_64|amd64)  arch_part="x86_64" ;;
    aarch64|arm64) arch_part="aarch64" ;;
    *)
      echo "Unsupported architecture: $arch" >&2
      return 1
      ;;
  esac

  echo "${arch_part}-${os_part}"
}

resolve_install_dir() {
  if [ -n "${XMRES_INSTALL_DIR:-}" ]; then
    echo "$XMRES_INSTALL_DIR"
    return
  fi
  if [ -d "$HOME/.local/bin" ] || mkdir -p "$HOME/.local/bin" 2>/dev/null; then
    echo "$HOME/.local/bin"
    return
  fi
  if [ -w "/usr/local/bin" ]; then
    echo "/usr/local/bin"
    return
  fi
  echo "$HOME/.cargo/bin"
}

fetch_latest_tag() {
  curl -fsSL "https://api.github.com/repos/${REPO}/releases/latest" \
    | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' \
    | head -n 1
}

TARGET="$(detect_target)"
INSTALL_DIR="$(resolve_install_dir)"
TAG="${XMRES_VERSION:-}"

if [ -z "$TAG" ]; then
  TAG="$(fetch_latest_tag || true)"
fi

mkdir -p "$INSTALL_DIR"

ASSET="xmres-${TARGET}.tar.gz"
if [ -n "$TAG" ]; then
  URL="https://github.com/${REPO}/releases/download/${TAG}/${ASSET}"
else
  URL="https://github.com/${REPO}/releases/latest/download/${ASSET}"
fi

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

echo "Installing ${BIN_NAME} (${TAG:-latest}) for ${TARGET}..."

if curl -fsSL "$URL" -o "${TMP_DIR}/${ASSET}" 2>/dev/null; then
  if curl -fsSL "${URL}.sha256" -o "${TMP_DIR}/${ASSET}.sha256" 2>/dev/null; then
    if command -v sha256sum >/dev/null 2>&1; then
      (cd "$TMP_DIR" && sha256sum -c "${ASSET}.sha256")
    elif command -v shasum >/dev/null 2>&1; then
      (cd "$TMP_DIR" && shasum -a 256 -c "${ASSET}.sha256")
    fi
  fi
  tar -xzf "${TMP_DIR}/${ASSET}" -C "$TMP_DIR"
  if [ ! -f "${TMP_DIR}/${BIN_NAME}" ]; then
    echo "Archive did not contain ${BIN_NAME}" >&2
    exit 1
  fi
  chmod +x "${TMP_DIR}/${BIN_NAME}"
  mv "${TMP_DIR}/${BIN_NAME}" "${INSTALL_DIR}/${BIN_NAME}"
  echo "Installed ${BIN_NAME} to ${INSTALL_DIR}/${BIN_NAME}"
else
  echo "No prebuilt release binary found at ${URL}."
  if command -v cargo >/dev/null 2>&1; then
    echo "Falling back to cargo install from source..."
    if [ -n "$TAG" ]; then
      cargo install --git "https://github.com/${REPO}.git" --tag "$TAG" --force
    else
      cargo install --git "https://github.com/${REPO}.git" --force
    fi
    exit 0
  else
    echo "Please install Rust/Cargo (https://rustup.rs) or download a release binary from https://github.com/${REPO}/releases" >&2
    exit 1
  fi
fi

case ":${PATH}:" in
  *":${INSTALL_DIR}:"*) ;;
  *)
    echo ""
    echo "Note: ${INSTALL_DIR} is not in your PATH. Add it with:"
    echo "  export PATH=\"${INSTALL_DIR}:\$PATH\""
    ;;
esac
