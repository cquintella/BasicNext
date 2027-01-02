#!/usr/bin/env bash
# Basic Next installer for Linux and macOS.
#
# Installs the `bni` (interpreter), `bnc` (compiler) and `bnr` (REPL) binaries plus the
# runtime files they discover
# (stdlib .bn modules, diagnostics catalog, man pages, native runtime lib)
# under a FHS prefix:
#
#   $PREFIX/bin/bni                             interpreter, check, lsp, dap
#   $PREFIX/bin/bnc                             compiler
#   $PREFIX/bin/bnr                             interactive REPL (releases from
#                                               0.6.10; skipped when a tag has none)
#   $PREFIX/lib/libbn_rt.a                      native runtime for `bnc`
#   $PREFIX/share/bn/modules/bn/*.bn            standard library modules
#   $PREFIX/share/bn/diagnostics/en-US/*.ftl    diagnostics catalog (optional;
#                                               an identical catalog is embedded)
#   $PREFIX/share/bn/licenses/*.txt              licenses of the packages inside them
#   $PREFIX/share/bn/include/bn_abi.h         C header for native libraries
#   $PREFIX/share/man/man1/{bni,bnc,bnr}.1      Unix manual pages
#
# With the standard libraries (BNMath, BNWeb and the others), which have
# releases of their own:
#
#   $PREFIX/share/bn/modules/bn/                their modules
#   $PREFIX/share/bn/lib/                       static archives, for `bnc`
#   $PREFIX/lib/<os>-<arch>/                    shared objects, for `bni` and
#                                               `bnc --dynamic-libraries`
#
# `bni` finds modules/bn and the catalog by walking upward from its own location,
# and finds libbn_rt.a next to the binary, in $PREFIX/, or in $PREFIX/lib/
# (override with BN_RT_LIB). Do not point BN_RT_LIB at a source-tree
# target/ directory for a normal install — use the prefix lib.
#
# After a successful install this script also writes, under the invoking
# user's home (override with BN_STATE_DIR):
#
#   $HOME/.basicnext/install.log     append-only log of operations performed
#   $HOME/.basicnext/uninstall.sh    script that removes the files this run installed
#   $HOME/.basicnext/install.manifest  the prefix and files of this install; a later
#                                    install to the same prefix removes those files
#                                    first, so nothing an older release shipped stays
#
# Usage:
#   ./scripts/install.sh                  # asks where to install (menu 1–4)
#   ./scripts/install.sh --prefix DIR     # non-interactive prefix
#   PREFIX=DIR ./scripts/install.sh       # same (skips the menu)
#   ./scripts/install.sh --no-build       # install already-built target/release binaries
#   ./scripts/install.sh --with-bnstd     # with the standard libraries, without asking
#   ./scripts/install.sh --without-bnstd  # the language only, without asking
#
# Without either option the script asks on the terminal, and the default is
# yes; without a terminal it installs the language only. The package of the
# libraries is checked before it is installed: its SHA-256, its list of files
# and the version of Basic Next it needs. When a check fails, nothing of the
# libraries is installed, the script says why, and the language is installed;
# with --with-bnstd the script then ends with status 1. BNSTD_VERSION selects a
# release (the latest by default) and BNSTD_RELEASE_BASE another place for its
# files, a directory or a URL.
#
# Install-location menu (when PREFIX / --prefix are unset):
#   1) $HOME/basicnext
#   2) /opt/basicnext
#   3) /usr/local
#   4) Other path…
# The prompt reads /dev/tty so `curl | bash` still works.
#
# Outside a checkout the script bootstraps itself: it resolves the latest
# release (or $BN_VERSION, e.g. v0.7.1; a 0.5 tag installs bn + bnc), downloads
# the release's SHA256SUMS and tag source tarball for the modules/catalog/man
# pages, then downloads each prebuilt binary/runtime for this OS/arch and
# verifies its SHA-256 hash against SHA256SUMS (failing closed on any mismatch).
# If the release has no prebuilt asset for this platform it builds from the
# source tarball with cargo instead.
#
# Recommended (download, verify SHA-256 from README.md, then run):
#   curl -fsSL -o install.sh https://raw.githubusercontent.com/cquintella/BasicNext/main/scripts/install.sh
#   echo "<sha256-from-README>  install.sh" | shasum -a 256 -c -   # or sha256sum -c -
#   bash install.sh
set -euo pipefail

# PREFIX left unset until --prefix / PREFIX= / the install-location menu resolves it.
PREFIX_SET=0
if [[ -n "${PREFIX:-}" ]]; then
  PREFIX_SET=1
else
  PREFIX=""
