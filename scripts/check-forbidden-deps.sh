#!/usr/bin/env bash
set -euo pipefail

usage() {
  echo "usage: $0 [--root ROOT] [--allowlist FILE]" >&2
}

repo_root=$(pwd -P)
allowlist=""
while (($# > 0)); do
  case "$1" in
    --root)
      [[ $# -ge 2 ]] || { usage; exit 2; }
      repo_root=$(cd "$2" && pwd -P)
      shift 2
      ;;
    --allowlist)
      [[ $# -ge 2 ]] || { usage; exit 2; }
      allowlist=$2
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      usage
      exit 2
      ;;
  esac
done

if [[ -z "$allowlist" ]]; then
  allowlist="$repo_root/scripts/forbidden-deps.allowlist"
fi
[[ -f "$allowlist" ]] || { echo "missing allowlist: $allowlist" >&2; exit 2; }

source "$(cd "$(dirname "${BASH_SOURCE[0]}")/../tests" && pwd)/gate-rule.sh"

# Scan from the root with relative paths and `/` separators, so a finding
# reads `crates/x/src/y.rs:LINE:TEXT` on every host: on Windows an absolute
# path comes back as `C:/...\y.rs`, which no allowlist record matches and
# whose drive colon splits the record.
allowlist="$(cd "$(dirname "$allowlist")" && pwd -P)/$(basename "$allowlist")"
cd "$repo_root"

# Rot detection: every allowlist record must still point at the exact line it
# quarantines. A stale record would let the list grow while measuring nothing.
# A record listed twice is reported too: the copy would outlive the fix.
seen_records=""
while IFS= read -r record; do
  [[ -n "$record" && "$record" != \#* ]] || continue
  case $seen_records in
    *$'\n'"$record"$'\n'*)
      gate_reject DEPS-ALLOWLIST-STALE "duplicate allowlist record: $record"
      ;;
  esac
  seen_records+=$'\n'"$record"$'\n'
  rec_path=${record%%:*}
  rest=${record#*:}
  rec_line=${rest%%:*}
  rec_text=${rest#*:}
  if [[ ! -f "$repo_root/$rec_path" ]]; then
    gate_reject DEPS-ALLOWLIST-STALE "stale allowlist record (file missing): $record"
  elif [[ "$(sed -n "${rec_line}p" "$repo_root/$rec_path")" != "$rec_text" ]]; then
    gate_reject DEPS-ALLOWLIST-STALE "stale allowlist record (line changed): $record"
  fi
done < "$allowlist"

# Fail closed: without ripgrep the scans are empty and look like a clean tree.
if ! command -v rg >/dev/null 2>&1; then
  echo "ripgrep (rg) is required for forbidden-dependency checks" >&2
  exit 2
fi

# A scan runs in a process substitution, whose exit status is lost: a scan
# that fails (status above 1, as for a bad flag or an unreadable path) marks
# this file, and the verdict is then a checker failure, never a clean tree.
scan_failed=$(mktemp)
rm -f "$scan_failed"
trap 'rm -f "$scan_failed"' EXIT
scan() {
  local status=0
  "$@" || status=$?
  if ((status > 1)); then
    echo "scan failed (status $status): $1" >&2
    : >"$scan_failed"
  fi
}
# The separator joined to its flag, and that flag kept from Git Bash's path
# conversion, which would turn a lone `/` into the Git install directory.
export MSYS2_ARG_CONV_EXCL="--path-separator="

# Backend scope. A backend member never names the frontend. Every workspace
# member is backend unless it is listed as frontend side below, so a new
# member is scanned by default. Legacy guard paths are scanned only if they
# come back. In a workspace (a root Cargo.toml), a listed member that is not
# a workspace member, or a backend member without its source, is stale.
declare -a backend_members=(
  crates/bn_rt crates/bn_runtime crates/bn_value crates/bn_llvm crates/bn_interp
  crates/bn_host_exec crates/bn_host_fs crates/bn_host_net crates/bn_limits
  libraries/bn_distribution
)
# Not scanned by this rule today; the list keeps the current policy and
# only shrinks.
declare -a frontend_side_members=(
  crates/bn_abi crates/bn_duplication_gate crates/bn_capability crates/bn_catalog
  crates/bn_catalog_build crates/bn_thunk_build crates/bn_copy_abi crates/bn_core_config
  crates/bn_core_fs crates/bn_core_memory crates/bn_core_net crates/bn_core_text
  crates/bn_native_loader crates/bn_source crates/bn_types crates/bn_diag crates/bn_ir
  crates/bn_frontend crates/bn_runtime_instrumentation crates/bn_host_env
  crates/bn_os_process crates/bn_cli crates/bn_interpret_driver crates/bn_lsp crates/bn_dap
  crates/bn_compile_driver crates/bnc crates/bni crates/bnr
)
declare -a backend_guard_paths=(
  src/runtime_impl.rs src/runtime src/runtime.rs src/hosts.rs src/hosts
  src/libraries.rs src/libraries src/heap.rs src/dispatch.rs src/dispatch
  src/net.rs src/net src/http.rs src/web.rs src/web src/web_state.rs
  src/dataframe.rs src/llvm.rs src/llvm
  libraries/bn_lib_math/src libraries/bn_lib_json/src
  libraries/bn_lib_data/src libraries/bn_lib_dispatch/src libraries/bn_lib_web/src
  libraries/bn_lib_crypto/src libraries/bn_lib_ffi/src
)

workspace_members=()
if [[ -f "$repo_root/Cargo.toml" ]]; then
  members_line=$(sed -n 's/^members *= *\[\(.*\)\] *$/\1/p' "$repo_root/Cargo.toml")
  [[ -n $members_line ]] || { echo "no single-line workspace members list in $repo_root/Cargo.toml" >&2; exit 2; }
  IFS=',' read -r -a workspace_members <<< "${members_line//[\" ]/}"
fi
is_member() {
  local wanted=$1 member
  for member in "${workspace_members[@]}"; do [[ $member == "$wanted" ]] && return 0; done
  return 1
}
listed() {
  local wanted=$1 member
  for member in "${backend_members[@]}" "${frontend_side_members[@]}"; do [[ $member == "$wanted" ]] && return 0; done
  return 1
}

backend_scan=()
if ((${#workspace_members[@]} > 0)); then
  for member in "${backend_members[@]}" "${frontend_side_members[@]}"; do
    is_member "$member" || gate_reject DEPS-SCOPE-STALE "backend scope lists a path that is not a workspace member: $member"
  done
  for member in "${backend_members[@]}"; do
    if [[ -d "$repo_root/$member/src" ]]; then
      backend_scan+=("$member/src")
    else
      gate_reject DEPS-SCOPE-STALE "backend member has no source directory: $member/src"
    fi
  done
  for member in "${workspace_members[@]}"; do
    listed "$member" && continue
    [[ -d "$repo_root/$member/src" ]] && backend_scan+=("$member/src")
  done
else
  for member in "${backend_members[@]}"; do
    [[ -d "$repo_root/$member/src" ]] && backend_scan+=("$member/src")
  done
fi
for path in "${backend_guard_paths[@]}"; do
  [[ -e "$repo_root/$path" ]] && backend_scan+=("$path")
done

check_matches() {
  local path rel line text record
  while IFS=: read -r path line text; do
    [[ -n "$path" ]] || continue
    rel=${path#"$repo_root/"}
    record="$rel:$line:$text"
    if ! grep -Fqx -- "$record" "$allowlist"; then
      gate_reject DEPS-BACKEND-FRONTEND "forbidden dependency (backend→frontend): $record"
    fi
  # Unit-test files (`*_tests.rs`, `tests.rs`) compile only under cfg(test):
  # they may name bn_frontend through a dev-dependency, which shipped code
  # cannot reach because Cargo does not link it into the library.
  done < <(scan rg --path-separator=/ -n --with-filename --no-heading --glob '*.rs' \
    --glob '!*_tests.rs' --glob '!tests.rs' \
    -e '(^|[^[:alnum:]_])(crate::|use[[:space:]]+)(parser|lexer|semantic|ast|module_graph|token|frontend_session|lowering|keyword_registry)::' \
    -e '(^|[^[:alnum:]_])(semantic|ast|module_graph|frontend_session|lowering|keyword_registry)::' \
    -e '(^|[^[:alnum:]_])super::(parser|lexer|semantic|ast|module_graph|token|frontend_session|lowering|keyword_registry)::' \
    -e 'use[[:space:]]+(crate|super)::\{[^}]*\b(parser|lexer|semantic|ast|module_graph|token|frontend_session|lowering|keyword_registry)\b' \
    -e '(^|[^[:alnum:]_])bn_frontend(::|[[:space:]]*;)' \
    -e '(^|[^[:alnum:]_])ir::lower(_graph|_validated|_graph_validated)?\b' \
    "$@")
}

if ((${#backend_scan[@]} > 0)); then
  check_matches "${backend_scan[@]}"
fi

# Frontend scope: the frontend crate, plus the legacy src/ paths if they come
# back. In a workspace the frontend crate's source must exist.
frontend_paths=()
if ((${#workspace_members[@]} > 0)); then
  if [[ -d "$repo_root/crates/bn_frontend/src" ]]; then
    frontend_paths+=("crates/bn_frontend/src")
  else
    gate_reject DEPS-SCOPE-STALE "frontend scope has no source directory: crates/bn_frontend/src"
  fi
fi
for path in src/lexer.rs src/token.rs src/parser.rs src/parser src/ast.rs src/source.rs \
  src/module_graph.rs src/semantic.rs src/semantic src/keyword_registry.rs src/ir/lowering.rs \
  src/ir/lowering_callable.rs src/ir/builder; do
  [[ -e "$repo_root/$path" ]] && frontend_paths+=("$path")
done
if ((${#frontend_paths[@]} > 0)); then
  while IFS=: read -r path line text; do
    [[ -n "$path" ]] || continue
    rel=${path#"$repo_root/"}
    record="$rel:$line:$text"
    if ! grep -Fqx -- "$record" "$allowlist"; then
      gate_reject DEPS-FRONTEND-RUNTIME "forbidden dependency (frontend→runtime): $record"
    fi
  done < <(scan rg --path-separator=/ -n --no-heading --glob '*.rs' 'execute_with_host' "${frontend_paths[@]}")
fi

# Frontend semantic analysis may consume the HOST specification, but never a
# host implementation. Keep the implementation boundary explicit until the
# dedicated crates are extracted.
if ((${#frontend_paths[@]} > 0)); then
  while IFS=: read -r path line text; do
    [[ -n "$path" ]] || continue
    rel=${path#"$repo_root/"}
    record="$rel:$line:$text"
    if ! grep -Fqx -- "$record" "$allowlist"; then
      gate_reject DEPS-FRONTEND-HOST "forbidden dependency (frontend→host implementation): $record"
    fi
  done < <(scan rg --path-separator=/ -n --no-heading --glob '*.rs' \
    -e '(^|[^[:alnum:]_])(crate::|use[[:space:]]+)(net|http|web|web_state|tls|dispatch)::' \
    -e 'use[[:space:]]+(crate|super)::\{[^}]*\b(net|http|web|web_state|tls|dispatch)\b' \
    "${frontend_paths[@]}")
fi

# Interpreter core: `bn_interp` is the language alone. It
# never names a HOST capability or `BN*` library implementation, nor the
# god-crate modules that host them, nor a transport/crypto crate.
interp_src="crates/bn_interp/src"
if [[ -d "$interp_src" ]]; then
  while IFS=: read -r path line text; do
    [[ -n "$path" ]] || continue
    rel=${path#"$repo_root/"}
    record="$rel:$line:$text"
    if ! grep -Fqx -- "$record" "$allowlist"; then
      gate_reject DEPS-INTERP-CAPABILITY "forbidden dependency (bn_interp→capability): $record"
    fi
  done < <(scan rg --path-separator=/ -n --with-filename --no-heading --glob '*.rs' \
    -e '(^|[^[:alnum:]_])(crate::|use[[:space:]]+)(net|http|web|web_state|tls|dispatch|json|log|config|dataframe|libraries|hosts)::' \
    -e 'use[[:space:]]+(crate|super)::\{[^}]*\b(net|http|web|web_state|tls|dispatch|json|log|config|dataframe|libraries|hosts)\b' \
    -e '(^|[^[:alnum:]_])(tokio|hyper|rustls|ring|serde_json)(::|[[:space:]]*;)' \
    "$interp_src")
fi

# W5 freeze: inspect the current extracted public IR model (and retain the
# legacy path while the compatibility facade is still present). Any semantic
# or module-graph import in either model is a contract violation.
ir_models=()
for candidate in crates/bn_ir/src/model.rs src/ir/model.rs; do
  [[ -f "$candidate" ]] && ir_models+=("$candidate")
done
if ((${#ir_models[@]} > 0)); then
  for ir_model in "${ir_models[@]}"; do
    while IFS=: read -r path line text; do
      [[ -n "$path" ]] || continue
      rel=${path#"$repo_root/"}
      record="$rel:$line:$text"
      if ! grep -Fqx -- "$record" "$allowlist"; then
        gate_reject DEPS-IR-MODEL-W5 "forbidden dependency (public IR model W5): $record"
      fi
    done < <(scan rg --path-separator=/ -n --with-filename --no-heading --glob '*.rs' \
      -e '(^|[^[:alnum:]_])semantic::' \
      -e '(^|[^[:alnum:]_])module_graph::' \
      "$ir_model")
  done
fi

# Section 6 / Activity 6.5 guards:
# 1. Ensure zero path-shims from crates into src/
while IFS=: read -r file_path line_num match_text; do
  [[ -n "$file_path" ]] || continue
  rel=${file_path#"$repo_root/"}
  gate_reject DEPS-PATH-SHIM "forbidden path-shim from crates into src (Activity 6.5): $rel:$line_num:$match_text"
done < <([[ ! -d crates ]] || scan grep -rnE '#\[path\s*=\s*".*(\.\./)+src/' crates)

# 2. Ensure banned orphan paths never return to src/
banned_orphans=(
  src/lexer.rs
  src/token.rs
  src/parser.rs
  src/parser
  src/ast.rs
  src/source.rs
  src/host_spec.rs
  src/host_spec
  src/module_graph.rs
  src/semantic.rs
  src/semantic
  src/keyword_registry.rs
  src/ir/lowering.rs
  src/ir/lowering_callable.rs
  src/ir/builder
  src/ir/model.rs
  src/ir/validate.rs
)
for orphan in "${banned_orphans[@]}"; do
  if [[ -e "$repo_root/$orphan" ]]; then
    gate_reject DEPS-ORPHAN-PATH "banned orphan path returned to src/ (Activity 6.5): $orphan"
  fi
done

if [[ -e "$scan_failed" ]]; then
  echo "forbidden dependency check could not scan the tree" >&2
  exit 2
fi
if ((GATE_STATUS != 0)); then
  echo "forbidden dependency check failed" >&2
  exit 1
fi
echo "forbidden dependency check passed"
