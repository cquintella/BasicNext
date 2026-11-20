#!/usr/bin/env bash
# check-change.sh: run the checks a change needs, on the packages it touches,
# and print only what matters.
#
# What it is for
#   After editing Rust in a Cargo workspace (basicnext or bnstandardlibs), run
#   format, clippy and the tests of the packages the change touched, plus any
#   workspace test targets named with --test. Full output goes to a log under
#   $TMPDIR; the terminal shows one line per step, the failing test names and
#   the `test result` lines. With --baseline the same tests also run on a clean
#   checkout of a git revision (a temporary worktree, never the shared working
#   tree), and the summary lists only the failures the change added or fixed.
#
# Usage
#   scripts/check-change.sh [options]
#
# Options
#   --workspace <dir>   Cargo workspace root (default: the repository holding
#                       this script). Example: --workspace ../bnstandardlibs
#   --since <rev>       compare the working tree with <rev> to find the changed
#                       files (default: HEAD; untracked files count too)
#   --package <name>    check this package too (repeatable); with no changed
#                       file and no --package, only --test targets run
#   --test <target>[:<filter>]
#                       also run `cargo test --test <target> [<filter>]` in the
#                       workspace root package (repeatable), e.g.
#                       --test programs:abi_c_library
#   --baseline <rev>    run the same tests on <rev> in a temporary worktree and
#                       report new and fixed failures; exit 1 only on new ones
#   --no-clippy         skip clippy
#   --no-fmt            skip the format check
#   -h, --help          this text
#
# Before the tests it runs scripts/build-test-prereqs.sh when the workspace has
# one (the bni/bnc executables and runtime archives the tests need).
#
# Examples
#   scripts/check-change.sh
#   scripts/check-change.sh --test programs:abi_c_library --test gates
#   scripts/check-change.sh --test programs --baseline HEAD
#   scripts/check-change.sh --workspace ../bnstandardlibs --test math_programs
#
# Exit status: 0 all steps passed (or, with --baseline, no new failure);
# 1 a step failed; 2 invalid use.
set -u

usage() {
  sed -n '2,/^set -u/p' "$0" | sed '$d; s/^# \{0,1\}//'
}

die() {
  echo "check-change: $1" >&2
  echo "run with --help for usage" >&2
  exit 2
}

script_dir=$(cd "$(dirname "$0")" && pwd)
workspace=$(cd "$script_dir/.." && pwd)
since=HEAD
baseline=""
run_fmt=1
run_clippy=1
packages=""
tests=""

while [ $# -gt 0 ]; do
  case "$1" in
    -h|--help) usage; exit 0 ;;
    --workspace) [ $# -ge 2 ] || die "--workspace needs a directory"; workspace=$(cd "$2" 2>/dev/null && pwd) || die "'$2' is not a directory"; shift 2 ;;
    --since) [ $# -ge 2 ] || die "--since needs a revision"; since=$2; shift 2 ;;
    --package) [ $# -ge 2 ] || die "--package needs a name"; packages="$packages $2"; shift 2 ;;
    --test) [ $# -ge 2 ] || die "--test needs a target"; tests="$tests $2"; shift 2 ;;
    --baseline) [ $# -ge 2 ] || die "--baseline needs a revision"; baseline=$2; shift 2 ;;
    --no-clippy) run_clippy=0; shift ;;
    --no-fmt) run_fmt=0; shift ;;
    *) die "unknown option '$1'" ;;
  esac
done

[ -f "$workspace/Cargo.toml" ] || die "'$workspace' has no Cargo.toml"
grep -q '^\[workspace\]' "$workspace/Cargo.toml" || die "'$workspace' is not a Cargo workspace root"
git -C "$workspace" rev-parse --verify --quiet "$since^{commit}" >/dev/null || die "unknown revision '$since'"

log_dir="${TMPDIR:-/tmp}/bn-check-change/$(date +%Y%m%d-%H%M%S)-$$"
mkdir -p "$log_dir"

# The package that owns `file` (a path relative to the workspace): the name in
# the nearest Cargo.toml with a [package] table.
package_of() {
  local directory
  directory=$(dirname "$1")
  while :; do
    if [ -f "$workspace/$directory/Cargo.toml" ] && grep -q '^\[package\]' "$workspace/$directory/Cargo.toml"; then
      sed -n '/^\[package\]/,/^\[/s/^name *= *"\([^"]*\)".*/\1/p' "$workspace/$directory/Cargo.toml" | head -1
      return
    fi
    [ "$directory" = "." ] && return
    directory=$(dirname "$directory")
  done
}

changed=$( { git -C "$workspace" diff --name-only "$since" -- '*.rs' 'Cargo.toml' '*/Cargo.toml'; git -C "$workspace" ls-files --others --exclude-standard -- '*.rs'; } | sort -u)
for file in $changed; do
  [ -e "$workspace/$file" ] || continue
  name=$(package_of "$file")
  [ -n "$name" ] && packages="$packages $name"
done
packages=$(printf '%s\n' $packages | sort -u | tr '\n' ' ')
package_args=""
for name in $packages; do package_args="$package_args -p $name"; done