fi
BUILD=1
REPO="cquintella/BasicNext"
BNSTD_REPO="cquintella/bnstd"
# The record of the libraries' package: its version, the version of Basic Next
# it was built with and its files.
BNSTD_RECORD="share/bn/bnstd.release"
# Install the libraries: `required` (an option), `wanted` (an answer), `no`, or
# `ask` on the terminal.
BNSTD=ask
BN_STATE_DIR="${BN_STATE_DIR:-$HOME/.basicnext}"
INSTALL_LOG="$BN_STATE_DIR/install.log"
UNINSTALL_SCRIPT="$BN_STATE_DIR/uninstall.sh"
# Machine-readable record of the last install: "prefix<TAB>DIR", then one path per line.
INSTALLED_MANIFEST="$BN_STATE_DIR/install.manifest"
MANIFEST=$(mktemp)
trap 'rm -f "$MANIFEST"' EXIT

log() {
  echo "$*"
  echo "$*" >>"$INSTALL_LOG"
}

record() {
  printf '%s\n' "$1" >>"$MANIFEST"
  echo "    installed: $1" >>"$INSTALL_LOG"
}

compute_sha256() {
  local file="$1"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$file" | awk '{ print tolower($1) }'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$file" | awk '{ print tolower($1) }'
  else
    echo "error: sha256sum or shasum is required to verify package integrity" >&2
    exit 1
  fi
}

checksum_has_asset() {
  local checksums="$1"
  local asset_name="$2"
  [[ -f "$checksums" ]] && awk -v n="$asset_name" '$2 == n { found = 1; exit } END { exit(found ? 0 : 1) }' "$checksums"
}

verify_sha256() {
  local file="$1"
  local asset_name="$2"
  local checksums="$3"
  local expected actual
  expected=$(awk -v n="$asset_name" '$2 == n { print tolower($1); exit }' "$checksums")
  actual=$(compute_sha256 "$file")
  if [[ -z "$expected" || "$expected" != "$actual" ]]; then
    log "    verify $asset_name: SHA-256 FAILED (expected ${expected:-<absent>}, got $actual)"
    echo "error: SHA-256 mismatch for $asset_name (expected ${expected:-<absent>}, got $actual)" >&2
    exit 1
  fi
  log "    verify $asset_name: SHA-256 OK ($actual)"
}

fetch_release_asset() {
  local base="$1"
  local asset_name="$2"
  local dest="$3"
  if [[ -d "$base" ]]; then
    [[ -f "$base/$asset_name" ]] || return 1
    cp "$base/$asset_name" "$dest"
  else
    curl -fsSL -o "$dest" "${base%/}/$asset_name"
  fi
}

# Prints the prefix of the previous install recorded under BN_STATE_DIR, if any:
# from install.manifest, or from the PREFIX= line of an older uninstall.sh.
previous_install_prefix() {
  local line
  if [[ -f "$INSTALLED_MANIFEST" ]]; then
    line=$(head -n 1 "$INSTALLED_MANIFEST")
    printf '%s' "${line#prefix$'\t'}"
  elif [[ -f "$UNINSTALL_SCRIPT" ]]; then
    line=$(sed -n 's/^PREFIX=//p' "$UNINSTALL_SCRIPT" | head -n 1)
    # The line was written with printf %q; read it back without running it.
    printf '%b' "${line//\\/}"
  fi
}

# Prints the files the previous install of this PREFIX recorded: from
# install.manifest, or, for an install made before the manifest existed, from
# the `removed <path>` lines of its uninstall.sh.
previous_install_files() {
  if [[ -f "$INSTALLED_MANIFEST" ]]; then
    tail -n +2 "$INSTALLED_MANIFEST"
  elif [[ -f "$UNINSTALL_SCRIPT" ]]; then
    sed -n 's/.*; echo "    removed \(.*\)"; fi$/\1/p' "$UNINSTALL_SCRIPT"
  fi
}

