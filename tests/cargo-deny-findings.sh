#!/usr/bin/env bash
# Shared runner of the cargo-deny gates. cargo_deny_findings CHECK LINT runs
#   cargo deny --locked --workspace --format json check -D LINT CHECK
# with every workspace member a root of the graph (by default only the root
# package and what it depends on are checked)# in the current directory and prints one line per error diagnostic:
#   <code>: <subject> [<crate> <version>]
# The lint (an unmatched exception) is denied, so a stale exception in
# deny.toml is a finding, not a warning. The function returns 0 when
# cargo-deny ran, with or without findings, and 2 when it could not check:
# no cargo-deny, no deny.toml, or a failure that reported no diagnostic (for
# example an advisory database that could not be fetched).
#   source "$repo_root/tests/cargo-deny-findings.sh"

cargo_deny_findings() {
  local check=$1 lint=$2 report status line code subject krate found=0
  if ! command -v cargo-deny >/dev/null 2>&1; then
    echo "cargo-deny is not installed (cargo install --locked cargo-deny)" >&2
    return 2
  fi
  if [[ ! -f deny.toml ]]; then
    echo "deny.toml is missing; refusing to check against the default policy" >&2
    return 2
  fi
  report=$(mktemp "${TMPDIR:-/tmp}/bn-cargo-deny.XXXXXX") || return 2
  status=0
  cargo deny --locked --workspace --format json check -D "$lint" "$check" >"$report" 2>&1 || status=$?
  while IFS= read -r line; do
    case $line in
    *'"severity":"error"},"type":"diagnostic"}') ;;
    *) continue ;;
    esac
    code=$(printf '%s\n' "$line" | grep -oE '"code":"[a-z-]+"' | tail -n 1 | cut -d'"' -f4)
    subject=$(printf '%s\n' "$line" | grep -oE '"span":"[^"]*"' | head -n 1 | cut -d'"' -f4)
    krate=$(printf '%s\n' "$line" |
      grep -oE '"Krate":\{("kind":"[a-z]+",)?"name":"[^"]+","version":"[^"]+"' |
      head -n 1 | sed -E 's/.*"name":"([^"]+)","version":"([^"]+)"/\1 \2/')
    printf '%s: %s%s\n' "${code:-diagnostic}" "$subject" "${krate:+ [$krate]}"
    found=1
  done <"$report"
  if ((status != 0 && found == 0)); then
    cat "$report" >&2
    rm -f "$report"
    return 2
  fi
  rm -f "$report"
  return 0
}
