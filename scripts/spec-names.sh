#!/usr/bin/env bash
# spec-names.sh: where each name a change relies on is defined in the
# specification, and whether it is spelled as defined.
#
# What it is for
#   Before a change names a keyword, type, construct, member or protocol
#   method, the name must exist in the specification: the reserved words
#   (language/0.7/keywords.md), the grammar (language/0.7/0.7.ebnf), the
#   module declarations (modules/bn/*.bn) or the editor services
#   (language/0.7/ide-tooling.md). Reserved words are exact uppercase, so a
#   name found only in another letter case is reported as such. Words of
#   other BASIC dialects that Basic Next does not have are flagged.
#
# Usage
#   scripts/spec-names.sh [--modules <dir>]... <name>...
#
#   --modules <dir>   also search the module declarations in <dir> (repeatable),
#                     e.g. ../bnstandardlibs/modules/bn
#   -h, --help        this text
#
# Examples
#   scripts/spec-names.sh ASYNC AWAIT Release
#   scripts/spec-names.sh --modules ../bnstandardlibs/modules/bn ABS Dot
#   scripts/spec-names.sh ELSEIF WEND
#
# Exit status: 0 every name is defined as spelled; 1 a name is missing, found
# only in another case, or belongs to another dialect; 2 invalid use.
set -u

usage() { sed -n '2,/^set -u/p' "$0" | sed '$d; s/^# \{0,1\}//'; }
die() { echo "spec-names: $1" >&2; echo "run with --help for usage" >&2; exit 2; }

root=$(cd "$(dirname "$0")/.." && pwd)
module_dirs="$root/modules/bn"
names=""
while [ $# -gt 0 ]; do
  case "$1" in
    -h|--help) usage; exit 0 ;;
    --modules) [ $# -ge 2 ] || die "--modules needs a directory"; [ -d "$2" ] || die "'$2' is not a directory"; module_dirs="$module_dirs $(cd "$2" && pwd)"; shift 2 ;;
    -*) die "unknown option '$1'" ;;
    *) names="$names $1"; shift ;;
  esac
done
[ -n "$names" ] || die "no name given"

spec="$root/language/0.7"
# Words of other BASIC dialects that Basic Next does not have.
other_dialects=" SUB WEND ELSEIF REM TRY CATCH SELECT GOSUB "

# The files that define `name` (`flags` -i for any letter case), one per line,
# each read by its own form: a reserved word is a line of the list in
# keywords.md, a grammar terminal is quoted, an editor service is in
# backquotes, a module member is a word of the declarations.
defined_in() {
  local name=$1 flags=$2
  grep -lx $flags -- "$name" "$spec/keywords.md" 2>/dev/null
  grep -lF $flags -- "\"$name\"" "$spec/0.7.ebnf" 2>/dev/null
  grep -lF $flags -- '`'"$name"'`' "$spec/ide-tooling.md" 2>/dev/null
  for dir in $module_dirs; do
    grep -lw $flags -- "$name" "$dir"/*.bn 2>/dev/null
  done
}

status=0
for name in $names; do
  case "$other_dialects" in
    *" $name "*)
      printf '%-8s %-20s %s\n' DIALECT "$name" "a word of another BASIC dialect, not Basic Next"
      status=1
      continue
      ;;
  esac
  exact=$(defined_in "$name" "" | sed "s|^$root/||" | tr '\n' ' ')
  if [ -n "$exact" ]; then
    printf '%-8s %-20s %s\n' FOUND "$name" "$exact"
    continue
  fi
  other=$(defined_in "$name" "-i" | head -3 | tr '\n' ' ')
  if [ -n "$other" ]; then
    spelling=$( { grep -hix -- "$name" "$spec/keywords.md"; grep -hoiF -- "\"$name\"" "$spec/0.7.ebnf" | tr -d '"'; for dir in $module_dirs; do grep -hoiw -- "$name" "$dir"/*.bn; done; } 2>/dev/null | grep -vxF -- "$name" | sort -u | head -3 | tr '\n' ' ')
    printf '%-8s %-20s %s\n' CASE "$name" "defined only as: $spelling(letter case changes meaning)"
  else
    printf '%-8s %-20s %s\n' MISSING "$name" "not in keywords.md, 0.7.ebnf, ide-tooling.md or the module declarations"
  fi
  status=1
done
exit $status
