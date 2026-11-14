#!/usr/bin/env bash
set -euo pipefail

YES=0
SKIP_BUILD=0
HELP=0
VERBOSE=0
for arg in "$@"; do
  case "$arg" in
    --yes) YES=1 ;;
    --skip-build) SKIP_BUILD=1 ;;
    --no-pause) ;;
    --verbose) VERBOSE=1 ;;
    --help) HELP=1 ;;
    *)
      echo "error: unknown flag: $arg" >&2
      exit 2
      ;;
  esac
done

if [ "$HELP" = 1 ]; then
  cat <<'EOF'
Usage: scripts/install.sh [--yes] [--skip-build] [--no-pause] [--verbose] [--help]

Build the Rovue CLI and run optional install steps.

Flags:
  --yes         Accept the default (Yes) for every prompt; never block on input.
  --skip-build  Skip the cargo build step.
  --no-pause    Accepted for symmetry with install.bat; nothing to pause here.
  --verbose     Restore the environment block and live tool output.
  --help        Print this usage and exit 0.
EOF
  exit 0
fi

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

VERSION="$(awk -F'"' '/^\[workspace\.package\]/{f=1} f && /^version = "/{print $2; exit}' Cargo.toml)"
if [ -z "$VERSION" ]; then
  echo "error: could not read version from Cargo.toml" >&2
  exit 1
fi

case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*) IS_WIN=1 ;;
  *) IS_WIN=0 ;;
esac

get_version() {
  case "$1" in
    cargo)
      if command -v cargo >/dev/null 2>&1; then cargo --version 2>/dev/null | awk '{print $2}'; else echo "not found"; fi ;;
    rustc)
      if command -v rustc >/dev/null 2>&1; then rustc --version 2>/dev/null | awk '{print $2}'; else echo "not found"; fi ;;
    node)
      if command -v node >/dev/null 2>&1; then node --version 2>/dev/null; else echo "not found"; fi ;;
    npm)
      if command -v npm >/dev/null 2>&1; then npm --version 2>/dev/null; else echo "not found"; fi ;;
    code)
      if command -v code >/dev/null 2>&1; then code --version 2>/dev/null | head -n1; else echo "not found"; fi ;;
  esac
}

if [ "$VERBOSE" = 1 ]; then
  echo "rovue $VERSION"
  echo ""
  echo "environment"
  for t in cargo rustc node npm code; do
    v="$(get_version "$t")"
    printf "  %-11s%s\n" "$t" "$v"
  done
else
  echo "rovue $VERSION"
fi

BIN=""
if [ "$IS_WIN" = 1 ]; then
  if [ -f "target/release/rovue.exe" ]; then BIN="target/release/rovue.exe"; fi
else
  if [ -f "target/release/rovue" ]; then BIN="target/release/rovue"; fi
fi

human_size() {
  local b="$1"
  awk -v b="$b" 'BEGIN{ if(b>=1048576) printf "%.1f MB", b/1048576; else if(b>=1024) printf "%.1f KB", b/1024; else printf "%d B", b }'
}

stage_nvim_plugin() {
  rm -rf build/rovue.nvim
  mkdir -p build/rovue.nvim
  cp -R editors/nvim/. build/rovue.nvim/
  cp LICENSE build/rovue.nvim/LICENSE
}

