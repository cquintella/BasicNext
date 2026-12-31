#!/usr/bin/env bash
# check-change.sh: run the checks a change needs, on the packages it touches,
# and print only what matters.
#
# What it is for
#   After editing Rust in a Cargo workspace (basicnext or bnstd), run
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
#                       this script). Example: --workspace ../bnstd
#   --since <rev>       compare the working tree with <rev> to find the changed
#                       files (default: HEAD; untracked files count too)
#   --package <name>    check this package too (repeatable); with no changed
#                       file and no --package, only --test targets run
#                       Every selected package brings its workspace dependents
#                       (normal, dev and build, transitively) and the root
#                       package, whose integration tests use the crates
#                       together; the graph comes from `cargo metadata
#                       --no-deps`, and a graph that cannot be read fails the
#                       run rather than narrowing it
#   --list-packages     print the selected packages, one per line, and exit
#   --test <target>[:<filter>]
#                       also run `cargo test --test <target> [<filter>]` in the
#                       workspace root package (repeatable), e.g.
#                       --test programs:abi_c_library
#   --baseline <rev>    run the same tests on <rev> in a temporary worktree and
#                       report new and fixed failures; exit 1 only on new ones
#   --lint-only         run only the fast static checks (whitespace, format and
#                       clippy -D warnings); skip prerequisites, fixtures and
#                       every test, for the pre-commit stage
#   --no-clippy         skip clippy
#   --no-fmt            skip the format check
#   -h, --help          this text
#
# Before the tests it runs scripts/build-test-prereqs.sh when the workspace has
# one (the bni/bnc executables and runtime archives the tests need).
#
# Other steps:
#   tools        the tests need cargo, git, jq, rg (the forbidden-deps gate),
#                clang and nm or llvm-nm; a missing one fails the run
#   whitespace   git diff --check against --since
#   fixtures     every changed .bn under tests/grammar/valid, tests/conformance
#                or tests/runtime-traps passes `bni check`; every changed one
#                under tests/grammar/invalid fails it
#   <dir>: ...   a changed crate that is a workspace of its own (fuzz/) gets its
#                format, clippy and tests in its folder; the root's Cargo does not
#                know it, so --list-packages and --baseline leave it out
#   temporary    the tests, run with an empty temporary folder of their own,
#                left nothing in it
#   tree         a warning only (other agents share the tree): the git status
#                changed during the tests
#
# Examples
#   scripts/check-change.sh
#   scripts/check-change.sh --test programs:abi_c_library --test gates
#   scripts/check-change.sh --test programs --baseline HEAD
#   scripts/check-change.sh --workspace ../bnstd --test math_programs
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
skip_tests=0
packages=""
tests=""
list_only=0

while [ $# -gt 0 ]; do
  case "$1" in
    -h|--help) usage; exit 0 ;;
    --workspace) [ $# -ge 2 ] || die "--workspace needs a directory"; workspace=$(cd "$2" 2>/dev/null && pwd) || die "'$2' is not a directory"; shift 2 ;;
    --since) [ $# -ge 2 ] || die "--since needs a revision"; since=$2; shift 2 ;;
    --package) [ $# -ge 2 ] || die "--package needs a name"; packages="$packages $2"; shift 2 ;;
    --test) [ $# -ge 2 ] || die "--test needs a target"; tests="$tests $2"; shift 2 ;;
    --baseline) [ $# -ge 2 ] || die "--baseline needs a revision"; baseline=$2; shift 2 ;;
    --lint-only) skip_tests=1; shift ;;
    --no-clippy) run_clippy=0; shift ;;
    --no-fmt) run_fmt=0; shift ;;
    --list-packages) list_only=1; shift ;;
    *) die "unknown option '$1'" ;;
  esac
done

[ -f "$workspace/Cargo.toml" ] || die "'$workspace' has no Cargo.toml"
grep -q '^\[workspace\]' "$workspace/Cargo.toml" || die "'$workspace' is not a Cargo workspace root"
git -C "$workspace" rev-parse --verify --quiet "$since^{commit}" >/dev/null || die "unknown revision '$since'"

