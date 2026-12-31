#!/usr/bin/env bash
# compare-backends.sh: run one Basic Next program on both backends and show
# whether they agree; optionally, whether the clean HEAD behaved the same.
#
# What it is for
#   The evidence a language correction needs: the smallest program, on `bni`
#   and on `bnc`, and on a clean HEAD to know whether the behaviour predates
#   the change. The script runs `bni run <program>` and the program `bnc`
#   builds, compares exit status, stdout and stderr, and prints each side only
#   where they differ. Output files go under $TMPDIR and are removed. A program
#   of a Git checkout runs in a copy of its folder, one for each run, so the
#   files it writes never stay in the checkout.
#
# Usage
#   scripts/compare-backends.sh [options] <program.bn>
#
# Options
#   --head          also build bni/bnc from a clean worktree of HEAD (under
#                   $TMPDIR, never the shared tree) and run the program there
#   --rev <rev>     like --head, for another revision
#   -h, --help      this text
#   Environment such as BN_HOME or BN_MODULE_PATH is passed to both backends.
#   Standard input is /dev/null, and bnc compile warnings are compared before
#   its runtime stderr, as bni prints frontend warnings before running.
#
# It uses target/debug/bni and target/debug/bnc of this workspace: build them
# first with scripts/build-test-prereqs.sh.
#
# Examples
#   scripts/compare-backends.sh /tmp/overflow.bn
#   scripts/compare-backends.sh --head tests/runtime-traps/bnmath-abs-overflow.bn
#   BN_HOME=../bnstd/target/home scripts/compare-backends.sh prog.bn
#
# Exit status: 0 the backends agree (and, with --head, nothing changed);
# 1 they differ or changed; 2 invalid use or a missing binary.
set -u

usage() { sed -n '2,/^set -u/p' "$0" | sed '$d; s/^# \{0,1\}//'; }
die() { echo "compare-backends: $1" >&2; echo "run with --help for usage" >&2; exit 2; }

workspace=$(cd "$(dirname "$0")/.." && pwd)
revision=""
program=""
while [ $# -gt 0 ]; do
  case "$1" in
    -h|--help) usage; exit 0 ;;
    --head) revision=HEAD; shift ;;
    --rev) [ $# -ge 2 ] || die "--rev needs a revision"; revision=$2; shift 2 ;;
    -*) die "unknown option '$1'" ;;
    *) [ -z "$program" ] || die "one program only"; program=$1; shift ;;
  esac
done
[ -n "$program" ] || die "missing <program.bn>"
[ -f "$program" ] || die "'$program' is not a file"
program=$(cd "$(dirname "$program")" && pwd)/$(basename "$program")

work="${TMPDIR:-/tmp}/bn-compare-$$"
mkdir -p "$work"
trap 'rm -rf "$work"' EXIT

# The folder where one run named `label` works: a copy of the files of the
# program's folder that Git knows or would add; outside a checkout, the folder.
run_folder() {
  local folder copy="$work/$1-folder"
  folder=$(dirname "$program")
  if git -C "$folder" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    mkdir -p "$copy"
    (cd "$folder" && git ls-files -z --cached --others --exclude-standard | tar --null -T - -cf -) | tar -xf - -C "$copy"
    echo "$copy"
  else
    echo "$folder"
  fi
}

# Runs the program with the bni and bnc in `bin`; writes <label>-<backend>.{out,err,code}.
# Standard input is /dev/null so programs that read input end at EOF on both
# backends, and the compile warnings of bnc precede its runtime stderr as they
# precede bni's runtime stderr.
run_both() {
  local bin=$1 label=$2 rc folder
  [ -x "$bin/bni" ] && [ -x "$bin/bnc" ] || die "no bni/bnc in $bin (run scripts/build-test-prereqs.sh)"
  folder=$(run_folder "$label-bni")
  (cd "$folder" && "$bin/bni" run "$program") </dev/null >"$work/$label-bni.out" 2>"$work/$label-bni.err"
  echo $? >"$work/$label-bni.code"
  folder=$(run_folder "$label-bnc")
  if (cd "$folder" && "$bin/bnc" "$program" -o "$work/$label-program") >"$work/$label-build.out" 2>"$work/$label-build.err"; then
    (cd "$folder" && "$work/$label-program") </dev/null >"$work/$label-bnc.out" 2>"$work/$label-bnc-run.err"
    rc=$?
    cat "$work/$label-build.err" "$work/$label-bnc-run.err" >"$work/$label-bnc.err"
    echo "$rc" >"$work/$label-bnc.code"
  else
    echo "build failed ($?)" >"$work/$label-bnc.code"
    : >"$work/$label-bnc.out"
    cp "$work/$label-build.err" "$work/$label-bnc.err"
  fi
}

# Prints `name` for both sides when they differ; returns 1 if they did.
compare() {
  local left=$1 right=$2 name=$3
  cmp -s "$work/$left.$name" "$work/$right.$name" && return 0
  echo "  $name differs:"
  diff "$work/$left.$name" "$work/$right.$name" | grep '^[<>]' | sed "s/^</    $left:/; s/^>/    $right:/" | head -20
  return 1
}

agree() {
  local a=$1 b=$2 differs=0
  for name in code out err; do compare "$a" "$b" "$name" || differs=1; done
  return $differs
}

status=0
run_both "$workspace/target/debug" now
if agree now-bni now-bnc; then
  echo "SAME     bni and bnc (exit $(cat "$work/now-bni.code"))"
else
  echo "DIFFER   bni and bnc"
  status=1
fi

if [ -n "$revision" ]; then
  tree="$work/tree"
  git -C "$workspace" worktree add --detach --quiet "$tree" "$revision" || die "cannot create a worktree of '$revision'"
  target="${TMPDIR:-/tmp}/bn-compare-target"
  (cd "$tree" && CARGO_TARGET_DIR="$target" bash scripts/build-test-prereqs.sh) >"$work/build.log" 2>&1 \
    || { tail -5 "$work/build.log" >&2; git -C "$workspace" worktree remove --force "$tree"; die "building $revision failed"; }
  run_both "$target/debug" base
  git -C "$workspace" worktree remove --force "$tree"
  for backend in bni bnc; do
    if agree "base-$backend" "now-$backend"; then
      echo "SAME     $backend at $revision and now"
    else
      echo "CHANGED  $backend between $revision and now"
      status=1
    fi
  done
fi
exit $status
