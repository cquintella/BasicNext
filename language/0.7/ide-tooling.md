# Basic Next 0.3 IDE Tooling

## Status

Accepted 0.3 delivery scope. This document defines the boundary for native
Language Server Protocol (LSP) and Debug Adapter Protocol (DAP) tooling. The
wire API, dependency set, and capability matrix require the WBS Phase 0
decision gate before implementation.

## Scope

The Rust reference frontend provides native, local LSP 3.18 and DAP services.
Both protocols use their published standard JSON message framing over stdio.
The existing VS Code extension remains a client; it must use these services
when available rather than duplicate parsing or semantic analysis.

Mandatory LSP features are:

- `initialize`, `initialized`, `shutdown`, and `exit` lifecycle handling;
- `textDocument/didOpen`, `textDocument/didChange`, and
  `textDocument/didClose` with full-document replacement in 0.3;
- diagnostics from incomplete source without requiring a file save;
- go to definition and find references for resolved symbols;
- context-aware completion using the parser and semantic model.

Mandatory DAP features are:

- `initialize`, `launch`, `configurationDone`, `disconnect`, and `terminate`;
- launch and breakpoints on executable source spans;
- continue, pause, step over, step into, and step out;
- stack frames and inspection of in-scope locals while execution is paused.

The adapter sends `initialized` once, after the answer to the `launch` it
accepted, and the program starts at `configurationDone` (BDFL decision,
2026-12-25): the breakpoints and exception filters sent between the two are set
before its first statement. A client that never sends `configurationDone` never
runs the program. A session that ends before it runs nothing and sends
`terminated` without `exited`.

Both services run locally over standard input/output. They must preserve BN
source spans and use the lexer, parser/AST, semantic analysis, and interpreter
pipeline; neither service owns a second frontend or interpreter.

The reference runtime exposes a read-only `runtime::DebugHook` callback through
`execute_with_host_debug` and a terminate/continue control callback through
`execute_with_host_debug_control`; the tasks and callbacks the program starts
report to the `Debugger` its host carries. The DAP service runs the validated
module in a dedicated execution thread and maps `continue`, `pause`, and step
requests to them. It reports instruction source spans and read-only symbol/value
snapshots; DAP `scopes` and `variables` expose those snapshots, and `evaluate`
answers the expressions of [Expressions in the debugger](#expressions-in-the-debugger).

A scalar value in `variables` is the text `PRINT` writes for it, followed by
` AS ` and its canonical type name (`TYPEOF`): `3 AS INT32`, `2.5 AS FLOAT64`,
`TRUE AS BOOLEAN`; a `STRING` is shown between double quotes (`"b" AS STRING`).
`NULL`, `NA` and `EOF` are shown as themselves. An object keeps its class,
id and strong count. A value past 64 KiB is cut and ends with `…`; a list of
variables that does not fit the message bound shows the first ones, the last of
them without its value. Only the bindings the paused statement can name are
listed and answered: a block that ended takes its own with it, and the variable
of a `FOR` belongs to the body of the loop.

### Threads

A thread of the debugger is one run of the program's code (BDFL decision,
2026-12-25). `Start` is thread 1, from the start to the end of the program. Each
`ASYNC` task, task of a library's queue, handler and callback is a thread while
its function runs, named by the function and the thread's number (`Worker #2`);
a number is not used again. `threads` lists them, and a `thread` event tells the
start and the end of each one but `Start`.

One stops, all stop: the `stopped` event names the thread that stopped and
carries `allThreadsStopped: true`, and every other thread stops before its next
statement. `continue` resumes them all. Time does not stop: the limit of an
`AWAIT` runs while the program is paused.

While the program is stopped, each thread answers for itself. One stopped before
a statement gives its stack, the bindings of its innermost frame and, in that
frame, `evaluate`. One inside an `AWAIT`, an `INPUT` or a call to a library or to
`HOST` that has not ended is shown at that statement until the program goes on,
even if the call ends before: its bindings are those of the moment it began to
wait, without the live objects, and `evaluate` is refused with the reason. A
thread that comes to neither within one second shows its stack alone. The numbers
of frames and variables hold until the program goes on.

A `pause` stops the program before the next statement of the first thread that
comes to one. When every thread is inside such a call, it stops the program at
once, in the thread with the lowest number, and each one is shown at its call
(BDFL decision, 2026-12-25). A `pause` of a stopped program does nothing.

A step belongs to the thread `threadId` names, the stopped one or another. It
begins at the statement that thread is shown at, and the other threads run until
it ends, when all stop. A breakpoint, a pause or a runtime error that stops the
program first ends the step, and a step past the end of its thread leaves the
program running. A step in a thread that is not live is refused.