tmp_root=${TMPDIR:-/tmp}
log_dir="${tmp_root%/}/bn-check-change/$(date +%Y%m%d-%H%M%S)-$$"
mkdir -p "$log_dir"

# The folder of the package that owns `file` (a path relative to the workspace):
# the nearest one whose Cargo.toml has a [package] table.
package_dir_of() {
  local directory
  directory=$(dirname "$1")
  while :; do
    if [ -f "$workspace/$directory/Cargo.toml" ] && grep -q '^\[package\]' "$workspace/$directory/Cargo.toml"; then
      printf '%s\n' "$directory"
      return
    fi
    [ "$directory" = "." ] && return
    directory=$(dirname "$directory")
  done
}

# The name of the package in `directory`.
package_in() {
  sed -n '/^\[package\]/,/^\[/s/^name *= *"\([^"]*\)".*/\1/p' "$workspace/$1/Cargo.toml" | head -1
}

changed=$( { git -C "$workspace" diff --name-only "$since" -- '*.rs' 'Cargo.toml' '*/Cargo.toml'; git -C "$workspace" ls-files --others --exclude-standard -- '*.rs'; } | sort -u)
# Folders of the changed crates that are workspaces of their own.
standalone=""
for file in $changed; do
  [ -e "$workspace/$file" ] || continue
  directory=$(package_dir_of "$file")
  [ -n "$directory" ] || continue
  if [ "$directory" != . ] && grep -q '^\[workspace\]' "$workspace/$directory/Cargo.toml"; then
    standalone="$standalone $directory"
  else
    packages="$packages $(package_in "$directory")"
  fi
done
standalone=$(printf '%s\n' $standalone | sort -u | tr '\n' ' ')
packages=$(printf '%s\n' $packages | sort -u | tr '\n' ' ')

# A change breaks what depends on it: widen the selection to the workspace
# dependents and the root package. An unreadable graph is a failed run, never
# an empty or narrowed selection.
if [ -n "$packages" ]; then
  command -v jq >/dev/null 2>&1 || { echo "check-change: jq is required to read the dependency graph" >&2; exit 1; }
  graph=$(cd "$workspace" && cargo metadata --no-deps --offline --format-version 1 2>&1) || {
    echo "check-change: cannot read the workspace dependency graph:" >&2
    printf '%s\n' "$graph" | tail -5 >&2
    exit 1
  }
  widened=$(printf '%s\n' "$graph" | jq -r --arg seeds "$packages" '
    [.packages[] | {name, deps: [.dependencies[] | select(.path != null) | .name]}] as $g
    | def grow($s):
        ([$g[] | select(any(.deps[]; . as $d | $s | index($d))) | .name] + $s | unique) as $n
        | if ($n | length) == ($s | length) then $s else grow($n) end;
    grow($seeds | split(" ") | map(select(. != "")) | unique) | .[]') || {
    echo "check-change: cannot walk the workspace dependency graph" >&2
    exit 1
  }
  root_package=$(package_in .)
  packages=$(printf '%s\n' $widened $root_package | sort -u | tr '\n' ' ')
fi
if [ "$list_only" = 1 ]; then
  for name in $packages; do printf '%s\n' "$name"; done
  exit 0
fi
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
  grep -aE '^test .* \.\.\. FAILED$' "$1" 2>/dev/null | sed 's/^test //; s/ \.\.\. FAILED$//' | sort -u
}

# The temporary folder of the tests, theirs alone: what stays in it was left by a
# test, not by another run on this machine. The name is short because the path of
# a Unix socket is limited.
tests_tmp=$(mktemp -d "${tmp_root%/}/bn-ct.XXXXXX") || die "cannot create a temporary folder in '$tmp_root'"
trap 'rm -rf "$tests_tmp"' EXIT
native_tests_tmp=$tests_tmp
command -v cygpath >/dev/null 2>&1 && native_tests_tmp=$(cygpath -m "$tests_tmp")
with_tests_tmp() {
  TMPDIR=$native_tests_tmp TMP=$native_tests_tmp TEMP=$native_tests_tmp "$@"
}