DOIT=1
NO_TTY=""
ask() {
  local label="$1"
  if [ "$YES" = 1 ]; then
    printf "? %s (Y/n)" "$label"
    echo ""
    DOIT=1
    return
  fi
  printf "? %s (Y/n) " "$label"
  local answer=""
  if ! read -r answer; then
    answer=""
    printf "\n"
    if [ -z "${NO_TTY:-}" ]; then
      NO_TTY=1
      printf "  note    stdin is not a terminal: the remaining prompts take their default answer\n"
    fi
  fi
  local lc
  lc="$(printf '%s' "$answer" | tr '[:upper:]' '[:lower:]')"
  case "$lc" in
    n|no) DOIT=0 ;;
    *) DOIT=1 ;;
  esac
}
# building the cli
echo ""
echo "  building the cli"
if [ "$SKIP_BUILD" = 0 ]; then
  set +e
  if [ "$VERBOSE" = 1 ]; then
    cargo build --release --locked --package rovue-cli
    rc=$?
  else
    out="$(cargo build --release --locked --package rovue-cli 2>&1)"
    rc=$?
    if [ "$rc" -ne 0 ]; then
      printf '%s\n' "$out" | sed 's/^/    /'
    fi
  fi
  set -e
  if [ "$rc" -ne 0 ]; then
    echo "    failed  cargo exited with $rc"
  else
    if [ "$IS_WIN" = 1 ]; then BIN="target/release/rovue.exe"; else BIN="target/release/rovue"; fi
    if [ ! -f "$BIN" ]; then
      echo "    failed  binary not found"
    else
      SIZE="$(wc -c < "$BIN" | tr -d ' ')"
      HSIZE="$(human_size "$SIZE")"
      printf "    ok      %s   %s\n" "$BIN" "$HSIZE"
    fi
  fi
else
  if [ "$IS_WIN" = 1 ]; then
    if [ -z "$BIN" ] && [ -f "target/release/rovue.exe" ]; then BIN="target/release/rovue.exe"; fi
  else
    if [ -z "$BIN" ] && [ -f "target/release/rovue" ]; then BIN="target/release/rovue"; fi
  fi
  if [ -z "$BIN" ] || [ ! -f "$BIN" ]; then
    echo "    failed  binary not found"
  else
    SIZE="$(wc -c < "$BIN" | tr -d ' ')"
    HSIZE="$(human_size "$SIZE")"
    printf "    ok      %s   %s\n" "$BIN" "$HSIZE"
  fi
fi

if [ -z "$BIN" ]; then
  if [ "$IS_WIN" = 1 ] && [ -f "target/release/rovue.exe" ]; then
    BIN="target/release/rovue.exe"
  elif [ -f "target/release/rovue" ]; then
    BIN="target/release/rovue"
  fi
fi
# Step 1
echo ""
LABEL="install the cli on PATH"
if [ -z "$BIN" ] || [ ! -f "$BIN" ]; then
  echo "    failed  binary not found"
  S1="failed"; D1="binary not found"
else
  ask "$LABEL"
  if [ "$DOIT" = 0 ]; then
    echo "    skipped"
    S1="skipped"; D1=""
  else
    if [ "$IS_WIN" = 1 ]; then
      if [ -n "${CARGO_HOME:-}" ]; then
        DESTDIR="$CARGO_HOME/bin"
      elif [ -n "${USERPROFILE:-}" ]; then
        DESTDIR="$USERPROFILE/.cargo/bin"
      else
        DESTDIR="$HOME/.cargo/bin"
      fi
    else
      DESTDIR="$HOME/.local/bin"
    fi
    DESTDIR="${DESTDIR//\\//}"
    mkdir -p "$DESTDIR"
    BINNAME="$(basename "$BIN")"
    DESTBIN="$DESTDIR/$BINNAME"
    cp -f "$BIN" "$DESTBIN"
    if [ "$IS_WIN" = 0 ]; then
      chmod +x "$DESTBIN"
    fi
    echo "    ok      $DESTBIN"
    S1="ok"; D1="$DESTBIN"
  fi
fi

# Step 2
echo ""
LABEL="build the roblox studio plugin"
if [ -z "$BIN" ] || [ ! -f "$BIN" ]; then
  echo "    failed  binary not found"
  S2="failed"; D2="binary not found"