The breakpoints belong to the program: a count of hits adds those of every
thread. The end of `Start`, `terminate` and `disconnect` end every thread before
its next statement. The adapter holds at most 1024 events the client has not
been sent; past that a new thread waits for the client to read.

### Expressions in the debugger

`evaluate` answers an expression of a closed, read-only subset while the
program is paused (BDFL decision, 2026-12-25):

- a literal, a binding of the frame, a `CONST` of its module;
- a field (`node.value`), a `STATIC` field that already has a value
  (`Node.count`) and an element (`grid[1][0]`, `word[0]`);
- the operators on numbers, the comparisons, `IS`, and `AND`, `OR`, `XOR` and
  `NOT`; `AND` and `OR` of `BOOLEAN` read the right operand only when it decides.

Anything else is refused, with nothing evaluated: a call, `NEW`, `++`, `--`,
`AWAIT`, `INPUT`, `HOST`, `AS`, `LEN` and a vector literal. Joining two `STRING`
values is a `TYPE_MISMATCH`. No code of the program runs, no object is made and
no count changes.

The paused interpreter evaluates the expression with the operators and the
typing rules of the program. An answer is written as a value in `variables`; one
past 64 KiB is cut. An expression that fails (`NUMERIC_OVERFLOW`,
`INDEX_OUT_OF_BOUNDS`, `NAME_NOT_FOUND`, ...) is answered with the code and the
message of its diagnostic, and the program stays paused. An expression holds at
most 4096 bytes and 256 levels, each operator of a chain counting as one.

Only the frame the program is paused in answers; `frameId` of a caller is
refused. After a runtime error that ends the program only the name of a kept
binding is answered.

### Breakpoints with a condition

A breakpoint of `setBreakpoints` may carry `condition`, `hitCondition` and
`logMessage` (BDFL decision, 2026-12-25). Each is checked when it is set; one
that cannot be read is answered `verified: false` with the reason, and the
breakpoint does not exist.

- `condition` is a [debugger expression](#expressions-in-the-debugger) of type
  `BOOLEAN`: the program stops only when it is `TRUE`. One that fails, or gives
  another type, stops the program, and `text` of the `stopped` event says why.
- `hitCondition` is a whole number above 0, alone (`3`, the third hit only),
  after `>=` (`>= 3`, the third and each one after) or after `%` (`% 3`, every
  third). A hit counts when the condition is `TRUE` or absent.
- `logMessage` does not stop the program: when the other two allow it, the
  message goes to the client as an `output` event of category `console`, one
  line of at most 64 KiB. Each debugger expression between braces becomes what
  `PRINT` writes for it, or its error message when it fails.

The program hits a breakpoint when it comes to the line; coming back from a call
the line made is not another hit. The end of a binding is not a statement: no
breakpoint and no step stops at the release of what a block declared, only in the
`DESTRUCTOR` it runs. A source holds at most 1024 breakpoints, one a
line, and those of a session take at most 16 MiB of memory. Each breakpoint of a
request is answered, in the order of the request; one without a line above 0, a
second one of a line and one past those limits are answered `verified: false`
with the reason. A request whose answer does not fit the message bound fails and
changes no breakpoint. Setting again a breakpoint that asks for the same keeps
its count.

What a debugged program writes reaches the client as `output` events, in
the order it was written and before any later `stopped` event: category
`stdout` for `PRINT` (BDFL decision, 2026-12-05), `stderr` for `EPRINT`
(BDFL decision, 2026-12-05). One event carries at most
64 KiB of program text, cut only between characters, so it stays under the
message bound. The adapter holds at most 1 MiB of output the client has
not yet been sent; a program that writes faster than the client reads waits
at its next write until the client catches up, and the adapter's memory
does not grow with the output.

A client that declares `supportsRunInTerminalRequest` in `initialize` gets
the program's terminal in the editor (BDFL decisions, 2026-12-05 and
2026-12-06). At `launch` the adapter makes a channel: a directory only the
user can open (mode 0700 on POSIX; the user's temporary directory on
Windows) holding a file with a port of `127.0.0.1` the adapter listens on
and a random 32-byte secret. It then asks the client, with the
`runInTerminal` request, to run `bni dap-console <file>`. The console reads
the file, connects and sends the secret first; a connection without the
secret is closed. Once the console is connected, the directory is removed
and the program's `PRINT` goes to the console's standard output and its
`INPUT()` reads lines the console reads from its standard input; the end of
that input is `EOF`. The program waits up to 30 seconds for the console
before it starts. A client that refuses `runInTerminal`, a console that
does not connect in time, and a client without
`supportsRunInTerminalRequest` keep the output as `output` events (below),
and `INPUT()` gets `EOF`. The directory is removed at the end of the session
in every case. `EPRINT` stays an `output` event with category `stderr`
whether or not the console connected (BDFL decision, 2026-12-06). The console ends when the program does; the program's
diagnostic, status and end still arrive as DAP events.

