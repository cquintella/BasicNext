#!/usr/bin/env bash
# Every package in Cargo.lock is free of unaccepted security advisories:
# the advisories policy in deny.toml ([advisories]). Fails closed when cargo-deny
# is missing, so the check cannot pass by not being checked.
#   tests/check-advisories.sh
# A stale exception (an ignored advisory or an allowed license that no
# package needs) is a violation too. Exit 0 clean, 1 rejected, 2 not checked.
set -euo pipefail

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
cd "$repo_root"
source "$repo_root/tests/gate-rule.sh"
source "$repo_root/tests/cargo-deny-findings.sh"

findings=$(cargo_deny_findings advisories advisory-not-detected) || exit 2
while IFS= read -r finding; do
  [[ -n $finding ]] && gate_reject DEPS-ADVISORIES "$finding"
done <<<"$findings"
exit "$GATE_STATUS"
