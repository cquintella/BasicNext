# HOST capabilities

## Status

Accepted host contract for Basic Next 0.1, with the 0.2 capabilities in
[Random (0.2)](#random-02), [File system (0.2)](#file-system-02), and the
amended [Console](#console) section. Host capabilities are reached as
`HOST.<name>`, with or without an `IMPORT HOST.name AS alias` that only names
the capability (0.7.1; BDFL decision, 2026-12-05); there is no separate
plugin syntax. Availability follows the capabilities a program uses
([0.7.md, Host capabilities](0.7.md#host-capabilities)).

## Command-line environment

0.2 withdraws `HOST.Main` (`SYSTEM`, `ArgumentCount`, `Argument`). The
program reads arguments through `HOST.Args`. No `IMPORT` is required.
`HOST.Args` is valid only in the body of `FUNCTION Start`; anywhere else it
is the static error `HOST_START_SCOPE` (0.7.1; BDFL decision, 2026-12-05).

```basic
FUNCTION Start() AS VOID
    PRINT HOST.Args[0]
    PRINT LEN(HOST.Args)
END FUNCTION
```

`HOST.Args[0]` is the absolute path of the executed file (`.bn` source under
`bni run`; the produced binary after `bnc`). The path is rooted: `/...`
on Unix, `C:\...` (or another drive root) on Windows. `HOST.Args[1]` and
later are the program arguments (`bni run file.bn -- ...`). `LEN(HOST.Args)`
includes entry `0`. An out-of-range index raises `INDEX_OUT_OF_BOUNDS`.

`HOST.Args` is not a value: only `LEN(HOST.Args)` and `HOST.Args[index]`
are valid. Indexing is read-only.

The reference `bni run` command always provides `HOST.Args` to `Start`.

## Console

`HOST.Console` is the named console capability. Capability names after `HOST.`
use an initial capital letter (`HOST.Args`, `HOST.Clock`, `HOST.Console`,
`HOST.Random`, `HOST.FileSystem`; from 0.3, `HOST.Net` for networking — never `HOST.Network`).

0.1 statements `CLS(HOST.Console)` and `BEEP(HOST.Console)` are withdrawn in
0.2. Console operations are methods. `PRINT` and `INPUT()` remain the default
stream macros and do not require the import.

```basic
IMPORT HOST.Console AS CON

CON.Cls()
CON.HideCursor()
CON.SetForeground(0x00FF00)
CON.PrintAt(1, 1, "ready")
CON.Flush()
LET cols AS INTEGER = CON.NumCols()
LET rows AS INTEGER = CON.NumRows()
LET colors AS INTEGER = CON.NumColors()
LET ch AS STRING = CON.ReadAt(1, 1)
CON.ShowCursor()
```

`HOST.Console.Cls()` and `HOST.Console.Beep()` are also valid without an
alias. `Cls` writes the portable ANSI erase-display-and-home sequence
(optionally filling with a `UINT32` `0x00RRGGBB` background color);
`Beep`, `HideCursor`, `ShowCursor`, `Flush`, and `SetForeground` remain
available when standard output is piped.

`PrintAt`, `ReadAt`, `NumCols`, `NumRows`, and `NumColors` require a TTY.
If a call executes and stdout is not a TTY, that call raises
`HOST_CAPABILITY_UNAVAILABLE`. A call that does not run does not fail. The
method contract is [console.md](console.md) (including 0.7.4 additions,
BDFL decision, 2026-12-15).

The reference `bni run` command provides `HOST.Console`.

## Keyboard

`HOST.Keyboard` is the named non-blocking keyboard capability (BDFL decision,
2026-12-15). An optional `IMPORT HOST.Keyboard AS KB` alias has the same type
as `HOST.Keyboard`.

```basic
IMPORT HOST.Keyboard AS KB

LET avail AS BOOLEAN OR Error = KB.KeyAvailable()
LET key AS INTEGER OR Error = KB.PollKey()
LET held AS BOOLEAN OR Error = KB.IsDown(KB.KEY_UP)
LET cleared AS VOID OR Error = KB.Flush()
```

All operations are non-blocking and return `T OR Error`. `PollKey()` returns `0`
(`KEY_NONE`) when the queue is empty and never returns `Error` for an empty
queue. Key constants (`KEY_NONE`, ASCII controls, `KEY_UP`..`KEY_F12`,
`KEY_SHIFT`/`KEY_CTRL`/`KEY_ALT`, `KEY_QUIT`) and portable error codes
(`NOT_A_TTY`, `UNSUPPORTED`, `IO_ERROR`, `POLICY_DENIED`) are defined in
[keyboard.md](keyboard.md).

## Clocks

`HOST.Clock` separates nondeterministic clock acquisition from pure timestamp
conversion:

```basic
IMPORT HOST.Clock AS Clock

LET now AS TIMESTAMP = Clock.Now()
LET started AS INT64 = Clock.Timer()
```

`Clock.Now()` returns a `TIMESTAMP`: signed milliseconds since
1970-01-01T00:00:00Z. `Clock.Timer()` returns a nondecreasing `INT64` count
of nanoseconds from an unspecified origin. A monotonic value measures elapsed
time only; it is not a timestamp and cannot be converted to a calendar date.

The observable clock resolution may be coarser than its return unit. The
reference `bni run` command provides both clocks.

## Random (0.2)

```basic
IMPORT HOST.Random AS R

LET unit AS FLOAT = R.Random()
R.Seed(1)
```

Any module may import `HOST.Random` (same rule as `HOST.Clock`, not
`HOST.Main`).

| Method | Meaning |
| --- | --- |
| `Random() AS FLOAT` | One value in `[0, 1)`. |
| `Seed(n AS INTEGER) AS VOID` | Makes the subsequent sequence deterministic. |

Without `Seed`, the host chooses a non-zero initial state once per process.
Tests inject a provider, the same idea as `HOST.Clock`. `RND` is not a
`BNMath` name.

After `Seed(n)`, the sequence is deterministic and is the same in the
reference interpreter and in `bnc`. The generator is **xorshift64\***
with a 64-bit state:

1. Let `state` be `n` converted to `INT64` (0.1 conversion) and then
   reinterpreted as unsigned 64-bit. If `state` is `0`, set `state` to `1`.
2. Each `Random()` updates `state`:
   `state = state XOR (state shifted right 12 bits)`;
   `state = state XOR (state shifted left 25 bits)`;
   `state = state XOR (state shifted right 27 bits)`;
   then multiply `state` by the constant `0x2545F4914F6CDD1D` (unsigned
   64-bit wrap).
3. The return value is the top 53 bits of that product, divided by `2^53`,
   as `FLOAT` in `[0, 1)`.

Shifts are logical. The reference `bni run` command provides `HOST.Random`.

## File system (0.2)

File access is a host capability. It is not a set of keywords. `OPEN`,
`CLOSE`, `READ`, and `WRITE` are not reserved words.

```basic
IMPORT HOST.FileSystem AS FS

LET file AS FS.File OR Error = FS.Open("data.txt", FS.READ)
IF file IS Error THEN
    PRINT file.Message
    RETURN
END IF
LET closed AS VOID OR Error = file.Close()
IF closed IS Error THEN
    PRINT closed.Message
END IF
```

Mode constants are `INTEGER` members of the capability object:

| Name | Meaning |
| --- | --- |
| `FS.READ` | `0` — open for reading |
| `FS.WRITE` | `1` — create or truncate for writing |
| `FS.APPEND` | `2` — write at end; create if missing |

`FS.Open(path AS STRING, mode AS INTEGER) AS FS.File OR Error` returns a
file handle or an `Error`. An unknown mode is a static error when the mode
is a literal that is not one of the three constants; a computed unknown mode
returns `Error`.

`FS.File` is a class. `NEW FS.File()` is legal: it constructs a **closed**
file (no operating-system handle, no path). Methods other than `Close` on a
closed file return `Error`. `FS.Open` constructs and returns a different,
open instance.

A file is released with `Close()`. `DELETE` was removed in 0.5 and is not
sugar over `Close`: HOST resources close through their capability methods
(see "HOST: `Close` / `*_close` only" in [`0.7.md`](0.7.md)).

An open `FS.File` that becomes unreachable without `Close` — its last
binding ends, by scope exit, reassignment or `RELEASE` — is closed at that
point, as `Close` would, and any error of that close is discarded (BDFL,
2026-10-12). Programs should still call `Close` to see its result.

A user class must not `EXTENDS FS.File`. Hold a `File` in a field instead.

`FS.Open` is a factory on the capability. It does not store the result into
an existing closed instance; it allocates a new object.

`FS.File` methods:

| Method | Meaning |
| --- | --- |
| `Close() AS VOID OR Error` | Flushes (`sync_all` / `fsync`) and releases the handle. A flush failure returns `Error`; the handle is still released. Idempotent: a closed file returns success (`VOID`), not `Error`. |
| `ReadLine() AS STRING OR EOF OR Error` | One text line without the line ending; `EOF` at end of file. A closed file, a binary-family file, or an I/O failure is `Error`. |
| `ReadAll() AS STRING OR Error` | Remaining text contents. |
| `ReadBytes(buffer AS POINTER TO BYTE[]) AS INTEGER OR EOF OR Error` | Fills `buffer`; returns the byte count, or `EOF` when no bytes remain. A closed file, a text-family file, or an I/O failure is `Error`. |
| `Write(text AS STRING) AS VOID OR Error` | Writes text, no extra newline. |
| `WriteLine(text AS STRING) AS VOID OR Error` | Writes text plus one line ending. |
| `WriteBytes(buffer AS POINTER TO BYTE[], count AS INTEGER) AS VOID OR Error` | Writes `count` bytes from `buffer`. `LEN(buffer)` is the 0.2 region length. `count` must be in `0` through `LEN(buffer)` inclusive; otherwise `INDEX_OUT_OF_BOUNDS`. |

After the first successful text method (`ReadLine`, `ReadAll`, `Write`,
`WriteLine`) a file is in **text** use. After the first successful byte
method (`ReadBytes`, `WriteBytes`) it is in **binary** use. A later call
from the other family returns `Error`. `EOF` from `ReadLine` or
`ReadBytes` is a successful family method. Unused and closed files have no
family.

A flush failure is observable only as the `Error` returned by `Close`.

Paths are `STRING`. Text is UTF-8. Invalid UTF-8 on a text read returns
`Error`.

Capability-level helpers, without a file object:

| Method | Meaning |
| --- | --- |
| `Exists(path AS STRING) AS BOOLEAN OR Error` | `TRUE` if a regular file exists at `path`. Missing path or a directory at `path` is `FALSE`. Permission or other I/O failure is `Error`. |
| `DeleteFile(path AS STRING) AS VOID OR Error` | Removes a file. A missing path is `Error`. |
| `IsDirectory(path AS STRING) AS BOOLEAN OR Error` | `TRUE` if `path` is a directory. A file or a symbolic link at `path` is `FALSE`; a missing path is `Error` (0.6.12). |

### Directories, private files, copy and move (0.6.12)

| Method | Meaning |
| --- | --- |
| `GetCurrentDirectory() AS STRING OR Error` | The absolute path of the working directory of the process. |
| `SetCurrentDirectory(path AS STRING) AS VOID OR Error` | Makes the directory `path` the working directory. |
| `CreateDirectory(path AS STRING) AS VOID OR Error` | Creates one owner-only directory. Its parent must exist. |
| `RemoveDirectory(path AS STRING) AS VOID OR Error` | Removes one empty directory. |
| `OpenNew(path AS STRING) AS FS.File OR Error` | Creates one owner-only file and returns it open for writing, as `FS.WRITE` does. |
| `Copy(source AS STRING, destination AS STRING) AS VOID OR Error` | Copies the bytes of one regular file to a new owner-only file. |
| `Move(source AS STRING, destination AS STRING) AS VOID OR Error` | Renames one entry on the same file system. |

**Symbolic links.** None of these methods follows a symbolic link at the
final component of a path, and nothing is written through one. A link is not
a directory (`IsDirectory` is `FALSE`; `SetCurrentDirectory` and
`RemoveDirectory` return `FS.IS_NOT_DIRECTORY`), not a source to copy
(`FS.INVALID_ARGUMENT`), and an existing name (`FS.ALREADY_EXISTS` for
`CreateDirectory`, `OpenNew`, and the destination of `Copy` or `Move`).
`Move` of a link renames the link itself. On Windows a junction or any other
reparse point counts as a symbolic link. Under a `--read-root` or
`--write-root`, a link on the way to the final component is refused as
`FS.Open` refuses it; without a root, the directories on the way are those
the operating system resolves.

**Owner-only.** On Unix, `CreateDirectory` sets mode `0700`, and `OpenNew`
and the destination of `Copy` set mode `0600`, after the create and whatever
the umask is. An entry that keeps a group or other permission bit is removed
and the call returns `FS.PERMISSION_DENIED`. Inherited access-control lists
are not inspected. On Windows the new entry inherits the access-control list
of its parent, so it is owner-only only where the parent is, as in the user
profile (BDFL decision, 2026-10-28). `Copy` copies only the bytes: not the
mode, owner, setuid, setgid or sticky bit, access-control list, or times.
`Move` keeps the entry itself, with its mode and owner; a private file stays
private only when it was created private. `FS.Open` is unchanged: it creates
with mode `0666` narrowed by the umask.

**Existing and missing entries.** `CreateDirectory`, `OpenNew`, and `Copy`
never change an existing entry: an existing name is `FS.ALREADY_EXISTS`, and
an existing directory keeps its mode. `Move` replaces a regular file at the
destination; a directory or a symbolic link there is `FS.ALREADY_EXISTS`.
`Move` between file systems is `FS.IO_FAILED`, with no copy in its place.
A missing parent (`CreateDirectory`, `OpenNew`, the destination of `Copy`),
or a missing path (`IsDirectory`, `SetCurrentDirectory`, `RemoveDirectory`,
the source of `Copy` or `Move`) is `FS.NOT_FOUND`. `RemoveDirectory` of a
directory with entries is `FS.DIRECTORY_NOT_EMPTY`, and of a file is
`FS.IS_NOT_DIRECTORY`. `Copy` from a directory is `FS.IS_DIRECTORY`. A failed
`Copy` leaves no destination.

**Working directory.** A process has one working directory.
`SetCurrentDirectory` changes it for every task of the program and, when a
host runs the program inside its own process (`bni eval --session`,
`bni dap`), for that host as well (BDFL decision, 2026-10-28). A program that
runs tasks should not change directory while they run. Every
`HOST.FileSystem` method resolves a relative path against the working
directory and then applies the execution policy to the result.

**Execution policy.** `IsDirectory`, `GetCurrentDirectory`,
`SetCurrentDirectory` (the directory entered) and the source of `Copy` are
reads: under `--sandbox` the path must sit
inside a read root, the root itself included. The roots are the directory of
the running program (the `.bn` file, or the executable), for reads and for
writes, and those that `--read-root` and `--write-root` add (BDFL decision,
2027-01-02). `bni eval` and a session have no program file, so only the added
roots.
`CreateDirectory`, `OpenNew`, `RemoveDirectory`, the destination of `Copy`,
and both paths of `Move` are writes: the path must sit inside a
write root. A root itself is never a write target: `CreateDirectory` of a
root is `FS.ALREADY_EXISTS`, and `RemoveDirectory` or `Move` of a root is
`FS.POLICY_DENIED`. Under a sandbox, `GetCurrentDirectory` returns
`FS.POLICY_DENIED` when the working directory is outside every read root.
`host.filesystem.mode = "read-only"` denies every write and
`host.filesystem.mode = "deny"` every method. A denied call is
`FS.POLICY_DENIED` and changes nothing.

### File system errors (0.6.2)

`Code` of a `HOST.FileSystem` `Error` ([error.md](error.md)) is one of these
`INTEGER` members of the capability object:

| Constant | Value | When |
| --- | ---: | --- |
| `FS.INVALID_ARGUMENT` | 1 | Computed unknown mode; path text the host cannot use; a `Copy` source that is a symbolic link |
| `FS.NOT_FOUND` | 2 | `Open` for `READ` or `DeleteFile` of a missing path; a missing path or parent in the 0.6.12 methods |
| `FS.PERMISSION_DENIED` | 3 | The operating system refuses access; an owner-only create that keeps a group or other bit |
| `FS.IS_DIRECTORY` | 4 | `Open` or `DeleteFile` of a directory; `Copy` from a directory |
| `FS.CLOSED` | 5 | A method other than `Close` on a closed file |
| `FS.WRONG_FAMILY` | 6 | A text method in binary use, or a byte method in text use |
| `FS.INVALID_UTF8` | 7 | A text read meets bytes that are not UTF-8 |
| `FS.IO_FAILED` | 8 | Any other read, write, or flush failure; `Move` between file systems |
| `FS.POLICY_DENIED` | 9 | The execution policy denies the path or the operation |
| `FS.IS_NOT_DIRECTORY` | 10 | `SetCurrentDirectory` or `RemoveDirectory` of a file or a symbolic link (0.6.12) |
| `FS.DIRECTORY_NOT_EMPTY` | 11 | `RemoveDirectory` of a directory with entries (0.6.12) |
| `FS.ALREADY_EXISTS` | 12 | `CreateDirectory`, `OpenNew`, or `Copy` to an existing name; `Move` onto a directory or a symbolic link (0.6.12) |

The values 10 to 12 follow the existing ones (BDFL decision, 2026-10-28).

Outside 0.6.12: listing a directory (`ListDirectory`, planned for a later release),
`chmod` / `chown`, `Seek`, `Flush`, and a `Path` object.

The Jupyter 0.2 kernel does not grant files: a module that imports
`HOST.FileSystem` fails before `Start` with `HOST_CAPABILITY_UNAVAILABLE`.
The reference `bni run` command provides it for the local process, subject
to ordinary OS permissions.

## Availability

## HOST.Exec (0.5.1)

`HOST.Exec` is a capability for launching an operating
system executable. `Run(program, args)` resolves an explicit path or `PATH`,
starts the child without a shell, closes child stdin, and waits while the BN
process continues running. It does not interpret BN source and does not replace
the BN process. The result and limits are defined in
[`host-exec.md`](host-exec.md) and the [0.5 language specification](0.7.md#hostexec-051);
the interpreter and the native (LLVM) backend implement it with the same
observables.

A host capability the program uses, with or without `IMPORT`, that the
selected host cannot provide fails before `Start` with
`HOST_CAPABILITY_UNAVAILABLE`.

`HOST.Memory` is not part of Basic Next 0.1 or 0.2. BN-owned typed regions
use `NEW TYPE[count]`. Shared memory, memory-mapped I/O, device buffers, and
FFI memory require a later capability contract.

Networking in later releases is the capability **`HOST.Net`** (see
[`host-net.md`](host-net.md)). The name **`HOST.Network`
must not be used** — it is not a capability. Time zones, concurrency, GPU
devices, DOM access, and other optional capabilities remain outside 0.2 in
this document's historical scope.

## HOST.NativeHandle (0.7.0)

`HOST.NativeHandle` is a base type for opaque native
handle classes in native library modules (BDFL decision, 2026-11-30):

```basic
IMPORT HOST.NativeHandle AS NativeHandle

EXPORT CLASS Counter EXTENDS NativeHandle
    PUBLIC FUNCTION CONSTRUCTOR(start AS INT64)
    END FUNCTION
    PUBLIC FUNCTION Value() AS INT64
    END FUNCTION
END CLASS
```

`EXTENDS HOST.NativeHandle` needs no `IMPORT` (0.7.1; BDFL decision,
2026-12-05). With the import above, `EXTENDS NativeHandle` is the same base.

`HOST.NativeHandle` declares no members. A class extending it declares no
instance fields, no `STATIC` variables (`CONST` declarations are allowed), and
no Basic Next `DESTRUCTOR`. Its lifetime is governed by ARC: `RELEASE` drops
one strong reference and the provider's destroy function runs when the last
strong reference ends. `IS` and `IS NULL` compare the handle identity, and
values of a native handle class never cross an `ASYNC` task boundary. See
[`0.7.md`](0.7.md#native-members-and-hostnativehandle-070) for the full
normative rules.