A debugged program has the host `bni run` gives it: the HOST runtime
configuration with its execution policy, and the native libraries it uses. One
that `bni run` does not start sends the same message in an `output` event with
category `stderr` and ends with status 2.

A debugged program that stops with an error it did not handle sends, before
it ends, one `output` event with category `stderr` whose text is that
diagnostic as `bni run` writes it to standard error: code, message, location,
source excerpt, cause and help (BDFL decision, 2026-12-05). The `exited`
event that follows carries the status `bni run` would return (1 for a
language error, 2 for a denied execution policy), then `terminated`.

The adapter offers one exception filter, `runtimeError` ("Runtime errors"),
on by default in the editor and off until `setExceptionBreakpoints` names
it (BDFL decision, 2026-12-05). With it on, a runtime error the program does
not handle stops the program before it ends: a `stopped` event with reason
`exception`, the stack of the statement that failed and of each call that
led to it, and the locals of every one of those frames through `scopes` and
`variables`, each frame as it was when the error left it. `exceptionInfo`
gives the diagnostic's code as `exceptionId`, its message as `description`
and `breakMode` `unhandled`. Locals are kept for at most 200 frames, the
innermost first; a deeper frame lists no scope. Once the client continues,
the program ends as above (diagnostic output, `exited`, `terminated`). An end
the client asked for (`terminate`, `disconnect`) is not an exception. An error
that ends a thread other than `Start` stops the program in the same way, in that
thread; once the client continues, only that thread ends, as in a run without a
debugger.

## Boundaries

- LSP and DAP are tools, not BN syntax, keywords, `HOST` capabilities, or
  standard modules.
- The language server analyzes source supplied by the client; it must not
  execute it.
- The debug adapter controls the native interpreter only. Compiler and
  Jupyter debugging are unavailable until each has executable provider
  evidence.
- Requests and produced data are bounded. A malformed request yields a
  protocol error and must not terminate the service.
- Unknown optional methods or events receive the protocol-defined
  unsupported response; they do not expand the 0.3 surface.
- LSP positions use UTF-16 code units as negotiated by LSP 3.18. Internal BN
  byte spans are converted only at the protocol boundary.
- Definition lookup may load an explicitly imported sibling module from a
  `file://` URI when it is not open in the client. The module name is restricted
  to identifier characters and the file is capped at 8 MiB; network and
  workspace discovery are not performed by the native service.
- Network transports, collaborative editing, remote debugging, language
  plugins, and a formatter are outside 0.3.

## Interactive sessions

`bnr` and `bni eval --session` run a program one turn at a time. A turn is
an `IMPORT`, a constant, a declaration (`FUNCTION`, `CLASS`, `STRUCT`,
`INTERFACE`), statements, or one standalone expression. A session is a tool,
not BN syntax: each turn is checked by the same frontend as a program.

- **Carried bindings** (BDFL decision, 2026-11-27). A top-level `LET` of a
  turn stays in scope for the later turns, with its type and its value. The
  session supplies it to the next turn already initialized, outside the
  program text, so a type that a `LET` must initialize (an alternative such
  as `T OR Error`, a `CLASS`, an `INTERFACE`, a `POINTER`, a `FUNCTION` value)
  carries over like any other. A binding local to a block or a loop of a turn
  does not carry over.
- **Redefinition** (BDFL decision, 2026-11-27). A turn may define again a
  name an earlier turn defined: a variable, a constant or a declaration. The
  newest definition replaces the earlier one for the turns that follow, and a
  value bound to a replaced variable is released. Within one turn a repeated
  name is `DUPLICATE_NAME`, as in a program.
  A carried variable whose type names a declaration that a later turn
  replaces (a `STRUCT` defined again while a variable holds a value of it)
  is released and leaves the session, with a notice that names it (BDFL
  decision, 2026-11-27).
  A turn that defines a `CLASS` again is refused with
  `SESSION_REDEFINITION_IN_USE` while a carried value reaches an object of
  that class or of a class that extends it, directly or through another: a
  variable or a `STATIC` field that holds the object itself, through an
  `INTERFACE`, in a field, in a vector element, in an alternative or in the
  allocation a `POINTER` points to. The diagnostic names the class and the variable or field; the
  session stays as it was, and the class can be defined again once no
  carried value reaches one of its objects (the variable defined again or
  released). An object keeps the methods and fields of the class that made
  it (BDFL decision, 2026-11-27).
