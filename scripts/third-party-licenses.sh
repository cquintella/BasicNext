#!/usr/bin/env bash
# Write the license texts of the Rust packages that a Cargo.lock names.
set -euo pipefail
usage() {
  cat <<'HELP'
Usage: third-party-licenses.sh [--kept <dir>] <Cargo.lock> <output>
       third-party-licenses.sh --rust-library <output>

Writes one file with the license and notice texts of every package of a
registry in <Cargo.lock>, for the packages and installers that carry programs
or libraries with that code inside. A text that several packages share is
written once, after the names of its packages.

The texts come from the sources that Cargo downloaded (it downloads what is
missing), at any depth, so the C code inside a package is covered too. A
package that ships no text of its own needs <name>-<version>.txt in the folder of --kept,
copied from the repository of the package. One without any text is an error:
nothing is written.

The second form writes the copyright notices of the standard library of Rust and
of its own dependencies, which no Cargo.lock names. The text is the one that the
toolchain in use ships; a license that several packages share is written once.

  --kept <dir>  the texts of the packages that ship none
  --rust-library  write the notices of the standard library of Rust
  -h, --help    this text

Exit status: 0 written, 1 a package has no text, 2 wrong use.

Examples:
  bash scripts/third-party-licenses.sh --kept licenses Cargo.lock \
    share/bn/licenses/rust-crates.txt
  bash scripts/third-party-licenses.sh --rust-library share/bn/licenses/rust-library.txt
  git diff --exit-code share/bn/licenses    # what an update of a package changed
HELP
}
fail() { echo "third-party-licenses: $1" >&2; exit "${2:-1}"; }

# The notices of the toolchain, from HTML to text.
rust_library() {
  local notices version text
  notices=$(rustc --print sysroot | tr -d "\r")
  notices=${notices//\\//}/share/doc/rust/COPYRIGHT-library.html
  [[ -f $notices ]] || fail "the toolchain has no $notices"
  version=$(rustc --version | awk "{ print \$2 }")
  text=$(mktemp "${TMPDIR:-/tmp}/bn-licenses.XXXXXX")
  {
    printf "The standard library of Rust %s is part of every program and library.\n\n" "$version"
    tr -d "\r" < "$notices" | LC_ALL=C awk -f "$(dirname "${BASH_SOURCE[0]}")/rust-library-notices.awk"
  } > "$text"
  mkdir -p "$(dirname "$1")"
  cp "$text" "$1"
  rm -f -- "$text"
  echo "third-party-licenses: the standard library of Rust $version in $1"
}

kept=""
while (($# > 0)); do
  case $1 in
    -h|--help) usage; exit 0 ;;
    --rust-library) (($# == 2)) || fail "--rust-library needs one output" 2; rust_library "$2"; exit 0 ;;
    --kept) (($# >= 2)) || fail "--kept needs a folder" 2; kept=$2; shift 2 ;;
    -*) fail "unknown option '$1'" 2 ;;
    *) break ;;
  esac
done
(($# == 2)) || { usage >&2; exit 2; }
lock=$1 output=$2
[[ -f $lock ]] || fail "no $lock" 2
[[ -z $kept || -d $kept ]] || fail "no folder $kept" 2

if command -v sha256sum >/dev/null 2>&1; then digest=(sha256sum); else digest=(shasum -a 256); fi
work=$(mktemp -d "${TMPDIR:-/tmp}/bn-licenses.XXXXXX")
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/texts" "$work/users"

# A package from elsewhere (git) would be left out without a word.
other=$(tr -d '\r' < "$lock" | grep '^source = ' | grep -v '^source = "registry+' | LC_ALL=C sort -u) || true
[[ -z $other ]] || fail "$lock has packages of a source that is no registry: $other"

# Every package that a registry serves: "<name> <version>".
tr -d '\r' < "$lock" | awk -F '"' '
  /^\[\[package\]\]/ { name = version = "" }
  /^name = / { name = $2 }
  /^version = / { version = $2 }
  /^source = "registry\+/ { print name, version }
' | LC_ALL=C sort > "$work/packages"
[[ -s $work/packages ]] || fail "no package of a registry in $lock"

cargo_home=${CARGO_HOME:-$HOME/.cargo}
source_of() {
  local folder
  for folder in "${cargo_home//\\//}"/registry/src/*/"$1-$2"; do
    [[ -d $folder ]] && { printf '%s\n' "$folder"; return 0; }
  done
  return 1
}

fetched=0
missing=0
while read -r name version; do
  if ! folder=$(source_of "$name" "$version"); then
    ((fetched)) || cargo fetch --locked --quiet --manifest-path "$(dirname "$lock")/Cargo.toml"
    fetched=1
    folder=$(source_of "$name" "$version") || fail "no source of $name $version"
  fi
  find "$folder" -type f | grep -iE '/(licen[sc]e|unlicense|copying|copyright|notice)([-._][^/]*)?$' \
    | grep -ivE '\.(rs|c|h|py|toml|json)$' | LC_ALL=C sort > "$work/found" || true
  if [[ -n $kept && -f $kept/$name-$version.txt ]]; then
    printf '%s\n' "$kept/$name-$version.txt" >> "$work/found"
  fi
  if [[ ! -s $work/found ]]; then
    echo "third-party-licenses: $name $version has no license text" >&2
    missing=1
    continue
  fi
  while IFS= read -r file; do
    # Without the spaces at the end of a line and the empty lines at the end.
    tr -d "\r" < "$file" | sed "s/[[:space:]]*$//" > "$work/lines"
    printf "%s\n" "$(cat "$work/lines")" > "$work/text"
    key=$("${digest[@]}" < "$work/text" | cut -d ' ' -f 1)
    [[ -f $work/texts/$key ]] || cp "$work/text" "$work/texts/$key"
    printf '* %s %s\n' "$name" "$version" >> "$work/users/$key"
  done < "$work/found"
done < "$work/packages"
((missing == 0)) || exit 1

# The texts in the order of their first package.
for users in "$work"/users/*; do
  LC_ALL=C sort -u -o "$users" "$users"
  printf '%s\t%s\n' "$(head -n 1 "$users")" "${users##*/}"
done | LC_ALL=C sort > "$work/order"
{
  echo "The programs and libraries of Basic Next contain code of the packages below."
  echo "Each text follows the names of the packages that it comes with."
  while IFS=$'\t' read -r _ key; do
    printf '\n%s\n' "================================================================================"
    cat "$work/users/$key"
    printf '%s\n\n' "--------------------------------------------------------------------------------"
    cat "$work/texts/$key"
  done < "$work/order"
} > "$work/output"
mkdir -p "$(dirname "$output")"
cp "$work/output" "$output"
echo "third-party-licenses: $(wc -l < "$work/packages" | tr -d ' ') packages, $(wc -l < "$work/order" | tr -d ' ') texts in $output"