else
  ask "$LABEL"
  if [ "$DOIT" = 0 ]; then
    echo "    skipped"
    S2="skipped"; D2=""
  else
    mkdir -p build
    set +e
    if [ "$VERBOSE" = 1 ]; then
      "$BIN" build --path plugin/src --output build/rovue-roblox-plugin.rbxm --target model
      rc=$?
    else
      out="$("$BIN" build --path plugin/src --output build/rovue-roblox-plugin.rbxm --target model 2>&1)"
      rc=$?
      if [ "$rc" -ne 0 ]; then
        printf '%s\n' "$out" | sed 's/^/    /'
      fi
    fi
    set -e
    if [ "$rc" -eq 0 ]; then
      echo "    ok      build/rovue-roblox-plugin.rbxm"
      S2="ok"; D2="build/rovue-roblox-plugin.rbxm"
    else
      echo "    failed  $rc"
      S2="failed"; D2="$rc"
    fi
  fi
fi
# Step 3
echo ""
LABEL="install the roblox studio plugin"
if [ -z "$BIN" ] || [ ! -f "$BIN" ]; then
  echo "    failed  binary not found"
  S3="failed"; D3="binary not found"
else
  ask "$LABEL"
  if [ "$DOIT" = 0 ]; then
    echo "    skipped"
    S3="skipped"; D3=""
  else
    case "$(uname -s)" in
      MINGW*|MSYS*|CYGWIN*) STUDIO_DIR="${LOCALAPPDATA:-$HOME/AppData/Local}/Roblox/Plugins" ;;
      Darwin) STUDIO_DIR="$HOME/Library/Application Support/Roblox/Plugins" ;;
      *) STUDIO_DIR="" ;;
    esac
    STUDIO_DIR="${STUDIO_DIR//\\//}"
    BUILD_FAILED=0
    if [ ! -f "build/rovue-roblox-plugin.rbxm" ]; then
      mkdir -p build
      set +e
      if [ "$VERBOSE" = 1 ]; then
        "$BIN" build --path plugin/src --output build/rovue-roblox-plugin.rbxm --target model
        rc=$?
      else
        out="$("$BIN" build --path plugin/src --output build/rovue-roblox-plugin.rbxm --target model 2>&1)"
        rc=$?
        if [ "$rc" -ne 0 ]; then
          printf '%s\n' "$out" | sed 's/^/    /'
        fi
      fi
      set -e
      if [ "$rc" -ne 0 ]; then
        echo "    failed  $rc"
        S3="failed"; D3="$rc"
        BUILD_FAILED=1
      fi
    fi
    if [ "$BUILD_FAILED" = 0 ]; then
      if [ -z "$STUDIO_DIR" ]; then
        echo "    ok      build/rovue-roblox-plugin.rbxm"
        S3="ok"; D3="build/rovue-roblox-plugin.rbxm"
        echo "    note    import build/rovue-roblox-plugin.rbxm into roblox studio"
      else
        mkdir -p "$STUDIO_DIR"
        set +e
        cp "build/rovue-roblox-plugin.rbxm" "$STUDIO_DIR/Rovue.rbxm"
        rc=$?
        set -e
        if [ "$rc" -ne 0 ]; then
          echo "    failed  copy failed"
          S3="failed"; D3="copy failed"
        else
          # An earlier version of this script installed the model under its long
          # name. Studio would load both copies, so the old one is removed.
          rm -f "$STUDIO_DIR/rovue-roblox-plugin.rbxm"
          # The XML flavour of the same plugin is a second copy: Studio loads
          # every model in that folder, so it would show as a second plugin.
          rm -f "$STUDIO_DIR/Rovue.rbxmx"
          DEST="$STUDIO_DIR/Rovue.rbxm"
          DEST="${DEST//\\//}"
          echo "    ok      $DEST"
          echo "    note    restart roblox studio to load the plugin"
          S3="ok"; D3="$DEST"
        fi
      fi
    fi
  fi
fi
# Step 4
echo ""
if ! command -v npm >/dev/null 2>&1; then
  echo "    failed  npm not found"
  S4="failed"; D4="npm not found"