- **Request lines.** `bni eval --session` reads one JSON request per line.
  A line is at most six times the source-file ceiling (8 MiB) plus 64 KiB,
  enough for the largest source with every byte escaped. A longer line is
  not buffered past that bound: the server answers it with one protocol
  error (`CONFIG_INVALID`) and ends the session with exit status 2.
- **BNR source input** (BDFL decision, 2026-12-07). A pending turn accepts
  at most 8 MiB of UTF-8 source, counting one LF for each submitted line.
  In a terminal, BNR checks each submission from the line editor before
  adding it to the turn or classifying it. On a pipe, BNR reads each
  physical line with bounded storage and
  discards the remainder of an oversized line through the next LF or EOF.
  An oversized line, a line that would make the turn too large, or a piped
  line with invalid UTF-8 yields one error (`BNR_SOURCE_LIMIT` or
  `BNR_INPUT_ENCODING`) and discards the pending turn.
  The next line starts a new turn with previously committed definitions
  and bindings. A read failure that prevents identifying the next line,
  or EOF with an incomplete turn, yields `BNR_INPUT_READ` or
  `BNR_INCOMPLETE_TURN` respectively and exit status 2.
  In piped mode a recovered error still gives exit status 2 at EOF.
  An explicit `:quit` exits successfully.
- **`INPUT` in a session** (BDFL decision, 2026-12-05). `bnr` reads
  `INPUT()` from its terminal. In `bni eval --session` the process's standard
  input carries the requests, so a turn's `INPUT()` asks the client: the
  server writes the line `{"event": "input_request"}` and reads the next
  request line. `{"action": "input", "text": "<line>"}` gives `INPUT()` that
  text. `{"action": "input"}` without `text`, the end of input, or a text
  that holds a line ending gives `EOF`; any other request gives `EOF` too and
  is answered with a protocol error, not run. Each `INPUT()` asks again until
  one gets `EOF`; the later `INPUT()` calls of that turn get `EOF` without
  asking, as a program's do once its input ends. The turn's own answer
  follows once the turn ends.
- **`EPRINT` in a session** (BDFL decision, 2026-12-05). The text a turn's
  `EPRINT` writes is in the answer's `"stderr"` field, in program order, as
  `PRINT` fills `"stdout"`; `bnr` writes it to its standard error.
  Each of `"stdout"` and `"stderr"` keeps at most the turn's last 256 KiB,
  oldest lines dropped first; when bytes were dropped, the field begins with
  one line that says how many (BDFL decision, 2026-12-06).
- **`HOST.Args` and `HOST.Env` in a session** (BDFL decision, 2026-12-06).
  A turn's top-level statements count as the body of `FUNCTION Start`, so
  they may read `HOST.Args` and `HOST.Env.Get` / `Has`; a `FUNCTION` the
  session defines may not (`HOST_START_SCOPE`).
- **Standalone expressions.** An expression turn is checked as an expression:
  a semantic error reports its own diagnostic (`NAME_NOT_FOUND`,
  `TYPE_MISMATCH`, ...), never a syntax error from another reading of the
  turn.

## Consistency requirements

The services must report the same source spans and diagnostics as `bni check`
for complete, unchanged source. A breakpoint maps to an executable statement
span; non-executable locations are rejected explicitly. Paused-variable
inspection must not invoke user code: it evaluates only the expressions of
[Expressions in the debugger](#expressions-in-the-debugger).

The implementation may use approved LSP types and framing crates. DAP 0.3
uses the shared JSON/framing layer and implements only the mandatory messages
above; it does not depend on an alpha DAP framework. No dependency is added
before the WBS decision record states its version, features, license, and
security review.

The wire contracts are the published
[Language Server Protocol 3.18 specification](https://microsoft.github.io/language-server-protocol/specifications/lsp/3.18/specification/)
and [Debug Adapter Protocol specification](https://microsoft.github.io/debug-adapter-protocol/specification).

## Verification

Conformance tests use local stdio clients. They cover malformed framing,
incremental document replacement, diagnostics, navigation, completion,
breakpoint mapping, stepping, scope visibility, termination, and source-span
parity with `bni check`. VS Code integration tests exercise the same services.