status=0
summary() { printf '%-8s %s\n' "$1" "$2"; }

# Runs a step in `dir`, its output to `log`; prints OK or FAILED.
step() {
  local label=$1 dir=$2 log=$3
  shift 3
  if (cd "$dir" && "$@") >"$log" 2>&1; then
    summary OK "$label"
  else
    summary FAILED "$label  (log: $log)"
    status=1
  fi
}

# The names of the failed tests in `log`, sorted.
failed_tests() {
  grep -E '^test .* \.\.\. FAILED$' "$1" 2>/dev/null | sed 's/^test //; s/ \.\.\. FAILED$//' | sort -u
}

# Runs every test step in `dir` and writes the logs under `prefix`.
run_tests() {
  local dir=$1 prefix=$2 entry target filter
  if [ -x "$dir/scripts/build-test-prereqs.sh" ]; then
    step "test prerequisites" "$dir" "$prefix-prereqs.log" bash scripts/build-test-prereqs.sh
  fi
  if [ -n "$package_args" ]; then
    # shellcheck disable=SC2086
    step "cargo test$package_args" "$dir" "$prefix-packages.log" cargo test $package_args --no-fail-fast
  fi
  for entry in $tests; do
    target=${entry%%:*}
    filter=""
    [ "$entry" != "$target" ] && filter=${entry#*:}
    if [ -n "$filter" ]; then
      step "cargo test --test $target $filter" "$dir" "$prefix-test-$target.log" cargo test --test "$target" "$filter" --no-fail-fast
    else
      step "cargo test --test $target" "$dir" "$prefix-test-$target.log" cargo test --test "$target" --no-fail-fast
    fi
  done
}

echo "workspace: $workspace"
echo "changed since $since: ${packages:-no package}"
echo "logs: $log_dir"

if [ -n "$package_args" ] && [ "$run_fmt" = 1 ]; then
  # shellcheck disable=SC2086
  step "cargo fmt --check" "$workspace" "$log_dir/fmt.log" cargo fmt $package_args -- --check
fi
if [ -n "$package_args" ] && [ "$run_clippy" = 1 ]; then
  # shellcheck disable=SC2086
  step "cargo clippy" "$workspace" "$log_dir/clippy.log" cargo clippy $package_args --all-targets
  # Findings in the changed files only: older findings elsewhere are not this change's.
  for file in $changed; do
    grep -A0 -E "^ *--> $file:" "$log_dir/clippy.log" 2>/dev/null | sed 's/^ *--> /  clippy: /'
  done | sort -u
fi

# A failing format or clippy step fails the run whatever the tests do.
lint_status=$status
status=0

run_tests "$workspace" "$log_dir/change"
for log in "$log_dir"/change-*.log; do
  grep -E '^test result:' "$log" | awk -v name="$(basename "$log" .log)" '{ for (i = 1; i <= NF; i++) { if ($(i+1) ~ /^passed/) p += $i; if ($(i+1) ~ /^failed/) f += $i } } END { if (NR) printf "  %-28s %d passed, %d failed\n", name, p, f }'
done
failed_tests_now=$(cat "$log_dir"/change-*.log 2>/dev/null | grep -E '^test .* \.\.\. FAILED$' | sed 's/^test //; s/ \.\.\. FAILED$//' | sort -u)

if [ -z "$baseline" ]; then
  if [ -n "$failed_tests_now" ]; then
    echo "failed tests:"
    printf '  %s\n' $failed_tests_now
  fi
  [ "$lint_status" = 0 ] && [ "$status" = 0 ] && exit 0
  exit 1
fi

# Baseline: the same tests on a clean worktree of <rev>, never the shared tree.
base_tree="$log_dir/baseline-tree"
git -C "$workspace" worktree add --detach --quiet "$base_tree" "$baseline" || die "cannot create a worktree of '$baseline'"
CARGO_TARGET_DIR="${TMPDIR:-/tmp}/bn-check-change/target-baseline" run_tests "$base_tree" "$log_dir/baseline"
git -C "$workspace" worktree remove --force "$base_tree"
failed_tests_base=$(cat "$log_dir"/baseline-*.log 2>/dev/null | grep -E '^test .* \.\.\. FAILED$' | sed 's/^test //; s/ \.\.\. FAILED$//' | sort -u)
new=$(comm -13 <(printf '%s\n' $failed_tests_base) <(printf '%s\n' $failed_tests_now) | grep .)
fixed=$(comm -23 <(printf '%s\n' $failed_tests_base) <(printf '%s\n' $failed_tests_now) | grep .)
echo "baseline $baseline: $(printf '%s\n' $failed_tests_base | grep -c .) failed; change: $(printf '%s\n' $failed_tests_now | grep -c .) failed"
if [ -n "$new" ]; then echo "new failures:"; printf '  %s\n' $new; fi
if [ -n "$fixed" ]; then echo "fixed:"; printf '  %s\n' $fixed; fi
# Test failures count only when they are new; a format or clippy failure
# always does.
[ -z "$new" ] && [ "$lint_status" = 0 ] && exit 0
exit 1
