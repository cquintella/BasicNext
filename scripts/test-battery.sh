#!/usr/bin/env bash
# Sprint-close test battery: one build, then every workspace test binary run
# directly — longest first, a bounded pool of concurrent binaries — followed
# by the doc-tests. Never overlaps two `cargo test` processes (the
# 2026-09-17 low-memory incident); the only concurrency is between already
# compiled test executables. Timings are recorded per binary so the next
# run orders by measured duration.
#
# Concurrency (JOBS): the executable suites (bni/bnc `cli`, `parity`,
# `runtime`) compile helpers with rustc/clang and run them at once. On macOS
# every freshly built executable goes through a Gatekeeper scan before its
# first exec; with two such suites overlapping the scan queue stalls
# children for minutes and HOST.Exec tests fail with EXEC_TIMEOUT (code 9).
# Measured 2026-09-22: JOBS=3 → parity 1413 s, JOBS=2 → runtime 164 s and
# one timeout, JOBS=1 → clean. Keep JOBS=1 unless the suites stop spawning.
#
#   scripts/test-battery.sh            # sequential binaries, --test-threads=1 each
#   scripts/test-battery.sh --gates    # fast pre-tag / cluster-close contract gate
#   JOBS=2 THREADS=2 scripts/test-battery.sh
#   DOCTESTS=0 scripts/test-battery.sh # skip documentation tests
#   BN_TEST_MATRIX_JOBS=2 scripts/test-battery.sh # opt into parallel matrix cells
#
# Exit status: 0 when every binary and the doc-tests pass.
set -u

usage() {
  sed -n '/^#   scripts\/test-battery.sh/,/^# Exit status:/p' "$0" | sed '$d; s/^# \{0,1\}//'
}

GATES_ONLY=0
for arg in "$@"; do
  case "$arg" in
    -h|--help)
      usage
      exit 0
      ;;
    --gates|--pre-tag)
      GATES_ONLY=1
      ;;
  esac
done

cd "$(dirname "$0")/.."

if [[ $GATES_ONLY == 1 ]]; then
  echo "== running pre-tag quality and contract gates"
  cargo fmt --all --check || exit 1
  cargo clippy --workspace --all-targets -- -D warnings || exit 1
  bash scripts/repository-gates.sh || exit 1
  source scripts/build-test-prereqs.sh
  prepare_test_artifacts || exit "$?"
  cargo test --test gates --test codegen --test frontend || exit 1
  cargo test --test doc_isolation --test doc_library_ownership --test doc_modules --test doc_ownership || exit 1
  # The regression cases of every gate rule and of the gate harness.
  cargo test --test gate_index --test gate_cases --test gate_runner --test gate_arch --test gate_policy --test gate_impact --test gate_mutations --test gate_repeatability --test gate_baselines --test gate_members || exit 1
  cargo test --test programs -- cli_snapshots || exit 1
  cargo test --test programs -- help_and_man_page_document_the_same_options || exit 1
  echo "== pre-tag gates passed"
  exit 0
fi

JOBS=${JOBS:-1}   # see the note on concurrency below
THREADS=${THREADS:-1}
out=$PWD/target/test-battery      # absolute: binaries run from their package dir
timings=$PWD/target/test-timings.txt
mkdir -p "$out"
rm -f "$out"/*.log "$out"/*.status
touch "$timings"

command -v jq >/dev/null || { echo "test-battery: jq is required" >&2; exit 2; }
source scripts/build-test-prereqs.sh
prepare_test_artifacts || exit "$?"

# 1. Build every test target once (no concurrent compilation later).
echo "== building test targets"
manifest=$(cargo test --locked --workspace --no-run --message-format=json 2>"$out/build.log") || {
  cat "$out/build.log" >&2; exit 2; }

# name<TAB>executable<TAB>cwd (cargo runs a test binary from its package dir)
binaries=$(printf '%s\n' "$manifest" | jq -r '
  select(.reason=="compiler-artifact" and .profile.test==true and .executable!=null)
  | "\(.manifest_path|sub("/Cargo.toml$";"")|sub("^.*/";""))-\(.target.name)-\(.target.kind[0])\t\(.executable)\t\(.manifest_path|sub("/Cargo.toml$";""))"')

# 2. Order: measured duration descending; never-measured binaries first
#    (unknown cost is treated as expensive).
ordered=$(printf '%s\n' "$binaries" | while IFS=$'\t' read -r name exe dir; do
  t=$(awk -v n="$name" '$1==n {print $2}' "$timings" | tail -1)
  printf '%s\t%s\t%s\t%s\n' "${t:-999999}" "$name" "$exe" "$dir"
done | sort -t$'\t' -k1,1nr)

total=$(printf '%s\n' "$ordered" | grep -c .)
echo "== running $total test binaries, pool=$JOBS, threads=$THREADS"

run_one() { # name exe dir
  local name=$1 exe=$2 dir=$3 start end
  start=$(date +%s)
  (cd "$dir" && "$exe" --test-threads="$THREADS" >"$out/$name.log" 2>&1)
  echo $? >"$out/$name.status"
  end=$(date +%s)
  printf '%s\t%s\n' "$name" "$((end - start))" >>"$timings.new"
  printf '   %4ss  %s  %s\n' "$((end - start))" \
    "$([[ $(cat "$out/$name.status") == 0 ]] && echo ok || echo FAIL)" "$name"
}

: >"$timings.new"
while IFS=$'\t' read -r _ name exe dir; do
  [[ -n $name ]] || continue
  while (( $(jobs -rp | wc -l) >= JOBS )); do sleep 0.5; done
  run_one "$name" "$exe" "$dir" &
done <<<"$ordered"
wait

# Keep the latest timing per binary.
sort -t$'\t' -k1,1 -u "$timings.new" >"$timings" && rm -f "$timings.new"

# 3. Doc-tests run by default, alone after the executable pool.
doc_status=0
if [[ ${DOCTESTS:-1} == 1 ]]; then
  echo "== doc-tests"
  cargo test --locked --workspace --doc >"$out/doctests.log" 2>&1
  doc_status=$?
fi

# 4. Summary.
failed=0
for status in "$out"/*.status; do
  [[ $(cat "$status") == 0 ]] || { failed=$((failed + 1)); echo "FAILED: $(basename "${status%.status}")  (see $out/$(basename "${status%.status}").log)"; }
done
passed=$(grep -hE '^test result' "$out"/*.log | awk '{p+=$4} END {print p+0}')
failed_tests=$(grep -hE '^test result' "$out"/*.log | awk '{f+=$6} END {print f+0}')
echo "== tests: passed=$passed failed=$failed_tests binaries_failed=$failed doc-tests=$([[ ${DOCTESTS:-1} == 1 ]] && { [[ $doc_status == 0 ]] && echo ok || echo FAIL; } || echo skipped)"
[[ $failed == 0 && $doc_status == 0 ]]
