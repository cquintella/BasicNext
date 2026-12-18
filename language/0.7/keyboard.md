# Basic Next Keyboard contract

`HOST.Keyboard` is the named non-blocking keyboard capability (BDFL decision,
2026-12-15). An optional `IMPORT HOST.Keyboard AS KB` alias has the same type
as `HOST.Keyboard`.

`INPUT()` remains the default blocking line-input statement and does not name
`HOST.Keyboard`. `HOST.Keyboard` is for interactive single-key polling and
real-time loops whose source code runs unchanged across terminal and graphical
hosts.

## Methods

```basic
IMPORT HOST.Keyboard AS KB

FUNCTION Start() AS VOID
    LET avail AS BOOLEAN OR Error = KB.KeyAvailable()
    IF avail IS BOOLEAN AND avail THEN
        LET key AS INTEGER OR Error = KB.PollKey()
        IF key IS INTEGER AND key = KB.KEY_UP THEN
            PRINT "UP"
        END IF
    END IF
END FUNCTION
```

| Method | Meaning |
| --- | --- |
| `KeyAvailable() AS BOOLEAN OR Error` | Return `TRUE` if at least one key is pending in the keyboard queue, `FALSE` otherwise. Never blocks and does not consume the key. |
| `PollKey() AS INTEGER OR Error` | Remove and return the next key code from the keyboard queue, or `0` (`KEY_NONE`) when the queue is empty. Never blocks; an empty queue returns `0`, never `Error`. |
| `IsDown(code AS INTEGER) AS BOOLEAN OR Error` | Return `TRUE` while key `code` is currently held down, `FALSE` otherwise. Never blocks. Returns `Error` (`UNSUPPORTED`) when the active host or terminal does not report key-release events. |
| `Flush() AS VOID OR Error` | Discard all pending unread keys from the keyboard queue. Never blocks. |

## Key codes

`PollKey()` returns an `INTEGER` (`INT32`), and `IsDown(code)` accepts the same
`INTEGER` codes. The host translates physical key events and terminal escape
sequences into these portable codes:

- **`0` (`KEY_NONE`)** is reserved to mean "no key". No real key ever produces `0`.
- **Printable ASCII (`32..126`)**: the ASCII code of the character (`A` = `65`,
  `a` = `97`, `W` = `87`, `w` = `119`, `0` = `48`, space = `32`). Uppercase and
  lowercase letters are distinct codes; the program decides whether to accept
  both.
- **Standard ASCII control keys**: `KEY_BACKSPACE` (`8`; both `0x08` and `0x7F`
  normalize to `8`), `KEY_TAB` (`9`), `KEY_ENTER` (`13`; both CR and LF
  normalize to `13`), `KEY_ESC` (`27`), `KEY_SPACE` (`32`).
- **Special keys (`1000+`)**:

| Constant | Value | Key |
| --- | --- | --- |
| `KEY_NONE` | `0` | No key pending |
| `KEY_BACKSPACE` | `8` | Backspace |
| `KEY_TAB` | `9` | Tab |
| `KEY_ENTER` | `13` | Enter / Return |
| `KEY_ESC` | `27` | Escape |
| `KEY_SPACE` | `32` | Space bar |
| `KEY_UP` | `1001` | Up arrow |
| `KEY_DOWN` | `1002` | Down arrow |
| `KEY_LEFT` | `1003` | Left arrow |
| `KEY_RIGHT` | `1004` | Right arrow |
| `KEY_HOME` | `1005` | Home |
| `KEY_END` | `1006` | End |
| `KEY_PAGE_UP` | `1007` | Page Up |
| `KEY_PAGE_DOWN` | `1008` | Page Down |
| `KEY_INSERT` | `1009` | Insert |
| `KEY_DELETE` | `1010` | Delete |
| `KEY_F1` | `1011` | Function key F1 |
| `KEY_F2` | `1012` | Function key F2 |
| `KEY_F3` | `1013` | Function key F3 |
| `KEY_F4` | `1014` | Function key F4 |
| `KEY_F5` | `1015` | Function key F5 |
| `KEY_F6` | `1016` | Function key F6 |
| `KEY_F7` | `1017` | Function key F7 |
| `KEY_F8` | `1018` | Function key F8 |
| `KEY_F9` | `1019` | Function key F9 |
| `KEY_F10` | `1020` | Function key F10 |
| `KEY_F11` | `1021` | Function key F11 |
| `KEY_F12` | `1022` | Function key F12 |
| `KEY_SHIFT` | `1031` | Shift modifier (for `IsDown`) |
| `KEY_CTRL` | `1032` | Control modifier (for `IsDown`) |
| `KEY_ALT` | `1033` | Alt / Option modifier (for `IsDown`) |
| `KEY_QUIT` | `1099` | Host window-close request |

## Queueing and terminal lifecycle

Unread keys remain in FIFO order until consumed by `PollKey()` or discarded by
`Flush()`. The queue has a fixed capacity of 1024 pending keys to guarantee
bounded memory under adversarial or unattended input; once full, excess unread
keys are dropped at the tail rather than allocating without bound.

What enters the queue is the same on every host (BDFL decision, 2026-12-17):

- **Modifier keys are never queued.** Pressing, repeating or releasing Shift,
  Ctrl or Alt alone never adds `KEY_SHIFT`, `KEY_CTRL` or `KEY_ALT` to the
  queue; those codes exist for `IsDown` only.
