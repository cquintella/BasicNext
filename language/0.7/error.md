# Basic Next Error contract

`Error` is a final core object type with an ordinary identifier. A program
can receive one from a fallible operation or construct one directly.
A user class must not `EXTENDS Error`.

## Construction (BDFL decision, 2026-12-20)

`NEW Error(domain, code, operation, message, cause)` yields an `Error`.
The five required arguments have the field types below, in order.
If the code is zero or negative or any string is empty, execution stops
at construction with `INVALID_ERROR_ARGUMENT`, including for literal arguments.
Construction never logs, throws or implicitly returns from the caller.
The supplied domain and operation describe the failure and do not authenticate
its origin. Severity and logging destinations are caller policy.

## Fields

| Field | Type | Contents |
| --- | --- | --- |
| `Domain` | `STRING` | Canonical owner of the code table, independent of import aliases and methods. |
| `Code` | `INTEGER` | A portable constant of the capability or module that owns the operation. |
| `Operation` | `STRING` | The canonical qualified name of the failing operation, independent of import aliases (`HOST.FileSystem.Open`). |
| `Message` | `STRING` | What failed, naming the inputs that identify the failure. Never empty. |
| `Cause` | `STRING` | Why it failed: the violated rule, the policy that denied it, or the operating-system error. Never empty. |

### Canonical domains (BDFL decision, 2026-12-20)

Core operations use hierarchical domains. Domain identifies the owner of
the failure. Operation still identifies the particular call.

| Producer | Domain |
| --- | --- |
| `ASC`, `CHAR` | `CORE.String` |
| Failures of `AWAIT` itself, including `TIMEOUT`, `TASK_FAILED` and `STOPPED` | `CORE.Task` |

#### CORE.String codes and migration (BDFL decision, 2026-12-20)

| Operation | Code | Failure |
| --- | ---: | --- |
| `ASC` | 1 | Empty input string |
| `CHAR` | 2 | Negative value, surrogate or value above U+10FFFF |

Previously both operations returned code 1. Change checks for a failed
`CHAR` from 1 to 2. When processing older records, use `Operation` to
distinguish the two failures. New records use the pair `Domain`, `Code`.

#### Other producers

`CORE.Temporal` names the temporal family. The [temporal contract](temporal.md)
still specifies runtime diagnostics for invalid parses and formats. Those
stops produce no `Error` value and have no observable `Domain` field.

For HOST failures the domain is the canonical capability name (for example,
`HOST.FileSystem`). For native modules the call boundary supplies the canonical
module owning the codes, even when the report is absent. A native report carries a
domain only for an `Error` the library received and gives back: a forwarded
error keeps its original domain.

### Field stability and output

The fields are immutable. `Domain`, `Code`, `Operation`, and `Message` are identical on
every backend and host for the same failure; `Cause` may carry
operating-system text, which differs between hosts.

An `Error` a task or a library callback returns crosses to its caller with each
text field cut to its first 4,095 bytes of UTF-8, at a character boundary, the
same on every backend (BDFL decision, 2026-12-23). Shorter texts, and an
`Error` that stays in its copy of the program, are unchanged.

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

A stop that names a library member names the one the program called at that
place, never a member the library keeps for itself (BDFL decision, 2026-12-26).
A call through an `INTERFACE`, a base class or a `FUNCTION` value names the
member that ran. `LIBRARY_CONTRACT_BROKEN` names the member the program called
and then the native member that broke the contract, which its author has to
correct. A library body that calls program code is not on the way of a call that
code makes: that call is the program's, and names the member it calls.

When a task started by a library member stops after that member has returned,
the diagnostic keeps the program call that originated the task and the name
of the public member (BDFL decision, 2026-12-27).

## No default value

An `Error` has no default value (BDFL decision, 2026-10-05). A `LET`, a class or
`STRUCT` field, or a vector whose type is `Error` (or whose elements are
`Error`) needs an initializer that is an `Error` the program received or constructed, and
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

`RequireLive(live AS BOOLEAN) AS VOID` checks the lifetime of a value whose
state is managed by its defining module (BDFL decision, 2026-12-20). With
`TRUE` it returns normally. With `FALSE` it stops with
`USE_AFTER_RELEASE` at the call. `RequireLive` must be called directly.
The check has no effect on reference
counts or bindings. An object can store its live state in a field shared
by all its aliases and clear the field after transferring its contents.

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
