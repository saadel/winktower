#!/bin/sh
set -eu

REPO="saadel/winktower"
BIN_DIR="${HOME}/.local/bin"
SYSTEMD_DIR="${XDG_CONFIG_HOME:-${HOME}/.config}/systemd/user"
SERVICE_URL="https://raw.githubusercontent.com/${REPO}/main/scripts/towerd.service"

need() {
  command -v "$1" >/dev/null 2>&1 || {
    echo "error: required command not found: $1" >&2
    exit 1
  }
}

need curl
need tar
need uname

OS="$(uname -s)"
if [ "$OS" != "Linux" ]; then
  echo "error: this installer is for Linux (detected ${OS}). On macOS, use Homebrew:" >&2
  echo "  brew tap saadel/winktower https://github.com/${REPO}" >&2
  echo "  brew install saadel/winktower/winktower" >&2
  exit 1
fi

case "$(uname -m)" in
  x86_64|amd64) ARCH="x86_64" ;;
  aarch64|arm64) ARCH="arm64" ;;
  *)
    echo "error: unsupported architecture: $(uname -m)" >&2
    exit 1
    ;;
esac

TARBALL="towerd-linux-${ARCH}.tar.gz"
URL="https://github.com/${REPO}/releases/latest/download/${TARBALL}"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

echo "Downloading ${TARBALL}..."
curl -fsSL "$URL" -o "${TMP}/${TARBALL}"
tar -xzf "${TMP}/${TARBALL}" -C "$TMP" towerd

mkdir -p "$BIN_DIR"
install -m 0755 "${TMP}/towerd" "${BIN_DIR}/towerd"
echo "Installed ${BIN_DIR}/towerd"

if command -v systemctl >/dev/null 2>&1 && systemctl --user show-environment >/dev/null 2>&1; then
  mkdir -p "$SYSTEMD_DIR"
  curl -fsSL "$SERVICE_URL" -o "${SYSTEMD_DIR}/towerd.service"
  systemctl --user daemon-reload
  systemctl --user enable --now towerd
  echo "Enabled and started systemd user service: towerd.service"
  if command -v loginctl >/dev/null 2>&1; then
    LINGER="$(loginctl show-user "${USER:-$(id -un)}" -p Linger --value 2>/dev/null || echo "")"
    if [ "$LINGER" != "yes" ]; then
      echo "Tip: keep towerd running after logout with:"
      echo "  loginctl enable-linger \"\$USER\""
    fi
  fi
else
  echo "systemd user session not detected; skipping service install."
  echo "Run manually with: ${BIN_DIR}/towerd serve"
fi

case ":${PATH}:" in
  *":${BIN_DIR}:"*) ;;
  *)
    echo
    echo "Add ${BIN_DIR} to your PATH:"
    echo "  export PATH=\"${BIN_DIR}:\$PATH\""
    ;;
esac

echo
echo "Next steps:"
echo "  towerd connect --all    # wire your coding agents"
echo "  towerd pair --qr        # scan from your phone browser (or add --ios)"
echo "  towerd doctor           # verify daemon, network, and hooks"
