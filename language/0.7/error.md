# Basic Next Error contract

`Error` is a standard-library object, not a keyword. A program receives one
from a fallible operation (`T OR Error`); it cannot construct one
(`NEW Error` is not available). A user class must not `EXTENDS Error`.

## Fields (0.6.2)

| Field | Type | Contents |
| --- | --- | --- |
| `Code` | `INTEGER` | A portable constant of the capability or module that owns the operation. |
| `Operation` | `STRING` | The canonical qualified name of the failing operation, independent of import aliases (`HOST.FileSystem.Open`). |
| `Message` | `STRING` | What failed, naming the inputs that identify the failure. Never empty. |
| `Cause` | `STRING` | Why it failed: the violated rule, the policy that denied it, or the operating-system error. Never empty. |

The fields are immutable. `Code`, `Operation`, and `Message` are identical on
every backend and host for the same failure; `Cause` may carry
operating-system text, which differs between hosts.

`PRINT` of an `Error` writes
`Error <Code> in <Operation>: <Message> (cause: <Cause>)`.

A capability or module publishes its codes as `INTEGER` constants
(`FS.NOT_FOUND`, `Net.TIMEOUT`); values are stable and distinct within their
owner. An operating-system error number may appear in `Cause`, never in
`Code`. Code tables: `HOST.FileSystem` in [host.md](host.md), `HOST.Net` in
[host-net.md](host-net.md), `HOST.Exec` in [0.7.md](0.7.md#hostexec-051),
`HOST.Env` in [host-env.md](host-env.md).

Standard modules: `BNCrypto` in `bnstd/language/0.7/bncrypto.md`, `BNData` in
`bnstd/language/0.7/bndata.md`, `BNDispatch` in `bnstd/language/0.7/bndispatch.md`,
`BNJson` in `bnstd/language/0.7/bnjson.md`, `BNLog` in `bnstd/language/0.7/bnlog.md`,
`BNSqlite` in `bnstd/language/0.7/bnsqlite.md` and `BNWeb` in `bnstd/language/0.7/bnweb.md`,
each in its "Errors" section; the values are the constants each module
exports (`crates/bn_types/src/error_codes.rs` holds them once). `BNMath`
and `BNString` return no `Error`: a `BNMath` misuse stops the program with a
run-time diagnostic, and `BNString` answers `NULL` where an operation has no
result (see `bnstd/language/0.7/math.md`, `bnstd/language/0.7/bnstring.md`).

A library member whose contract stops the program reports the stop at the
program's call, on both backends, with the run-time diagnostic its contract
names; the output printed before the call is kept, and a host that runs the
program in its own process (an editor, a REPL, a notebook) keeps running. A
library that stops with a diagnostic its contract does not name, or signals a
stop without naming one, stops the program at the call with
`LIBRARY_CONTRACT_BROKEN`, which names the member and what the library
reported: the defect is in the library, not in the program
(BDFL decision, 2026-11-19).

The same holds for a member a library implements in BN (a `body` member of
its module): a run-time stop inside that body is reported at the program's
call to the member, with the stop's own diagnostic, not at a line of the
library's module file (BDFL decision, 2026-11-26).

## No default value

Decided (BDFL decision, 2026-10-05). Because a program cannot
construct an `Error`, an `Error` has no default value: a `LET`, a class or
`STRUCT` field, or a vector whose type is `Error` (or whose elements are
`Error`) needs an initializer that is an `Error` the program received, and
omitting it is a `TYPE_MISMATCH`. An alternative such as `T OR Error` already
needs an initializer (0.7.md, "STATIC field type defaults").

```basic
LET found AS INTEGER OR Error = ASC("")   // an Error from a fallible call
IF found IS Error THEN
    LET e AS Error = found                 // narrowed: valid
END IF
LET missing AS Error                       // TYPE_MISMATCH: no default
```

A vector whose element type has no default — a class (`Box[2]`), an
interface, `Error` — also needs an initializer (BDFL, 2026-10-07; [0.7.md,
"STATIC field type defaults"](0.7.md#static-field-type-defaults-04)).

**Fixtures:** `tests/grammar/valid/error-from-fallible-call.bn` (accept and
run), `tests/grammar/invalid/error-without-initializer.bn`,
`error-field-without-initializer.bn`, `error-vector-without-initializer.bn`.

## Runtime diagnostics are not `Error` values

In 0.1, `TryParse` operations return their documented value type or `Error`
when failure is an expected result. `Parse` operations require success and
raise the runtime error `PARSE_ERROR` when parsing fails.

In 0.2, `Float.TryParse` is withdrawn. Numeric text conversion is core `VAL`
(moved from `BNMath` by BDFL decision, 2026-12-07), which always returns
`FLOAT` and does not use `Error`. Strict typed literal parsing is
`BNString.ToNumber` (`INTEGER OR INT64 OR FLOAT OR NA`).
Temporal `Parse` operations still raise `PARSE_ERROR`. File and CSV
operations return `T OR Error`; they do not raise exceptions. Unterminated
CSV quotes, `WriteCSV` I/O failure, and `WriteBytes` I/O failure are
`Error` values, not runtime diagnostics. `ReadBytes` I/O, a closed file,
and a text-family file are `Error` on `INTEGER OR EOF OR Error`.