else
  LABEL="build the vs code extension"
  ask "$LABEL"
  if [ "$DOIT" = 0 ]; then
    echo "    skipped"
    S4="skipped"; D4=""
  else
    cd "$ROOT/editors/vscode"
    LICENSE_EXISTED=0
    README_EXISTED=0
    [ -f LICENSE ] && LICENSE_EXISTED=1
    [ -f README.md ] && README_EXISTED=1
    cp "$ROOT/LICENSE" LICENSE
    sed -E 's/<img[^>]*>//g' "$ROOT/README.md" | sed '/\.svg/d' > README.md

    set +e
    if [ "$VERBOSE" = 1 ]; then
      npm ci
      rc=$?
      if [ "$rc" -ne 0 ]; then
        npm install
        rc=$?
      fi
      if [ "$rc" -eq 0 ]; then
        npm run compile
        rc=$?
      fi
    else
      out="$(npm ci 2>&1)"
      rc=$?
      if [ "$rc" -ne 0 ]; then
        printf '%s\n' "$out" | sed 's/^/    /'
        out2="$(npm install 2>&1)"
        rc2=$?
        if [ "$rc2" -ne 0 ]; then
          printf '%s\n' "$out2" | sed 's/^/    /'
        fi
        rc=$rc2
      fi
      if [ "$rc" -eq 0 ]; then
        out3="$(npm run compile 2>&1)"
        rc=$?
        if [ "$rc" -ne 0 ]; then
          printf '%s\n' "$out3" | sed 's/^/    /'
        fi
      fi
    fi
    set -e
    if [ "$rc" -eq 0 ]; then
      VSCODE_VERSION="$(sed -n 's/^[[:space:]]*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' package.json 2>/dev/null | head -n1 || true)"
      if [ -z "$VSCODE_VERSION" ]; then
        rc=1
        VERSION_MISSING=1
      else
        set +e
        if [ "$VERBOSE" = 1 ]; then
          mkdir -p "$ROOT/build"
         npx --yes @vscode/vsce package --no-dependencies --out "$ROOT/build/rovue-vscode-$VSCODE_VERSION.vsix"
          rc=$?
        else
          mkdir -p "$ROOT/build"
          out4="$(npx --yes @vscode/vsce package --no-dependencies --out "$ROOT/build/rovue-vscode-$VSCODE_VERSION.vsix" 2>&1)"
          rc=$?
          if [ "$rc" -ne 0 ]; then
            printf '%s\n' "$out4" | sed 's/^/    /'
          fi
        fi
        set -e
      fi
    fi
    if [ "$LICENSE_EXISTED" = 0 ]; then rm -f LICENSE; fi
    if [ "$README_EXISTED" = 0 ]; then rm -f README.md; fi
    cd "$ROOT"
    if [ "$rc" -eq 0 ]; then
      echo "    ok      build/rovue-vscode-$VSCODE_VERSION.vsix"
      S4="ok"; D4="build/rovue-vscode-$VSCODE_VERSION.vsix"
    else
      if [ "${VERSION_MISSING:-0}" = 1 ]; then
        echo "    failed  version not found"
        S4="failed"; D4="version not found"
      else
        echo "    failed  $rc"
        S4="failed"; D4="$rc"
      fi
    fi
  fi
fi
# Step 5
echo ""
VSIX=""
# The package to install is the one this extension is currently built at, not
# whichever .vsix sorts first: "rovue-vscode-0.1.5.vsix" sorts before
# "rovue-vscode-0.2.1.vsix", so a stale package left in build/ used to win and
# the freshly built one was never installed.
VSCODE_VERSION="$(sed -n 's/^[[:space:]]*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$ROOT/editors/vscode/package.json" 2>/dev/null | head -n1 || true)"
if [ -n "$VSCODE_VERSION" ] && [ -f "$ROOT/build/rovue-vscode-$VSCODE_VERSION.vsix" ]; then
  VSIX="$ROOT/build/rovue-vscode-$VSCODE_VERSION.vsix"