# A reinstall removes what the previous install of this PREFIX wrote, so a
# file a newer release no longer ships (a module, a man page) does not stay
# behind and shadow the new one. Only paths below PREFIX are touched. The
# uninstall script of an install under another PREFIX is kept, renamed.
remove_previous_install() {
  local path kept removed=0 previous
  previous=$(previous_install_prefix)
  [[ -n "$previous" ]] || return 0
  if [[ "$previous" != "$PREFIX" ]]; then
    if [[ -f "$UNINSTALL_SCRIPT" ]]; then
      kept="$BN_STATE_DIR/uninstall-$(date '+%Y%m%d%H%M%S').sh"
      mv "$UNINSTALL_SCRIPT" "$kept"
      log "note: the install under $previous keeps its uninstall script: $kept"
    fi
    rm -f "$INSTALLED_MANIFEST"
    return 0
  fi
  while IFS= read -r path; do
    [[ -n "$path" && "$path" == "$PREFIX/"* ]] || continue
    # A recorded path is compared as text: one with a `.` or `..` component
    # could name a file outside PREFIX, so it is never removed.
    case "/$path/" in
      */../* | */./*) continue ;;
    esac
    if [[ -f "$path" || -L "$path" ]]; then
      $SUDO rm -f "$path"
      echo "    removed (previous install): $path" >>"$INSTALL_LOG"
      removed=$((removed + 1))
    fi
  done < <(previous_install_files)
  if ((removed > 0)); then
    log "==> Removed $removed files of the previous install under $PREFIX"
  fi
}

ask_prefix() {
  local choice custom
  if [[ ! -r /dev/tty || ! -w /dev/tty ]]; then
    echo "error: no TTY for the install-location menu; pass --prefix DIR or PREFIX=DIR" >&2
    exit 2
  fi
  {
    echo
    echo "Where should Basic Next be installed?"
    echo "  1) $HOME/basicnext"
    echo "  2) /opt/basicnext"
    echo "  3) /usr/local"
    echo "  4) Other path…"
  } > /dev/tty
  while true; do
    printf 'Choose [1-4]: ' > /dev/tty
    IFS= read -r choice < /dev/tty || true
    case "$choice" in
      1) PREFIX="$HOME/basicnext"; break ;;
      2) PREFIX="/opt/basicnext"; break ;;
      3) PREFIX="/usr/local"; break ;;
      4)
        printf 'Prefix path: ' > /dev/tty
        IFS= read -r custom < /dev/tty || true
        custom="${custom/#\~/$HOME}"
        custom="${custom%%/}"
        if [[ -z "$custom" ]]; then
          echo "error: empty path" > /dev/tty
          continue
        fi
        PREFIX="$custom"
        break
        ;;
      *) echo "Please enter 1, 2, 3, or 4." > /dev/tty ;;
    esac
  done
  echo "Installing to $PREFIX" > /dev/tty
}

ask_bnstd() {
  local answer
  # The device may exist without a terminal behind it.
  if ! { : > /dev/tty; } 2>/dev/null; then
    BNSTD=no
    log "note: no terminal to ask on; the standard libraries are not installed (use --with-bnstd)"
    return 0
  fi
  while true; do
    printf 'Install the standard libraries (BNMath, BNString, BNWeb, ...)? [Y/n]: ' > /dev/tty
    IFS= read -r answer < /dev/tty || answer=n
    case "$answer" in
      "" | y | Y | yes | Yes | YES) BNSTD=wanted; break ;;
      n | N | no | No | NO) BNSTD=no; break ;;
      *) echo "Please answer y or n." > /dev/tty ;;
    esac
  done
}

# The value of the field $2 of the package record $1.
bnstd_field() {
  awk -F '\t' -v key="$2" '$1 == key { print $2; exit }' "$1"
}

# Whether a package built with version $1 fits the version $2: the same
# MAJOR.MINOR, and no older PATCH.
bnstd_fits() {
  local wanted="$1" have="$2" number='^[0-9]+\.[0-9]+\.[0-9]+$'
  [[ "$wanted" =~ $number && "$have" =~ $number ]] || return 1
  [[ "${wanted%.*}" == "${have%.*}" ]] && ((10#${have##*.} >= 10#${wanted##*.}))
}

# Downloads the package of the libraries into $1 and checks it, for the
# interpreter $2. Prints why and fails when it may not be installed.
prepare_bnstd() {
  local dir="$1" interpreter="$2" os arch asset base expected actual path own places record wanted have
  case "$(uname -s)" in
    Darwin) os=macos ;;
    Linux) os=linux ;;
    *) echo "there is no package for this system"; return 1 ;;
  esac
  case "$(uname -m)" in
    x86_64 | amd64) arch=x86_64 ;;
    arm64 | aarch64) arch=aarch64 ;;
    *) echo "there is no package for this processor"; return 1 ;;
  esac
  asset="bnstd-$os-$arch.tar.gz"
  base="https://github.com/$BNSTD_REPO/releases/latest/download"
  [[ -z "${BNSTD_VERSION:-}" ]] || base="https://github.com/$BNSTD_REPO/releases/download/$BNSTD_VERSION"
  base="${BNSTD_RELEASE_BASE:-$base}"
  mkdir -p "$dir/files"
  fetch_release_asset "$base" SHA256SUMS "$dir/SHA256SUMS" 2>/dev/null \
    || { echo "no SHA256SUMS at $base"; return 1; }
  expected=$(awk -v n="$asset" '$2 == n { print tolower($1); exit }' "$dir/SHA256SUMS")
  [[ -n "$expected" ]] || { echo "$asset is absent from SHA256SUMS"; return 1; }
  fetch_release_asset "$base" "$asset" "$dir/$asset" 2>/dev/null \
    || { echo "no $asset at $base"; return 1; }
  actual=$(compute_sha256 "$dir/$asset")
  [[ "$expected" == "$actual" ]] \
    || { echo "SHA-256 mismatch for $asset (expected $expected, got $actual)"; return 1; }
  tar -xzf "$dir/$asset" -C "$dir/files" 2>/dev/null \
    || { echo "$asset cannot be unpacked"; return 1; }
  # Only what the record lists is installed: plain files in the places of the
  # libraries, never a module of the language. A package with any other file is
  # refused.
  record="$dir/files/$BNSTD_RECORD"
  [[ -f "$record" && ! -L "$record" ]] || { echo "$asset has no $BNSTD_RECORD"; return 1; }
  awk -F '\t' '$1 == "file" { print $2 }' "$record" | LC_ALL=C sort > "$dir/listed"
  (cd "$dir/files" && find . ! -type d) | sed 's|^\./||' \
    | awk -v record="$BNSTD_RECORD" '$0 != record' | LC_ALL=C sort > "$dir/found"
  cmp -s "$dir/listed" "$dir/found" || { echo "the files of $asset differ from its list"; return 1; }
  places="^(share/bn/modules/bn|share/bn/lib|lib/$os-$arch)/[A-Za-z0-9_]+\.(bn|binding|a|so|dylib)$"
  places="$places|^share/bn/licenses/[A-Za-z0-9_-]+\.txt$"
  while IFS= read -r path; do
    own="$repo_root/modules/bn/$(basename "${path%.*}")"
    [[ "$path" =~ $places && -f "$dir/files/$path" && ! -L "$dir/files/$path" \
      && ! -e "$own.bn" && ! -e "$own.binding" && ! -e "$repo_root/$path" ]] \
      || { echo "$asset holds an unexpected file: $path"; return 1; }
  done < "$dir/listed"
  wanted=$(bnstd_field "$record" core)
  have=$("$interpreter" --version | awk '{ print $2; exit }')
  bnstd_fits "$wanted" "$have" \
    || { echo "the package was built with Basic Next ${wanted:-<unknown>} and does not fit $have"; return 1; }
}

# Installs the package that prepare_bnstd left in $1.
install_bnstd() {
  local dir="$1" path count=0
  while IFS= read -r path; do
    # The loader refuses a directory that others may write to.
    $SUDO install -d -m 0755 "$PREFIX/$(dirname "$path")"
    $SUDO install -m 0644 "$dir/files/$path" "$PREFIX/$path"
    record "$PREFIX/$path"
    count=$((count + 1))
  done < <(cat "$dir/listed"; echo "$BNSTD_RECORD")
  log "    standard libraries $(bnstd_field "$dir/files/$BNSTD_RECORD" version): $count files"
}

while (($# > 0)); do
  case "$1" in
    --prefix)
      [[ $# -ge 2 ]] || { echo "error: --prefix needs a path" >&2; exit 2; }
      PREFIX="$2"; PREFIX_SET=1; shift 2 ;;
    --no-build) BUILD=0; shift ;;
    --with-bnstd) BNSTD=required; shift ;;
    --without-bnstd) BNSTD=no; shift ;;
    -h|--help)
      if [[ -f "$0" ]]; then sed -n '2,/^set -euo/p' "$0" | sed -e '/^set -euo/d' -e 's/^# \{0,1\}//'
      else echo "usage: install.sh [--prefix DIR] [--no-build] [--with-bnstd | --without-bnstd]  (PREFIX, BN_VERSION, BNSTD_VERSION, BN_STATE_DIR env also honoured)"; fi
      exit 0 ;;
    *) echo "error: unknown argument '$1'" >&2; exit 2 ;;
  esac
done

if ((PREFIX_SET == 0)); then
  ask_prefix
fi
[[ -n "$PREFIX" ]] || { echo "error: empty PREFIX" >&2; exit 2; }

mkdir -p "$BN_STATE_DIR"
{
  echo "===== Basic Next install $(date '+%Y-%m-%d %H:%M:%S %z') ====="
  echo "user=$(id -un) host=$(uname -n) os=$(uname -s) arch=$(uname -m)"
  echo "PREFIX=$PREFIX BN_STATE_DIR=$BN_STATE_DIR BUILD=$BUILD BN_VERSION=${BN_VERSION:-}"
} >>"$INSTALL_LOG"

if [[ "$BNSTD" == ask ]]; then
  ask_bnstd
fi

# --- bootstrap: not running from a checkout (curl | bash) ----------------------
# When piped (`curl | bash`), $0 is often "bash" and BASH_SOURCE[0] is empty or a
# /dev/fd path — never treat that as a repo checkout. Only skip bootstrap when
# this file lives next to ../Cargo.toml (./scripts/install.sh from a clone).
_self="${BASH_SOURCE[0]:-}"
_bootstrap=0
case "$_self" in
  "" | /dev/fd/* | /proc/self/fd/*) _bootstrap=1 ;;
  *)
    if [[ ! -f "$_self" ]]; then
      _bootstrap=1
    else
      _dir=$(cd "$(dirname "$_self")" && pwd -P)
      [[ -f "$_dir/../Cargo.toml" ]] || _bootstrap=1
    fi
    ;;
esac
if ((_bootstrap)); then
  for tool in tar; do
    command -v "$tool" >/dev/null 2>&1 || { echo "error: $tool is required" >&2; exit 1; }
  done
  if [[ -z "${BN_RELEASE_BASE:-}" || ! -d "${BN_RELEASE_BASE:-}" ]]; then
    command -v curl >/dev/null 2>&1 || { echo "error: curl is required" >&2; exit 1; }
  fi
  tag="${BN_VERSION:-}"
  if [[ -z "$tag" ]]; then
    tag=$(curl -fsSL "https://api.github.com/repos/$REPO/releases/latest" \
      | sed -n 's/.*"tag_name": *"\([^"]*\)".*/\1/p' | head -n1)
    [[ -n "$tag" ]] || { echo "error: could not resolve the latest release of $REPO" >&2; exit 1; }
  fi
  work=$(mktemp -d)
  trap 'rm -rf "$work"; rm -f "$MANIFEST"' EXIT
  base="${BN_RELEASE_BASE:-https://github.com/$REPO/releases/download/$tag}"
  log "==> Basic Next $tag"

  have_checksums=0
  if fetch_release_asset "$base" "SHA256SUMS" "$work/SHA256SUMS" 2>/dev/null; then
    have_checksums=1
    log "    downloaded SHA256SUMS for $tag"
  fi

  log "==> Downloading source archive (modules, catalog, man pages)"
  source_archive="$work/source.tar.gz"
  if [[ -n "${BN_SOURCE_TARBALL:-}" && -f "${BN_SOURCE_TARBALL:-}" ]]; then
    cp "$BN_SOURCE_TARBALL" "$source_archive"
  else
    source_url="${BN_SOURCE_TARBALL:-https://github.com/$REPO/archive/refs/tags/$tag.tar.gz}"
    curl -fsSL -o "$source_archive" "$source_url"
  fi
  if ((have_checksums)) && checksum_has_asset "$work/SHA256SUMS" "BasicNext-$tag.tar.gz"; then
    verify_sha256 "$source_archive" "BasicNext-$tag.tar.gz" "$work/SHA256SUMS"
  elif ((have_checksums)) && checksum_has_asset "$work/SHA256SUMS" "$tag.tar.gz"; then
    verify_sha256 "$source_archive" "$tag.tar.gz" "$work/SHA256SUMS"
  else
    source_sha=$(compute_sha256 "$source_archive")
    log "    source archive ($tag.tar.gz): SHA-256 $source_sha (GitHub tag archive; not listed in SHA256SUMS)"
  fi
  tar -xzf "$source_archive" -C "$work"
  src=$(find "$work" -mindepth 1 -maxdepth 1 -type d | head -n1)
  [[ -f "$src/Cargo.toml" ]] || { echo "error: unexpected source tarball layout" >&2; exit 1; }

  case "$(uname -s)" in
    Darwin) os=macos ;;
    Linux) os=linux ;;
    *) os="" ;;
  esac
  case "$(uname -m)" in
    x86_64|amd64) arch=x86_64 ;;
    arm64|aarch64) arch=aarch64 ;;
    *) arch="" ;;
  esac
  prebuilt=0
  if [[ -n "$os" && -n "$arch" ]]; then
    log "==> Downloading and verifying prebuilt packages for $os-$arch"
    mkdir -p "$src/target/release"
    if ((have_checksums)); then
      # 0.6+ releases ship bni + bnc; 0.5 releases ship bn + bnc.
      binaries=""
      if checksum_has_asset "$work/SHA256SUMS" "bni-$os-$arch" && checksum_has_asset "$work/SHA256SUMS" "bnc-$os-$arch"; then
        binaries="bni bnc"
      elif checksum_has_asset "$work/SHA256SUMS" "bn-$os-$arch" && checksum_has_asset "$work/SHA256SUMS" "bnc-$os-$arch"; then
        binaries="bn bnc"
        log "    no bni asset in $tag: installing the 0.5 layout (bn + bnc)"
      fi
      if [[ -n "$binaries" ]]; then
        for name in $binaries; do
          asset="$name-$os-$arch"
          fetch_release_asset "$base" "$asset" "$src/target/release/$name" \
            || { echo "error: failed to download $asset" >&2; exit 1; }
          verify_sha256 "$src/target/release/$name" "$asset" "$work/SHA256SUMS"
          chmod +x "$src/target/release/$name"
        done
        # Native `bnc` needs libbn_rt.a in the install prefix (arch-specific).
        rt_asset="libbn_rt-$os-$arch.a"
        if checksum_has_asset "$work/SHA256SUMS" "$rt_asset"; then
          fetch_release_asset "$base" "$rt_asset" "$src/target/release/libbn_rt.a" \
            || { echo "error: failed to download $rt_asset" >&2; exit 1; }
          verify_sha256 "$src/target/release/libbn_rt.a" "$rt_asset" "$work/SHA256SUMS"
        else
          log "    note: no $rt_asset asset in $tag (will try cargo -p bn_rt if available)"
        fi
        # The REPL ships as an asset from 0.6.10; for an older tag that has the
        # bnr crate (0.6.9) it is built from the tag's source when cargo exists.
        bnr_asset="bnr-$os-$arch"
        if checksum_has_asset "$work/SHA256SUMS" "$bnr_asset"; then
          fetch_release_asset "$base" "$bnr_asset" "$src/target/release/bnr" \
            || { echo "error: failed to download $bnr_asset" >&2; exit 1; }
          verify_sha256 "$src/target/release/bnr" "$bnr_asset" "$work/SHA256SUMS"
          chmod +x "$src/target/release/bnr"
        elif [[ -d "$src/crates/bnr" ]] && command -v cargo >/dev/null 2>&1; then
          log "    no $bnr_asset asset in $tag: building the REPL from its source (cargo build --release --locked -p bnr)"
          (cd "$src" && cargo build --release --locked -p bnr) \
            || log "    warning: building bnr failed; installing without bnr"
        else
          log "    note: no $bnr_asset asset in $tag and no cargo (or no REPL in this tag); installing without bnr"
        fi
        log "    all downloaded release packages verified against SHA256SUMS"
        prebuilt=1
      else
        log "    no prebuilt asset for $os-$arch in $tag"
      fi
    else
      log "    warning: SHA256SUMS unavailable for $tag; refusing unverified prebuilt binaries"
    fi
  fi
  if ((prebuilt)); then
    BUILD=0
  elif command -v cargo >/dev/null 2>&1; then
    log "==> Falling back to a source build (cargo)"
    BUILD=1
  else
    echo "error: no prebuilt binaries for this platform and cargo is not installed (install Rust 1.97+ and retry)" >&2
    exit 1
  fi
  repo_root="$src"   # the rest of this script installs from the downloaded tree
