#!/usr/bin/env bash
# Shared report helper of the repository gate scripts. A rule rejects with
#   gate_reject RULE-ID "message"
# so its output names the stable rule ID registered in the gate inventory
# (tests/support/gate_inventory.rs), and GATE_STATUS becomes 1. A script that
# collects every violation exits with "$GATE_STATUS"; one that stops at the
# first exits 1 itself.
#   source "$repo_root/tests/gate-rule.sh"

GATE_STATUS=0

gate_reject() {
  local rule=$1
  shift
  printf 'gate rule %s: %s\n' "$rule" "$*" >&2
  GATE_STATUS=1
}
