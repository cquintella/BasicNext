# Basic Next Console contract

`PRINT`, `EPRINT` and `INPUT()` use the default portable console capability.
They do not require an import.

`HOST.Console` is the named console capability. New host capability names after
`HOST.` start with a capital letter. An optional `IMPORT HOST.Console AS CON`
alias has the same type as `HOST.Console`.

## 0.1 statements withdrawn in 0.2

`CLS(HOST.Console)` and `BEEP(HOST.Console)` are not 0.2 syntax. `CLS`,
`BEEP`, and `PRINTAT` are not reserved words in 0.2. The replacement is
methods on the console object.

## Stream macros

`PRINT` writes the text representations of zero or more expressions, separated
by one space, followed by one line ending. `PRINT` with no expression writes a
blank line. The `+` operator concatenates strings within one expression; it
does not add a separator. `INPUT()` takes no arguments, returns one `STRING`
without its line ending, and returns `EOF` after standard input ends; later
calls also return `EOF`.

`EPRINT` (0.7.1; BDFL decision, 2026-12-05) renders exactly as `PRINT`, zero
expressions included, and writes the text to standard error, unbuffered.
Before it writes, everything `PRINT` buffered on standard output is flushed,
so `PRINT` and `EPRINT` lines keep program order when both streams reach the
same terminal. Where each host sends it:

| Host | `EPRINT` text goes to |
|---|---|
| `bni run`, a `bnc` program | the process's standard error |
| `bnr` | its error output (standard error), apart from `PRINT` |
| `bni eval --session` | the turn answer's `"stderr"` field, in order; `PRINT` fills `"stdout"` |
| `bni dap` | an `output` event with category `stderr` ([ide-tooling.md](ide-tooling.md)) |
| Jupyter kernel | a `stderr` stream message |

A program that cannot print ends with an error (BDFL decision, 2026-12-25).
When the text of `PRINT` or `EPRINT` cannot be written, the program stops with
the runtime error `OUTPUT_ERROR` and a non-zero status, on every backend: the
reader of a pipe left, the disk is full, or the stream was already closed when
the program started. Output may be buffered, so the statement that stops is the
one that finds the failure, which may come after the one whose text was lost; a
failure found only when the program ends still gives the error and the non-zero
status. Text sent to a null device is written, not lost. A program that prints
nothing does not fail because a stream is closed.

`PRINT` renders booleans and special values as `TRUE`, `FALSE`, `NAN`, `INF`,
`-INF`, `NULL`, `NA`, and `EOF`. Strings have no quotes. Finite floats use the
shortest portable decimal representation that round-trips to their BN type.

## Methods (0.2)

```basic
IMPORT HOST.Console AS CON

CON.HideCursor()
CON.Cls(0x000080)
CON.SetForeground(0xFFD700)
CON.PrintAt(1, 1, "ready")
CON.PrintAt(1, 2, "accent", 0x00FF00)
CON.Flush()
LET cols AS INTEGER = CON.NumCols()
LET rows AS INTEGER = CON.NumRows()
LET colors AS INTEGER = CON.NumColors()
LET cell AS STRING = CON.ReadAt(1, 1)
CON.ShowCursor()
CON.Beep()
```