else
  repo_root=$(cd "$(dirname "$_self")/.." && pwd -P)
fi

# ------------------------------------------------------------------------------

cd "$repo_root"

if ((BUILD)); then
  command -v cargo >/dev/null 2>&1 || { echo "error: cargo (Rust 1.97+) is required to build; use --no-build to install prebuilt binaries" >&2; exit 1; }
  log "==> Building release binaries (cargo build --release --workspace --bins)"
  cargo build --release --workspace --bins
  log "==> Building native runtime (cargo build -p bn_rt --release)"
  cargo build -p bn_rt --release
fi

bni_bin="$repo_root/target/release/bni"
bnc_bin="$repo_root/target/release/bnc"
bn_rt_lib="$repo_root/target/release/libbn_rt.a"
# 0.6 layout: bni + bnc. 0.5 layout (older tags without crates/bni): bn + bnc.
if [[ -d "$repo_root/crates/bni" || -x "$bni_bin" ]]; then
  layout=0.6; interpreter="bni"; binaries="bni bnc"
else
  layout=0.5; interpreter="bn"; binaries="bn bnc"
fi
for name in $binaries; do
  [[ -x "$repo_root/target/release/$name" ]] || { echo "error: missing binary 'target/release/$name' (run without --no-build, or 'cargo build --release --workspace --bins' first)" >&2; exit 1; }
