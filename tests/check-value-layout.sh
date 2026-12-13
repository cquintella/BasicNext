#!/usr/bin/env bash
# Construction gate: keep runtime records positional,
# field references resolved, and LLVM layout metadata-driven. Fails closed:
# exit 0 clean, 1 rejected (every rule reports, each naming its file), 2 when
# a required source is missing or ripgrep fails.
#   tests/check-value-layout.sh [--root ROOT]
set -euo pipefail
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/gate-rule.sh"

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
if (($# == 2)) && [[ $1 == --root ]]; then
  repo_root=$(cd "$2" && pwd -P)
elif (($# != 0)); then
  echo "usage: $0 [--root ROOT]" >&2
  exit 2
fi

command -v rg >/dev/null 2>&1 || {
  echo "check-value-layout: ripgrep (rg) is required; refusing to pass without a scan" >&2
  exit 2
}

value=crates/bn_value/src/lib.rs
value_manifest=crates/bn_value/Cargo.toml
ir_model=crates/bn_ir/src/model.rs
llvm_layout=crates/bn_llvm/src/llvm/layout.rs
runtime=crates/bn_interp/src

# matching PATTERN PATH...: prints the paths that match (multiline). Returns
# 2 when ripgrep fails, so a scan error is never read as "absent".
matching() {
  local pattern=$1 status=0
  shift
  rg -lU -- "$pattern" "$@" || status=$?
  if ((status > 1)); then
    echo "check-value-layout: ripgrep failed on $*" >&2
    return 2
  fi
}

# scan_root ROOT: 0 clean, 1 rejected, 2 not checked.
scan_root() {
  cd "$1" || return 2
  local required found file
  for required in "$value" "$value_manifest" "$ir_model" "$llvm_layout" "$runtime"; do
    [[ -e $required ]] || {
      echo "check-value-layout: required source is missing: $required" >&2
      return 2
    }
  done
  found=$(matching 'HashMap[[:space:]]*<[[:space:]]*String[[:space:]]*,[[:space:]]*Value[[:space:]]*>' \
    "$value" "$runtime") || return 2
  for file in $found; do
    gate_reject VALUE-STRING-RECORD "$file: string-keyed runtime record storage returned"
  done
  found=$(matching 'fields:[[:space:]]*(Box<\[Value\]>|Arc<Vec<Value>>)' "$value") || return 2
  [[ -n $found ]] ||
    gate_reject VALUE-POSITIONAL-FIELDS "$value: RecordValue no longer owns positional fields"
  # Multiline: rustfmt splits the variant across lines.
  found=$(matching 'Record[[:space:]]*\{[[:space:]]*record:[[:space:]]*RecordValue[[:space:]]*,?[[:space:]]*\}' \
    "$value") || return 2
  [[ -n $found ]] || gate_reject VALUE-RECORD-VARIANT "$value: Value::Record no longer uses RecordValue"
  found=$(matching 'field:[[:space:]]*Option<FieldRef>' "$ir_model") || return 2
  [[ -n $found ]] ||
    gate_reject VALUE-MEMBER-FIELDREF "$ir_model: member instructions lost resolved FieldRef storage"
  found=$(matching 'fields:[[:space:]]*Option<Vec<FieldRef>>' "$ir_model") || return 2
  [[ -n $found ]] ||
    gate_reject VALUE-PATH-FIELDREFS "$ir_model: field-path instructions lost resolved FieldRefs"
  found=$(matching 'Instruction::(FieldInit|Default)' "$llvm_layout") || return 2
  for file in $found; do
    gate_reject VALUE-LLVM-LAYOUT "$file: LLVM inferred layout by scanning initialization instructions"
  done
  found=$(matching 'bn_ir|bn_frontend' "$value_manifest" "$value") || return 2
  for file in $found; do
    gate_reject VALUE-IR-DEPENDENCY "$file: bn_value depends on IR or frontend"
  done
  return "$GATE_STATUS"
}

status=0
(scan_root "$repo_root") || status=$?
if ((status != 0)); then
  exit "$status"
fi

# Prove the forbidden-shape scan is live using a disposable source snapshot.
fixture=$(mktemp -d "${TMPDIR:-/tmp}/bn-value-layout.XXXXXX")
trap 'rm -rf "$fixture"' EXIT
mkdir -p "$fixture/crates/bn_value/src" "$fixture/crates/bn_value" \
  "$fixture/crates/bn_ir/src" "$fixture/crates/bn_llvm/src/llvm" \
  "$fixture/crates/bn_interp/src"
for file in "$value" "$value_manifest" "$ir_model" "$llvm_layout" "$runtime/lib.rs"; do
  cp "$repo_root/$file" "$fixture/$file"
done
printf '\ntype ForbiddenRecord = HashMap<String, Value>;\n' >>"$fixture/$value"
status=0
(scan_root "$fixture") >/dev/null 2>&1 || status=$?
if ((status != 1)); then
  echo "check-value-layout: the seeded string-keyed record storage was not rejected (status $status)" >&2
  exit 2
fi

echo "value/layout construction gate passed (including seeded negative fixture)"