| Method | Meaning |
| --- | --- |
| `Cls() AS VOID` | Clear the display, reset any active colors, and home the cursor. ANSI erase + home. Available when piped. |
| `Cls(color AS UINT32) AS VOID` | Validate `color <= 0x00FFFFFF` (`OUT_OF_RANGE` otherwise), set the active background color, clear the display with that background, and home the cursor. Available when piped (BDFL decision, 2026-12-15). |
| `Beep() AS VOID` | ASCII BEL. Flushes any buffered console output first. Available when piped. |
| `HideCursor() AS VOID` | Hide the terminal cursor (ANSI `ESC[?25l`). Safe no-op when piped; restored automatically on program exit (BDFL decision, 2026-12-15). |
| `ShowCursor() AS VOID` | Show the terminal cursor (ANSI `ESC[?25h`). Safe no-op when piped (BDFL decision, 2026-12-15). |
| `Flush() AS VOID` | Flush buffered `HOST.Console` output to standard output at once so complete frames render without tearing (BDFL decision, 2026-12-15). |
| `SetForeground(color AS UINT32) AS VOID` | Validate `color <= 0x00FFFFFF` (`OUT_OF_RANGE` otherwise) and set the persistent foreground color (BDFL decision, 2026-12-15). |
| `PrintAt(column AS INTEGER, row AS INTEGER, text AS STRING) AS VOID` | Write `text` at 1-based `(column, row)` and update the shadow screen buffer. No newline. Cursor ends after the last character. ANSI CUP. |
| `PrintAt(column AS INTEGER, row AS INTEGER, text AS STRING, color AS UINT32) AS VOID` | Same as `PrintAt`, applying `color` (`<= 0x00FFFFFF`, else `OUT_OF_RANGE`) only for this call and restoring the active foreground afterward (BDFL decision, 2026-12-15). |
| `ReadAt(column AS INTEGER, row AS INTEGER) AS STRING` | Return the 1-character string at 1-based `(column, row)` from the process shadow buffer (`" "` if unwritten; resize preserves intersection). Raises `INDEX_OUT_OF_BOUNDS` outside the window and `HOST_CAPABILITY_UNAVAILABLE` if not a TTY (BDFL decision, 2026-12-15). |
| `NumCols() AS INTEGER` | Current window width in terminal cells. Not cached at `Start`. TTY required. |
| `NumRows() AS INTEGER` | Current window height in terminal cells. Not cached at `Start`. TTY required. |
| `NumColors() AS INTEGER` | Supported terminal color count (`0`, `16`, `256`, or `16777216`). TTY required (BDFL decision, 2026-12-15). |

`PrintAt` does not concatenate like `PRINT`. A coordinate outside the current
window, or a string that would extend past `NumCols` on that row, raises
`INDEX_OUT_OF_BOUNDS`. No wrap, no clip. Extent is `LEN(text)` terminal
cells: one Unicode scalar per cell. Combining marks and East Asian wide
glyphs are outside 0.2 (they still occupy one cell in this check).

`ReadAt(column, row)` uses the same 1-based coordinate check (`INDEX_OUT_OF_BOUNDS`
when `column < 1`, `row < 1`, `column > NumCols`, or `row > NumRows`).
Because POSIX terminals provide no portable read-back escape sequence, the
process maintains an in-memory shadow buffer updated by `PrintAt` and cleared
by `Cls` (BDFL decision, 2026-12-15).

Colors are 24-bit sRGB `UINT32` values encoded as `0x00RRGGBB`. Any value above
`0x00FFFFFF` raises `OUT_OF_RANGE`. When `NO_COLOR` is set and non-empty,
`NumColors()` returns `0` and color SGR sequences are suppressed. When
`NumColors()` is less than `16777216`, colors quantize automatically to
256-color (`ESC[38;5;Nm`) or 16-color ANSI SGR, or are omitted when `0`. On
normal exit or trap, the runtime flushes buffered console output and restores
cursor visibility and default terminal SGR attributes if modified (BDFL
decision, 2026-12-15).

Buffered `HOST.Console` output is bounded at 64 KiB (flushing automatically if
the buffer would exceed that limit) and is also flushed automatically before
`PRINT`, `EPRINT`, `INPUT()`, and `Beep()` so output order stays preserved.

String and vector indices are 0-based. `PrintAt` and `ReadAt` cells are 1-based. `(1, 1)`
is the top-left cell.

If `PrintAt`, `ReadAt`, `NumCols`, `NumRows`, or `NumColors` **runs** and stdout
is not a TTY, that call raises `HOST_CAPABILITY_UNAVAILABLE`. Piped `PRINT`,
`INPUT()`, `Cls`, `Beep`, `HideCursor`, `ShowCursor`, `Flush`, and `SetForeground`
still run.

The Jupyter 0.2 kernel is not a TTY: `PrintAt` / `ReadAt` / `NumCols` / `NumRows` /
`NumColors` are unavailable there. Stream I/O and `Cls` / `Beep` ANSI sequences go to the
cell output; `INPUT()` uses Jupyter stdin.

Reference implementation: CSI CUP for `PrintAt`, ANSI erase+home for `Cls`,
`ESC[?25l`/`ESC[?25h` for cursor visibility, SGR 24-bit/256/16 for colors,
`ioctl` or Win32 console buffer size for `NumCols`/`NumRows`. No ncurses
crate and no extra dependency.