done
if [[ ! -f "$bn_rt_lib" ]]; then
  if command -v cargo >/dev/null 2>&1; then
    log "==> libbn_rt.a missing; building cargo -p bn_rt --release"
    cargo build -p bn_rt --release
  fi
fi
[[ -f "$bn_rt_lib" ]] || {
  echo "error: missing '$bn_rt_lib' (needed for bnc). Build with cargo -p bn_rt --release, or install a release that ships libbn_rt-*.a" >&2
  exit 1
}

# Choose sudo automatically only when the destination is not writable.
SUDO=""
parent_of_prefix=$(dirname "$PREFIX")
if [[ -e "$PREFIX" && ! -w "$PREFIX" ]] || [[ ! -e "$PREFIX" && ! -w "$parent_of_prefix" ]]; then
  if command -v sudo >/dev/null 2>&1; then
    SUDO="sudo"
    log "==> $PREFIX is not writable; using sudo"
  else
    echo "error: $PREFIX is not writable and sudo is unavailable; set PREFIX to a writable path" >&2
    exit 1
  fi
fi

# A folder of the package keeps its mode, which may refuse the removal.
remove_temporary() {
  chmod -R u+rwx "$bnstd_dir" || true
  rm -rf "$bnstd_dir"
  if ((_bootstrap)); then rm -rf "$work"; fi
  rm -f "$MANIFEST"
}

