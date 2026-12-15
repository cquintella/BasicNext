# Basic Next Error contract

`Error` is a core object type with an ordinary identifier. A program receives one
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
`HOST.Env` in [host-env.md](host-env.md), `HOST.Keyboard` in
[keyboard.md](keyboard.md), and `HOST.Config` in
[0.7.md](0.7.md#hostconfig-registry-reads).

A natively implemented library member reports a failure through its call's
report (`bn_report_set`: a code, the operation, the message and the cause).
The `Error` the call returns takes the reported code as its `Code` only when
that code is positive; a call that reports no code, or reports zero or a
negative code, gives `Code` 1. The status the member returns says only that
the call failed; it is never the `Code`. The rule is the same on every backend
(BDFL decision, 2026-12-13), so a module publishes positive codes. A member
with the stop convention reports a stop, not an `Error`, and is not affected.

Each external module's contract defines which outcomes its operations return,
which conditions stop the program, and which error constants it exports.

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

In 0.2, `Float.TryParse` is withdrawn. The core built-in `VAL` always returns
`FLOAT` and does not use `Error` (BDFL decision, 2026-12-07). The
[temporal contract](temporal.md#construction-and-interchange) names the
diagnostic for each built-in parser.

`WriteBytes` I/O failure is an `Error` value. `ReadBytes` returns `Error`
on I/O failure, a closed file, or a text-family file. See
[HOST.FileSystem](host.md#file-system-02) for file operation signatures and
outcomes.
