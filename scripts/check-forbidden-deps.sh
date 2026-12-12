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

# Rot detection: every allowlist record must still point at the exact line it
# quarantines. A stale record would let the list grow while measuring nothing.
while IFS= read -r record; do
  [[ -n "$record" && "$record" != \#* ]] || continue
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

declare -a backend_paths=(
  src/runtime_impl.rs src/runtime src/runtime.rs src/hosts.rs src/hosts
  src/libraries.rs src/libraries src/heap.rs src/dispatch.rs src/dispatch
  src/net.rs src/net src/http.rs src/web.rs src/web src/web_state.rs
  src/dataframe.rs src/llvm.rs src/llvm crates/bn_rt/src crates/bn_runtime/src
  crates/bn_value/src crates/bn_llvm/src crates/bn_interp/src
  crates/bn_host_exec/src crates/bn_host_fs/src crates/bn_host_net/src
  libraries/bn_distribution/src
  libraries/bn_lib_math/src libraries/bn_lib_json/src
  libraries/bn_lib_data/src libraries/bn_lib_dispatch/src libraries/bn_lib_web/src
  libraries/bn_lib_crypto/src libraries/bn_lib_ffi/src
  crates/bn_limits/src
)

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
  done < <(rg -n --with-filename --no-heading --glob '*.rs' \
    --glob '!*_tests.rs' --glob '!tests.rs' \
    -e '(^|[^[:alnum:]_])(crate::|use[[:space:]]+)(parser|lexer|semantic|ast|module_graph|token|frontend_session|lowering|keyword_registry)::' \
    -e '(^|[^[:alnum:]_])(semantic|ast|module_graph|frontend_session|lowering|keyword_registry)::' \
    -e '(^|[^[:alnum:]_])super::(parser|lexer|semantic|ast|module_graph|token|frontend_session|lowering|keyword_registry)::' \
    -e 'use[[:space:]]+(crate|super)::\{[^}]*\b(parser|lexer|semantic|ast|module_graph|token|frontend_session|lowering|keyword_registry)\b' \
    -e '(^|[^[:alnum:]_])bn_frontend(::|[[:space:]]*;)' \
    -e '(^|[^[:alnum:]_])ir::lower(_graph|_validated|_graph_validated)?\b' \
    "$@" || true)
}

existing_paths=()
for path in "${backend_paths[@]}"; do
  [[ -e "$repo_root/$path" ]] && existing_paths+=("$repo_root/$path")
done
if ((${#existing_paths[@]} > 0)); then
  check_matches "${existing_paths[@]}"
fi

frontend_paths=()
for path in src/lexer.rs src/token.rs src/parser.rs src/parser src/ast.rs src/source.rs \
  src/module_graph.rs src/semantic.rs src/semantic src/keyword_registry.rs src/ir/lowering.rs \
  src/ir/lowering_callable.rs src/ir/builder; do
  [[ -e "$repo_root/$path" ]] && frontend_paths+=("$repo_root/$path")
done
if ((${#frontend_paths[@]} > 0)); then
  while IFS=: read -r path line text; do
    [[ -n "$path" ]] || continue
    rel=${path#"$repo_root/"}
    record="$rel:$line:$text"
    if ! grep -Fqx -- "$record" "$allowlist"; then
      gate_reject DEPS-FRONTEND-RUNTIME "forbidden dependency (frontend→runtime): $record"
    fi
  done < <(rg -n --no-heading --glob '*.rs' 'execute_with_host' "${frontend_paths[@]}" || true)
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
  done < <(rg -n --no-heading --glob '*.rs' \
    -e '(^|[^[:alnum:]_])(crate::|use[[:space:]]+)(net|http|web|web_state|tls|dispatch)::' \
    -e 'use[[:space:]]+(crate|super)::\{[^}]*\b(net|http|web|web_state|tls|dispatch)\b' \
    "${frontend_paths[@]}" || true)
fi

# Interpreter core: `bn_interp` is the language alone. It
# never names a HOST capability or `BN*` library implementation, nor the
# god-crate modules that host them, nor a transport/crypto crate.
interp_src="$repo_root/crates/bn_interp/src"
if [[ -d "$interp_src" ]]; then
  while IFS=: read -r path line text; do
    [[ -n "$path" ]] || continue
    rel=${path#"$repo_root/"}
    record="$rel:$line:$text"
    if ! grep -Fqx -- "$record" "$allowlist"; then
      gate_reject DEPS-INTERP-CAPABILITY "forbidden dependency (bn_interp→capability): $record"
    fi
  done < <(rg -n --with-filename --no-heading --glob '*.rs' \
    -e '(^|[^[:alnum:]_])(crate::|use[[:space:]]+)(net|http|web|web_state|tls|dispatch|json|log|config|dataframe|libraries|hosts)::' \
    -e 'use[[:space:]]+(crate|super)::\{[^}]*\b(net|http|web|web_state|tls|dispatch|json|log|config|dataframe|libraries|hosts)\b' \
    -e '(^|[^[:alnum:]_])(tokio|hyper|rustls|ring|serde_json)(::|[[:space:]]*;)' \
    "$interp_src" || true)
fi

# W5 freeze: inspect the current extracted public IR model (and retain the
# legacy path while the compatibility facade is still present). Any semantic
# or module-graph import in either model is a contract violation.
ir_models=()
for candidate in "$repo_root/crates/bn_ir/src/model.rs" "$repo_root/src/ir/model.rs"; do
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
    done < <(rg -n --with-filename --no-heading --glob '*.rs' \
      -e '(^|[^[:alnum:]_])semantic::' \
      -e '(^|[^[:alnum:]_])module_graph::' \
      "$ir_model" || true)
  done
fi

# Section 6 / Activity 6.5 guards:
# 1. Ensure zero path-shims from crates into src/
while IFS=: read -r file_path line_num match_text; do
  [[ -n "$file_path" ]] || continue
  rel=${file_path#"$repo_root/"}
  gate_reject DEPS-PATH-SHIM "forbidden path-shim from crates into src (Activity 6.5): $rel:$line_num:$match_text"
done < <(grep -rnE '#\[path\s*=\s*".*(\.\./)+src/' "$repo_root/crates" 2>/dev/null || true)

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

if ((GATE_STATUS != 0)); then
  echo "forbidden dependency check failed" >&2
  exit 1
fi
echo "forbidden dependency check passed"