# The package of the libraries is checked before anything is installed.
bnstd_refused=""
if [[ "$BNSTD" != no ]]; then
  log "==> Checking the package of the standard libraries"
  bnstd_dir=$(mktemp -d)
  trap remove_temporary EXIT
  if ! bnstd_refused=$(prepare_bnstd "$bnstd_dir" "$repo_root/target/release/$interpreter"); then
    log "warning: the standard libraries are not installed: $bnstd_refused"
  fi
fi

bindir="$PREFIX/bin"
libdir="$PREFIX/lib"
moddir="$PREFIX/share/bn/modules/bn"
diagdir="$PREFIX/share/bn/diagnostics"
mandir="$PREFIX/share/man/man1"

log "==> Installing to $PREFIX"
remove_previous_install
$SUDO install -d "$bindir" "$libdir" "$moddir" "$diagdir" "$mandir"
echo "    ensured dirs: $bindir $libdir $moddir $diagdir $mandir" >>"$INSTALL_LOG"
for name in $binaries; do
  $SUDO install -m 0755 "$repo_root/target/release/$name" "$bindir/$name"
  record "$bindir/$name"
done
# The REPL, when this tree or release has it.
if [[ -x "$repo_root/target/release/bnr" ]]; then
  $SUDO install -m 0755 "$repo_root/target/release/bnr" "$bindir/bnr"
  record "$bindir/bnr"
  binaries="$binaries bnr"