else
  # Fallback: the newest package, never the first one alphabetically.
  for f in "$ROOT"/build/rovue-vscode-*.vsix; do
    if [ -f "$f" ] && { [ -z "$VSIX" ] || [ "$f" -nt "$VSIX" ]; }; then VSIX="$f"; fi
  done
fi
if [ -z "$VSIX" ]; then
  echo "    failed  vsix not found"
  S5="failed"; D5="vsix not found"
else
  if ! command -v code >/dev/null 2>&1 && ! command -v code.cmd >/dev/null 2>&1; then
    echo "    failed  vs code cli not found"
    S5="failed"; D5="vs code cli not found"
  else
    LABEL="install the vs code extension"
    ask "$LABEL"
    if [ "$DOIT" = 0 ]; then
      echo "    skipped"
      S5="skipped"; D5=""
    else
      CODECMD="code"
      if ! command -v code >/dev/null 2>&1; then CODECMD="code.cmd"; fi
      set +e
      if [ "$VERBOSE" = 1 ]; then
        "$CODECMD" --install-extension "$VSIX" --force
        rc=$?
      else
        out="$("$CODECMD" --install-extension "$VSIX" --force 2>&1)"
        rc=$?
        if [ "$rc" -ne 0 ]; then
          printf '%s\n' "$out" | sed 's/^/    /'
        fi
      fi
      set -e
      if [ "$rc" -eq 0 ]; then
        echo "    ok      furymob-git.rovue-vscode"
        S5="ok"; D5="furymob-git.rovue-vscode"
      else
        echo "    failed  $rc"
        S5="failed"; D5="$rc"
      fi
    fi
  fi
fi
# Step 6
echo ""
LABEL="build the neovim plugin"
ask "$LABEL"
if [ "$DOIT" = 0 ]; then
  echo "    skipped"
  S6="skipped"; D6=""
else
  set +e
  stage_nvim_plugin
  rc=$?
  set -e
  if [ "$rc" -eq 0 ] && [ -f "build/rovue.nvim/lua/rovue/init.lua" ]; then
    echo "    ok      build/rovue.nvim"
    S6="ok"; D6="build/rovue.nvim"
  else
    echo "    failed  copy failed"
    S6="failed"; D6="copy failed"
  fi
fi
# Step 7
echo ""
LABEL="install the neovim plugin"
ask "$LABEL"
if [ "$DOIT" = 0 ]; then
  echo "    skipped"
  S7="skipped"; D7=""
else
  if [ "$IS_WIN" = 1 ]; then
    NVIM_DATA="${LOCALAPPDATA:-$HOME/AppData/Local}/nvim-data"
  else
    NVIM_DATA="${XDG_DATA_HOME:-$HOME/.local/share}/nvim"
  fi
  NVIM_DATA="${NVIM_DATA//\\//}"
  DEST="$NVIM_DATA/site/pack/rovue/start/rovue.nvim"
  set +e
  if [ ! -f "build/rovue.nvim/lua/rovue/init.lua" ]; then
    stage_nvim_plugin
  fi
  rc=$?
  if [ "$rc" -eq 0 ]; then
    rm -rf "$DEST"
    mkdir -p "$NVIM_DATA/site/pack/rovue/start"
    mkdir -p "$DEST"
    cp -R build/rovue.nvim/. "$DEST/"
    rc=$?
  fi
  set -e
  if [ "$rc" -eq 0 ]; then
    if command -v nvim >/dev/null 2>&1; then
      nvim --headless -u NONE \
        -c "lua vim.cmd('helptags ' .. vim.fn.fnameescape([[$DEST/doc]]))" \
        -c "qa!" >/dev/null 2>&1 || true
    fi
    echo "    ok      $DEST"
    echo "    note    restart neovim to load the plugin"
    S7="ok"; D7="$DEST"
  else
    echo "    failed  copy failed"
    S7="failed"; D7="copy failed"
  fi
fi

echo ""
echo "  next"
echo "    rovue init      create a project"
echo "    rovue serve     start the server"