# Runs every test step in `dir` and writes the logs under `prefix`.
run_tests() {
  local dir=$1 prefix=$2 entry target filter
  if [ -x "$dir/scripts/build-test-prereqs.sh" ]; then
    step "test prerequisites" "$dir" "$prefix-prereqs.log" bash scripts/build-test-prereqs.sh
  fi
  if [ -n "$package_args" ]; then
    # shellcheck disable=SC2086
    step "cargo test$package_args" "$dir" "$prefix-packages.log" with_tests_tmp cargo test $package_args --no-fail-fast
  fi
  for entry in $tests; do
    target=${entry%%:*}
    filter=""
    [ "$entry" != "$target" ] && filter=${entry#*:}
    if [ -n "$filter" ]; then
      step "cargo test --test $target $filter" "$dir" "$prefix-test-$target.log" with_tests_tmp cargo test --test "$target" "$filter" --no-fail-fast
    else
      step "cargo test --test $target" "$dir" "$prefix-test-$target.log" with_tests_tmp cargo test --test "$target" --no-fail-fast
    fi
  done
}

echo "workspace: $workspace"
echo "changed since $since: ${packages:-no package}"
for directory in $standalone; do echo "changed in a workspace of its own: $directory"; done
echo "logs: $log_dir"

# Tools the tests need; a missing one is a failed run, never a skipped gate.
missing=""
for tool in cargo git jq rg clang; do
  command -v "$tool" >/dev/null 2>&1 || missing="$missing $tool"
done
command -v nm >/dev/null 2>&1 || command -v llvm-nm >/dev/null 2>&1 || missing="$missing nm"
if [ -n "$missing" ]; then
  summary FAILED "tools: missing$missing"
  status=1
else
  summary OK "tools ($(clang --version 2>/dev/null | head -1))"
fi

step "git diff --check" "$workspace" "$log_dir/whitespace.log" git diff --check "$since"

if [ -n "$package_args" ] && [ "$run_fmt" = 1 ]; then
  # shellcheck disable=SC2086
  step "cargo fmt --check" "$workspace" "$log_dir/fmt.log" cargo fmt $package_args -- --check
fi
if [ -n "$package_args" ] && [ "$run_clippy" = 1 ]; then
  # shellcheck disable=SC2086
  step "cargo clippy" "$workspace" "$log_dir/clippy.log" cargo clippy $package_args --all-targets -- -D warnings
  # Findings in the changed files only: older findings elsewhere are not this change's.
  for file in $changed; do
    grep -A0 -E "^ *--> $file:" "$log_dir/clippy.log" 2>/dev/null | sed 's/^ *--> /  clippy: /'
  done | sort -u
fi

for directory in $standalone; do
  log="$log_dir/alone-$(printf '%s' "$directory" | tr / -)"
  if [ "$run_fmt" = 1 ]; then
    step "$directory: cargo fmt --check" "$workspace/$directory" "$log-fmt.log" cargo fmt -- --check
  fi
  if [ "$run_clippy" = 1 ]; then
    step "$directory: cargo clippy" "$workspace/$directory" "$log-clippy.log" cargo clippy --all-targets -- -D warnings
  fi
done

# A failing format or clippy step fails the run whatever the tests do.
lint_status=$status
if [ "$skip_tests" = 1 ]; then
  [ "$lint_status" = 0 ] && exit 0
  exit 1
fi
status=0

# Before the tests: the tree's status.
git -C "$workspace" status --porcelain > "$log_dir/tree-before.txt"

run_tests "$workspace" "$log_dir/change"
for directory in $standalone; do
  step "$directory: cargo test" "$workspace/$directory" \
    "$log_dir/change-alone-$(printf '%s' "$directory" | tr / -).log" with_tests_tmp cargo test --no-fail-fast
done
for log in "$log_dir"/change-*.log; do
  grep -aE '^test result:' "$log" | awk -v name="$(basename "$log" .log)" '{ for (i = 1; i <= NF; i++) { if ($(i+1) ~ /^passed/) p += $i; if ($(i+1) ~ /^failed/) f += $i } } END { if (NR) printf "  %-28s %d passed, %d failed\n", name, p, f }'
done
failed_tests_now=$(cat "$log_dir"/change-*.log 2>/dev/null | grep -aE '^test .* \.\.\. FAILED$' | sed 's/^test //; s/ \.\.\. FAILED$//' | sort -u)

# Fixtures: a changed positive fixture passes `bni check`, a negative one fails it.
bni_binary="$workspace/target/debug/bni"
fixtures=$(printf '%s\n' $( { git -C "$workspace" diff --name-only "$since" -- 'tests/*.bn'; git -C "$workspace" ls-files --others --exclude-standard -- 'tests/*.bn'; } ) | sort -u | grep . )
if [ -n "$fixtures" ]; then
  if [ ! -x "$bni_binary" ]; then
    summary FAILED "fixtures: no $bni_binary (run scripts/build-test-prereqs.sh)"
    status=1; lint_status=1
  else
    wrong=""
    for fixture in $fixtures; do
      [ -e "$workspace/$fixture" ] || continue
      case "$fixture" in
        tests/grammar/invalid/*) expect=fail ;;
        tests/grammar/valid/*|tests/conformance/*|tests/runtime-traps/*) expect=pass ;;
        *) continue ;;
      esac
      if (cd "$workspace" && "$bni_binary" check "$fixture") >>"$log_dir/fixtures.log" 2>&1; then got=pass; else got=fail; fi
      [ "$got" = "$expect" ] || wrong="$wrong $fixture(expected $expect)"
    done
    if [ -n "$wrong" ]; then
      summary FAILED "fixtures:$wrong  (log: $log_dir/fixtures.log)"
      status=1; lint_status=1
    else
      summary OK "fixtures: bni check on the changed .bn files"
    fi
  fi
fi

# A warning only: other agents share the tree.
git -C "$workspace" status --porcelain > "$log_dir/tree-after.txt"
if ! cmp -s "$log_dir/tree-before.txt" "$log_dir/tree-after.txt"; then
  summary WARNING "the tree changed during the tests (a test wrote into it, or another agent edited it):"
  diff "$log_dir/tree-before.txt" "$log_dir/tree-after.txt" | grep '^[<>]' | sed 's/^/  /' | head -10
fi
left=$(ls -A "$tests_tmp" | sort | tee "$log_dir/temporary-left.txt" | sed -E 's/[-_.][0-9][0-9a-zA-Z_.-]*$//' | sort | uniq -c | sed 's/^ */  /')
if [ -n "$left" ]; then
  summary FAILED "the tests left files in their temporary folder (log: $log_dir/temporary-left.txt):"
  printf '%s\n' "$left" | head -10
  lint_status=1
fi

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
failed_tests_base=$(cat "$log_dir"/baseline-*.log 2>/dev/null | grep -aE '^test .* \.\.\. FAILED$' | sed 's/^test //; s/ \.\.\. FAILED$//' | sort -u)
new=$(comm -13 <(printf '%s\n' $failed_tests_base) <(printf '%s\n' $failed_tests_now) | grep .)
fixed=$(comm -23 <(printf '%s\n' $failed_tests_base) <(printf '%s\n' $failed_tests_now) | grep .)
echo "baseline $baseline: $(printf '%s\n' $failed_tests_base | grep -c .) failed; change: $(printf '%s\n' $failed_tests_now | grep -c .) failed"
if [ -n "$new" ]; then echo "new failures:"; printf '  %s\n' $new; fi
if [ -n "$fixed" ]; then echo "fixed:"; printf '  %s\n' $fixed; fi
# Test failures count only when they are new; a format or clippy failure
# always does.
[ -z "$new" ] && [ "$lint_status" = 0 ] && exit 0
exit 1