fi

# Native runtime for `bnc` (arch-specific staticlib). Discovered as
# $PREFIX/lib/libbn_rt.a when bnc lives in $PREFIX/bin (bn_compile_driver::toolchain).
$SUDO install -m 0644 "$bn_rt_lib" "$libdir/libbn_rt.a"
record "$libdir/libbn_rt.a"

# Source modules, when the selected release ships them.
module_count=0
for mod in "$repo_root/modules/bn/"*.bn; do
  # A link could name a file that only an administrator reads.
  [[ -f "$mod" && ! -L "$mod" ]] || continue
  base=$(basename "$mod")
  $SUDO install -m 0644 "$mod" "$moddir/$base"
  record "$moddir/$base"
  module_count=$((module_count + 1))
done

# Diagnostics catalog (optional at runtime — an identical copy is embedded).
# Record every file copied so uninstall removes only what this run wrote.
while IFS= read -r -d '' f; do
  rel="${f#"$repo_root/share/bn/diagnostics/"}"
  dest="$diagdir/$rel"
  $SUDO mkdir -p "$(dirname "$dest")"
  $SUDO install -m 0644 "$f" "$dest"
  record "$dest"
done < <(find "$repo_root/share/bn/diagnostics" -type f -print0 2>/dev/null)

# The licenses of the packages whose code the programs contain.
for text in "$repo_root/share/bn/licenses/"*.txt; do
  [[ -f "$text" && ! -L "$text" ]] || continue
  $SUDO install -d "$PREFIX/share/bn/licenses"
  $SUDO install -m 0644 "$text" "$PREFIX/share/bn/licenses/$(basename "$text")"
  record "$PREFIX/share/bn/licenses/$(basename "$text")"
done

# The C header that native libraries are built with.
header="$repo_root/share/bn/include/bn_abi.h"
if [[ -f "$header" && ! -L "$header" ]]; then
  $SUDO install -d "$PREFIX/share/bn/include"
  $SUDO install -m 0644 "$header" "$PREFIX/share/bn/include/bn_abi.h"
  record "$PREFIX/share/bn/include/bn_abi.h"
fi

# Man pages (whichever this tree has: bni.1/bnc.1/bnr.1 in 0.6, bn.1 in 0.5). They
# live in man/ from 0.6.2 and in docs/man/ in older release tarballs.
for page in bni bnc bnr bn; do
  # bnr.1 only with the REPL it documents.
  [[ $page == bnr && ! -x "$bindir/bnr" ]] && continue
  for mansrc in "$repo_root/man" "$repo_root/docs/man"; do
    if [[ -f "$mansrc/$page.1" && ! -L "$mansrc/$page.1" ]]; then
      $SUDO install -m 0644 "$mansrc/$page.1" "$mandir/$page.1"
      record "$mandir/$page.1"
      break
    fi
  done
done