- **Chords with Ctrl or Alt are not queued.** A key pressed while Ctrl or Alt
  is held does not enter the queue, except the control keys `KEY_BACKSPACE`
  (`8`), `KEY_TAB` (`9`), `KEY_ENTER` (`13`) and `KEY_ESC` (`27`), which are
  queued as those codes however the terminal encodes them. On a terminal that
  sends `Alt+key` as `ESC` followed by the key, an `ESC` followed by a key
  within the escape disambiguation delay is that chord and is not queued; a
  lone `ESC` is `KEY_ESC`. Shift is not a chord: `Shift+a` is `A` (`65`).
- **Key releases are never queued**; they update `IsDown` only.

On a terminal host, the first call to `HOST.Keyboard` automatically places
standard input into non-canonical, no-echo (`cbreak`) mode while keeping
terminal signal generation (`ISIG`, so `Ctrl+C` interrupts the process as
usual). Before blocking line input (`INPUT()`), on normal exit, on runtime
stop, on termination signals (`SIGINT`, `SIGTERM`, `SIGHUP`, or Windows console
control events), or on REPL turn completion, the runtime automatically restores
the original terminal mode (and disables any enabled keyboard protocol
extension).

Job control leaves the terminal usable (BDFL decision, 2026-12-17). For each
of the following signals whose disposition was the default when the terminal
mode was changed, the runtime:

- on `SIGTSTP` (`Ctrl+Z`), restores the original terminal mode (and disables
  any enabled keyboard protocol extension) before the process stops;
- on `SIGCONT`, places standard input back into `cbreak` mode (and re-enables
  the extension) and discards input that arrived while the process was
  stopped;
- on `SIGQUIT` (`Ctrl+\`), restores the original terminal mode before the
  signal's default action.

A signal that already had a handler when the terminal mode changed keeps it.

## `IsDown` support on terminals

`IsDown(code)` queries live held-key state:

- A key is held from its press to the release of the same physical key.
  `IsDown` is `TRUE` for every code that key produced while held, so a
  modifier changing while it is held (Shift released before `1`) does not
  leave `!` held. A repeated press of a held key is not a new press. Shift,
  Ctrl and Alt are held while either the left or the right key is held.
- On Windows console hosts, `ReadConsoleInput` delivers native key-down and
  key-up events (`KEY_EVENT_RECORD.bKeyDown`), so `IsDown` tracks live state.
  The physical key is the scan code with the enhanced-key flag, which tells
  left and right modifiers apart. `AltGr` arrives as Right Alt preceded by a
  synthetic Left Ctrl: that Ctrl is not held, and the character `AltGr`
  composes is queued, as are characters composed with Ctrl and Alt held
  together, since a terminal delivers them unmodified. When the console loses
  focus every held key is released, since no key-up event follows (BDFL
  decision, 2026-12-17).
- On POSIX terminals, `IsDown` does not fabricate timed state: by default it
  returns `Error` with `Code = Keyboard.UNSUPPORTED`, because the terminal
  delivers no key-release events while it keeps signal generation (BDFL
  decision, 2026-12-17).
- The Kitty Keyboard Protocol, which reports key releases, is off by default
  on POSIX terminals (BDFL decision, 2026-12-17): with it the terminal no
  longer turns `Ctrl+C`, `Ctrl+Z` or `Ctrl+\` into signals. The user may opt in
  with the environment variable `BN_KEYBOARD_KITTY=1`. The runtime then asks
  the terminal (`CSI ? u` followed by a primary device attributes query) and
  enables progressive enhancement flags `15` (disambiguate escape codes,
  report event types, report alternate keys, and report all keys as escape
  codes) only when standard output is a TTY and the terminal answers that it
  supports the protocol; otherwise `IsDown` keeps returning `UNSUPPORTED`.
  While the protocol is enabled, `IsDown` tracks live held-key state,
  key-release events update `IsDown` without being queued for `PollKey()`,
  and `Ctrl+C` interrupts the process only at the next `HOST.Keyboard` call,
  which raises `SIGINT` after restoring the terminal mode. `Ctrl+Z` and `Ctrl+\` neither suspend nor quit the process and, being `Ctrl` chords, are not queued (BDFL decision, 2026-12-17). Any other value of
  `BN_KEYBOARD_KITTY`, or none, leaves the protocol off.

## Errors and diagnostics

If the host refuses `HOST.Keyboard` before `Start` (for example a sandbox or
headless host without the capability), the program stops with
`HOST_CAPABILITY_UNAVAILABLE`. When startup configuration denies keyboard
access (`host.keyboard.mode = "deny"` in `bnconfig.toml`), each
`HOST.Keyboard` operation returns `Error` with `Code = Keyboard.POLICY_DENIED`.
If `bnc` cannot emit a `HOST.Keyboard` operation for the target, compilation
fails with `TARGET_UNSUPPORTED_HOST`.

Runtime failures return an `Error` value ([error.md](error.md)) with one of the
portable positive `INTEGER` codes exported on `HOST.Keyboard`:

| Constant | Value | Meaning |
| --- | --- | --- |
| `NOT_A_TTY` | `1` | Standard input is not an interactive terminal (redirected to a file or pipe). |
| `UNSUPPORTED` | `2` | The operation is not supported by the active terminal or host (for example `IsDown` without key-release events). |
| `IO_ERROR` | `3` | An operating-system I/O failure occurred while configuring or polling keyboard input. |
| `POLICY_DENIED` | `4` | The active execution policy denies keyboard access. |