if [[ "$BNSTD" != no && -z "$bnstd_refused" ]]; then
  install_bnstd "$bnstd_dir"
fi

log "==> Installed:"
log "    $(for name in $binaries; do printf '%s ' "$bindir/$name"; done)($layout layout)"
log "    $libdir/libbn_rt.a"
log "    $moddir/ ($module_count modules)"
log "    $diagdir/, $mandir/"

# A module this install did not write (left by an install whose record is
# lost) is found before the core's own names and can break IMPORT.
for mod in "$moddir/"*.bn; do
  [[ -f "$mod" ]] || continue
  grep -qxF "$mod" "$MANIFEST" && continue
  log "warning: $mod was not installed by this run; remove it if an older Basic Next install left it"
done

# Verify against the installed copy (not the build tree).
log "==> Verifying"
"$bindir/$interpreter" --version | tee -a "$INSTALL_LOG"
"$bindir/bnc" --version | tee -a "$INSTALL_LOG"
if [[ -x "$bindir/bnr" ]]; then
  "$bindir/bnr" --version | tee -a "$INSTALL_LOG"
fi
tmp=$(mktemp -d)
printf 'FUNCTION Start() AS VOID\nPRINT 3 + 4\nEND FUNCTION\n' > "$tmp/check.bn"
if out=$(cd "$tmp" && "$bindir/$interpreter" run check.bn 2>&1) && [[ "$out" == "7" ]]; then
  log "    core execution OK (3 + 4 = 7)"
else
  log "    warning: core execution check did not return the expected value; output was: $out"
fi
rm -rf "$tmp"

# --- uninstall script for this install (home of the invoking user) ------------
{
  echo '#!/usr/bin/env bash'
  echo "# Generated by Basic Next install.sh on $(date '+%Y-%m-%d %H:%M:%S %z')"
  echo "# Removes only the files recorded for PREFIX=$PREFIX"
  echo "# Matching install log: $INSTALL_LOG"
  echo 'set -euo pipefail'
  printf 'PREFIX=%q\n' "$PREFIX"
  cat <<'EOS'
SUDO=""
parent=$(dirname "$PREFIX")
if [[ -e "$PREFIX" && ! -w "$PREFIX" ]] || [[ ! -e "$PREFIX" && ! -w "$parent" ]]; then
  if command -v sudo >/dev/null 2>&1; then SUDO="sudo"
  else
    echo "error: $PREFIX is not writable and sudo is unavailable" >&2
    exit 1
  fi
fi
echo "==> Uninstalling Basic Next files under $PREFIX"
EOS
  if command -v tac >/dev/null 2>&1; then
    rev_list=$(tac "$MANIFEST")
  else
    rev_list=$(tail -r "$MANIFEST")
  fi
  while IFS= read -r path; do
    [[ -n "$path" ]] || continue
    printf 'if [[ -e %q || -L %q ]]; then $SUDO rm -f %q; echo "    removed %s"; fi\n' \
      "$path" "$path" "$path" "$path"
  done <<<"$rev_list"
  printf 'rm -f %q\n' "$INSTALLED_MANIFEST"
  printf 'for d in'
  printf ' %q' "$moddir" "$PREFIX/share/bn/modules" "$diagdir" "$PREFIX/share/bn/lib" "$PREFIX/share/bn/licenses" \
    "$PREFIX/share/bn/include" \
    "$PREFIX/share/bn" "$mandir" "$PREFIX/lib/"{macos,linux}-{x86_64,aarch64}
  printf '; do\n'
  cat <<'EOS'
  [[ -d "$d" ]] || continue
  if [[ -z "$(ls -A "$d" 2>/dev/null || true)" ]]; then
    $SUDO rmdir "$d" 2>/dev/null && echo "    removed empty $d" || true
  fi
done
echo "==> Uninstall finished."
echo "note: install.log under BN_STATE_DIR was kept; delete it manually if you want."
EOS
} >"$UNINSTALL_SCRIPT"
chmod +x "$UNINSTALL_SCRIPT"
{
  printf 'prefix\t%s\n' "$PREFIX"
  cat "$MANIFEST"
} >"$INSTALLED_MANIFEST"
log "==> Wrote uninstall script: $UNINSTALL_SCRIPT"
log "==> Install log: $INSTALL_LOG"

case ":$PATH:" in
  *":$bindir:"*) ;;
  *) log "note: $bindir is not on your PATH; add it, e.g.: export PATH=\"$bindir:\$PATH\"" ;;
esac
log "==> Done."
echo "===== end install $(date '+%Y-%m-%d %H:%M:%S %z') =====" >>"$INSTALL_LOG"
if [[ "$BNSTD" == required && -n "$bnstd_refused" ]]; then
  echo "error: --with-bnstd: $bnstd_refused" >&2
  exit 1
fi
