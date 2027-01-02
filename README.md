# Basic Next

<p align="center">
  <img src="logo.png" alt="Basic Next Logo" width="320" />
</p>

[![CI](https://github.com/cquintella/BasicNext/actions/workflows/ci.yml/badge.svg)](https://github.com/cquintella/BasicNext/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/cquintella/BasicNext)](https://github.com/cquintella/BasicNext/releases/latest)
[![License: MPL 2.0](https://img.shields.io/badge/License-MPL%202.0-brightgreen.svg)](LICENSE.md)
[![Website: basicnext.org](https://img.shields.io/badge/website-basicnext.org-blue)](http://basicnext.org)

An object-oriented, general-purpose programming language designed to reduce
cognitive load and turn ideas into clear, cross-platform software.

Official website: [http://basicnext.org](http://basicnext.org)

Basic Next combines BASIC-inspired readability, explicit types, and host
capabilities without prescribing a framework or architecture. Clear,
predictable code should help programmers sustain attention and enter a state
of flow while reading and writing software.

**Basic Next** (two words) is the language; **BasicNext** is the repository
and package identifier. It is not
[NextBASIC](https://wiki.specnext.dev/NextBASIC), the extended Sinclair BASIC
of the [ZX Spectrum Next](https://www.specnext.com/).

## Hello World

```basic
FUNCTION Start() AS VOID
    PRINT "Welcome to Basic Next"
    LET counter AS INTEGER = 0

    WHILE counter < 10
        PRINT "Basic Next", counter
        counter += 1
    END WHILE
END FUNCTION
```

- `FUNCTION Start()`: every program begins here. `Start` returns `VOID`,
  `INTEGER` or `VOID OR Error`; an `INTEGER` becomes the process exit status.
- `PRINT "Basic Next", counter`: prints its values separated by a space.
- `LET counter AS INTEGER = 0`: a variable states its type and starts with a
  value.
- `counter += 1`: integer arithmetic is checked; overflow stops the program
  with a diagnostic instead of wrapping.
- `END WHILE`, `END FUNCTION`: each block closes with a named `END`.

## Design goals

- Readability before abbreviation.
- Low cognitive load, flow by clarity, and explicit contracts.
- KISS: complexity must solve a concrete problem.
- Explicit types: every variable states its type; a constant may take it from
  its literal.
- Clean Code and Clean Architecture should be natural, never mandatory.
- Cross-platform software through `HOST` capabilities rather than vendor APIs.

[PHILOSOPHY.md](PHILOSOPHY.md) holds the mission, vision, and complete set of
design principles.

## Toolchain

Two executables share one frontend, one diagnostic format, and one exit-status
model:

- `bni` interprets and hosts the tools: `run` (with optional `--trace-events` and `--profile`), `eval`, `check`, `lex`, `lsp`
  (language server), and `dap` (debugger).
- `bnc` compiles to a native executable through LLVM:
  `bnc hello.bn` (or `bnc hello.bn -o hello`). `bnc -g` adds debug information
  (DWARF; a PDB on Windows). `bnc --dynamic-libraries` builds an executable
  that loads native provider shared objects at startup instead of linking
  static provider archives.

The default executable is portable (`--opt 2`, generic CPU). For an
executable optimized for the machine that builds it, run
`bnc --opt 3 --cpu native hello.bn`, or the wrapper that also strips the
symbols:

```sh
scripts/build-native.sh hello.bn          # Linux, macOS
.\scripts\build-native.ps1 hello.bn       # Windows
```

It runs on machines with the same CPU features; no option changes a
program's results (no fast-math).

A program needs no project file: `bni hello.bn` or `bnc hello.bn` is enough; `bnr`
opens the interactive REPL. The manuals are [`bni(1)`](man/bni.1),
[`bnc(1)`](man/bnc.1) and [`bnr(1)`](man/bnr.1).

One file, `bnconfig.toml`, configures the tools and the programs. It is read
only when `--config <file>` (`bni`, `bnc`) or `BN_HOST_CONFIG` selects it; no
directory is searched. Use it to set the module path, the `clang` command,
the warnings and the log, to restrict HOST capabilities, provide string
settings through `HOST.Config`, and configure authorized native provider roots
and separate C library directories with `[host.libraries]`
(`native_roots = [...]`, `ffi_paths = [...]`). Registry writes require
permission from the host.
[HOST runtime configuration](language/0.7/0.7.md#host-runtime-configuration)

## Installation

Download the installer, verify its SHA-256 checksum before running it, and then execute it. During bootstrap installation, the installer also verifies the SHA-256 hash of every downloaded release package (`bni`, `bnc`, `bnr`, and `libbn_rt.a` / `bn_rt.lib`) against the release's `SHA256SUMS`, prints the verification result for each package, and stops on any mismatch.

| Installer | SHA-256 |
| --- | --- |
| [`scripts/install.sh`](scripts/install.sh) | `346c9edd924d0c35f8b0304689550af12c076c58471cb96e43a47fd18430af0f` |
| [`scripts/install.ps1`](scripts/install.ps1) | `56ec800f851212417ca64a6b14b4d5c27300ae432bdbf72b39d18a6cf333716f` |

**Linux / macOS**

```shell
curl -fsSL -o install.sh https://raw.githubusercontent.com/cquintella/BasicNext/main/scripts/install.sh
echo "346c9edd924d0c35f8b0304689550af12c076c58471cb96e43a47fd18430af0f  install.sh" | shasum -a 256 -c -
bash install.sh
```

On Linux distributions without `shasum`, use `sha256sum -c -` instead:

```shell
echo "346c9edd924d0c35f8b0304689550af12c076c58471cb96e43a47fd18430af0f  install.sh" | sha256sum -c -
```

The script asks for a prefix (`$HOME/basicnext`, `/opt/basicnext`,
`/usr/local`, or another path), then downloads and verifies the latest
release's `bni`, `bnc`, `bnr`, and `libbn_rt.a` against `SHA256SUMS` (for an
older release without a `bnr` binary, such as 0.6.9, it builds the REPL from
that release's source when `cargo` is installed), plus the standard-library
modules, the diagnostics catalog, and the man pages. It uses `sudo` only when
the prefix is not writable, and builds from source with `cargo` when the
release has no binary for your platform. Skip the menu with `--prefix DIR`;
pin a release with `BN_VERSION=v0.7.6`. The install writes
`$HOME/.basicnext/uninstall.sh`.

The script also offers the standard libraries (BNMath, BNString, BNWeb and the
others), which have releases of their own: `--with-bnstd` installs them without
asking and `--without-bnstd` leaves them out. Their package is checked first
(SHA-256, list of files, and the version of Basic Next it needs); if a check
fails, or no release is available, the script says why and installs the
language only. On Windows the options are `-WithBnstd` and `-WithoutBnstd`.

**Windows (PowerShell)**

```powershell
Invoke-WebRequest -UseBasicParsing -Uri https://raw.githubusercontent.com/cquintella/BasicNext/main/scripts/install.ps1 -OutFile install.ps1
$expected = '56ec800f851212417ca64a6b14b4d5c27300ae432bdbf72b39d18a6cf333716f'
$actual = (Get-FileHash .\install.ps1 -Algorithm SHA256).Hash.ToLowerInvariant()
if ($actual -ne $expected) { throw "install.ps1 SHA-256 mismatch: $actual" }
powershell -ExecutionPolicy Bypass -File .\install.ps1
```

The script installs to `%LOCALAPPDATA%\Programs\BasicNext` without administrator
rights, or to `$env:BN_PREFIX`. It downloads the latest release's `bni.exe`,
`bnc.exe`, `bnr.exe`, and `bn_rt.lib` (verifying and reporting each package's
SHA-256 against `SHA256SUMS`; without a `bnr.exe` asset, as in 0.6.9, it builds
the REPL from source when `cargo` is installed), the standard-library modules,
and the diagnostics catalog, updates the user `PATH`, and writes
`%USERPROFILE%\.basicnext\uninstall.ps1`. Pin a release with
`$env:BN_VERSION = 'v0.7.6'`.

Or from a local repository checkout:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\install.ps1
```

`bnc` needs `clang` on `PATH` (CI tests LLVM 22); `bni` needs nothing else.

**Prebuilt binaries** for Linux, macOS, and Windows are on
[GitHub Releases](https://github.com/cquintella/BasicNext/releases/latest);
[`binaries/README.md`](binaries/README.md) lists the asset names and
checksums.

**From source** (Rust 1.98, pinned in `rust-toolchain.toml`):

```shell
cargo install --path crates/bni
cargo install --path crates/bnc
```

`cargo install` installs only the executables; use the install script to also
get the standard-library modules and man pages on disk.

## Examples

From a checkout, `cargo run -p bni -- run <file>` uses this tree's toolchain.

| Program | Focus |
| --- | --- |
| [`examples/hello.bn`](examples/hello.bn) | Minimal `Start` |
| [`examples/language-tour.bn`](examples/language-tour.bn) | Broad language surface |
| [`examples/conversions.bn`](examples/conversions.bn) | Every `AS` conversion |
| [`examples/str_val_len.bn`](examples/str_val_len.bn) | Core built-ins `STR`, `VAL`, and `LEN` |
| [`examples/bnmath_tour.bn`](examples/bnmath_tour.bn) | Core numeric, `VAL`/`STR`/`LEN`, vector, and temporal tour |
| [`examples/filesystem_tour.bn`](examples/filesystem_tour.bn) | `HOST.FileSystem` |
| [`examples/socket.bn`](examples/socket.bn) | `HOST.Net` |
| [`examples/host_config_registry.bn`](examples/host_config_registry.bn) | `HOST.Config` registry: read, write and read back each key, with [`host_config_registry.toml`](examples/host_config_registry.toml) (run on a copy) |
| [`examples/exec-demo.bn`](examples/exec-demo.bn) | `HOST.Exec` |
| [`examples/bnlog_tour.bn`](examples/bnlog_tour.bn) | `BNLog` console and file transports |
| [`examples/bnstring_tour.bn`](examples/bnstring_tour.bn) | `BNString` (`String`, `Tokenizer`, and strict `ToNumber`) |
| [`examples/bncrypto_tour.bn`](examples/bncrypto_tour.bn) | `BNCrypto` two-layer API, envelopes, signatures, passwords and post-quantum |
| [`examples/bndata_tour.bn`](examples/bndata_tour.bn) | `BNData` and CSV |
| [`examples/sqlite.bn`](examples/sqlite.bn) | `BNSqlite` database operations and transactions |
| [`examples/ffi.bn`](examples/ffi.bn) | `BNFfi` C foreign function calls |
| [`examples/parallel-examples.md`](examples/parallel-examples.md) | `BNDispatch`, including a parallel computation of pi |

## Release notes

### 0.7.6a

- **`HOST.Keyboard` corrections**: `PollKey()` never queues a modifier key or a Ctrl/Alt chord (except Backspace, Tab, Enter and Esc) on any host, and queues AltGr characters; Kitty keypad keys map to the portable codes; `IsDown` tracks each physical key (left and right modifiers on Windows, focus loss releases keys). The Kitty protocol is off by default and used with `BN_KEYBOARD_KITTY=1` only when the terminal answers the support query. Ctrl+Z restores the terminal before stopping and `fg` re-applies keyboard mode, discarding input typed while stopped; `SIGQUIT` and a termination signal received while stopped restore it too (`language/0.7/keyboard.md`).
- **Compiled host calls in constant stack space**: `HOST.Env.Get`, `HOST.Env.Has`, `HOST.NumProcs`, `HOST.Exec.Run`, `HOST.Console.ReadAt` and `HOST.Net` calls inside long loops no longer exhaust the stack of a `bnc` program.

### 0.7.6

- **`HOST.Keyboard` non-blocking input capability**: added `KeyAvailable() AS BOOLEAN OR Error`, `PollKey() AS INTEGER OR Error` (`0` when empty), `IsDown(code AS INTEGER) AS BOOLEAN OR Error`, and `Flush() AS VOID OR Error`, with 36 portable key and error constants (`KEY_NONE`, ASCII printable/control keys, navigation/function keys `1001..1022`, modifiers `KEY_SHIFT`/`KEY_CTRL`/`KEY_ALT`, `KEY_QUIT = 1099`, and `NOT_A_TTY`/`UNSUPPORTED`/`IO_ERROR`/`POLICY_DENIED`), bounded 1024-key queue, strict CSI/SS3/Kitty CSI-u and Win32 decoding, `host.keyboard.mode = "deny"` and sandbox policy integration, automatic `cbreak`/Kitty restoration on exit, `INPUT()`, REPL turns, and termination signals (`SIGINT`/`SIGTERM`/`SIGHUP`/Win32 console ctrl), and full `bni`/`bnc`/`bnr` parity (`language/0.7/keyboard.md`, `examples/keyboard_tour.bn`).

### 0.7.5

- **`HOST.Console` extensions and hardening**: added `HideCursor()`, `ShowCursor()`, `Flush()`, `ReadAt(column, row)` (in-memory shadow screen buffer), `NumColors()`, `SetForeground(color)`, `Cls(color)`, and 4-argument `PrintAt(column, row, text, color)` using 24-bit sRGB `UINT32` (`0x00RRGGBB`) colors with `OUT_OF_RANGE` validation above `0x00FFFFFF`, automatic 256/16/`NO_COLOR` quantization, bounded 64 KiB frame buffering, Win32 VT enablement, and automatic cursor/SGR restoration on exit, trap, and `bnr` REPL termination.
- **Core ABI 0 dynamic provider hardening**: added `AbiType::Region` marshalling preserving vector element types, load-time `DispatchPlan` validation in `bn_native_loader`, unified `binding 2` descriptor resolution onto `bn_frontend`, and 3-mode (`bni`, static `bnc`, `bnc --dynamic-libraries`) end-to-end ABI 0 parity verification.
- **Re-export lint and tooling**: `EXPORT IMPORT` no longer emits spurious `UNUSED_IMPORT` warnings when the re-exporting module has no local references to the alias; updated `logo.png` and console examples (`console_tour.bn`, `game_of_life.bn`, `language-tour.bn`).

### 0.7.4

- **Unified native error codes**: a native report code becomes `Error.Code` only when positive; absent, zero, or negative report codes normalize to fallback `1` identically across `bni`, static `bnc`, and `bnc --dynamic-libraries`, while preserving `Operation`, `Message`, and `Cause` and clearing stale thread-local reports before each call.
- **Generic ABI and linker boundaries**: core frontend, IR, LLVM emission, and static/dynamic archive verification resolve declared native providers and custom C symbols independently of `bn_*` prefixes (including Mach-O archives and objects) and diagnose invalid descriptors or missing providers cleanly.
- **Consolidated core rules and gates**: shared `HOST` operation names, diagnostic constructors, result-convention flag resolution, and duration statistics remove duplicated core logic, backed by full gate regression tests and a stricter catalog constant lexer.

### 0.7.2

- **Case conversion moved to `BNString`**: the core `TOLOWER` and `TOUPPER` built-ins are removed; use `BNString` `ToLower` and `ToUpper`.
- **Stricter `ASYNC` results**: an `ASYNC FUNCTION` returns `VOID`, `INTEGER`, `FLOAT`, `STRING` or `BOOLEAN`, optionally `OR Error` (`ASYNC_RETURN_TYPE`).
- **ARC, task and `HOST.Exec` corrections**: ownership validated to a fixed point, independent `STATIC` struct storage, bounded ARC counts, one terminal state per core task, and safer `Exec` child starts under signals and interrupts.
- **Native boundary**: one host table for `bni` and `bnc`, a panic boundary on every native entry, library host files that live until `file_close` and belong to the library that opened them, and at most 256 open library files per program.
- **Faster compiled code**: `STRUCT` and vector results are written into the caller's storage with one copy, and ARC retain and release are cheaper; a wrong result when two vector results of `FUNCTION`-value or overridden-method calls met in one expression is fixed.

### 0.7.1

- **Built-in `HOST`**: use `HOST.Capability` directly or give it an alias with `IMPORT`. Reads of `HOST.Args` and `HOST.Env` belong in `Start`. The language server completes capability names without an import.
- **Standard error**: `EPRINT` writes diagnostics to stderr and flushes earlier `PRINT` output first.
- **Debugger and sessions**: debugger output and runtime exceptions reach the editor, and interactive sessions accept `INPUT`.

- **Native library ABI and single host runtime**: generated `bn_abi.h` SDK header, verified Rust/C struct layout parity, host-table `STRING`, ARC handle, and policy-checked file services shared across `bni` and `bnc` so every provider calls one runtime under the effective execution policy.
- **Native members and `HOST.NativeHandle`**: bodyless functions, methods, and constructors declare native operations without new keywords; classes extending `HOST.NativeHandle` (`IMPORT HOST.NativeHandle` can give it an alias) represent ARC-managed opaque native handles whose provider destructor runs when the last strong reference ends.
- **Binding descriptor v2 and interface hashing**: companion `.binding` descriptors (`binding 2`, `abi 0`, `archive`, `uses`) are cross-checked against provider symbols and `bn_<lib>_library_info` (`abi_version` and 32-byte `bn-interface-3` SHA-256 hash) across Mach-O 64, ELF64, and COFF/PE32+.
- **Run-time shared-object loading (`bni run` and `bnc --dynamic-libraries`)**: authorized shared objects resolve before `Start` from the backend native home (`<prefix>/lib/<os>-<arch>/` or `<executable dir>/lib/<os>-<arch>/`) and `host.libraries.native_roots` in `bnconfig.toml`, with pre-load ownership, permission, symlink/reparse-point, ABI, and interface-hash verification (`LIBRARY_LOAD_REFUSED`, exit status 2 before any initializer runs).
- **Built-in `VAL` and `STR` conversions and `ALLOCATION_TOO_LARGE` stop**: core built-in `VAL(text AS STRING) AS FLOAT` (classic BASIC numeric prefix parsing, moved out of `BNMath`) and `STR(numeric) AS STRING` (canonical formatting identical to `AS STRING`) are available without imports across `bni`, `bnc`, and `bni lsp`; `ALLOCATION_TOO_LARGE` is registered in `bn_diag::library_stop` for native library allocation-limit stops; `install.sh` and `install.ps1` verify and report per-package SHA-256 checksums against `SHA256SUMS` (fail-closed on any mismatch) with script hashes published in this README.
- **Language version directive and toolchain hygiene**: `//use_version=X.Y.Z` warns consistently across `bni check`, `bni run`, `bnc`, and `bni lsp` (`LANGUAGE_VERSION`); the configuration file uses `module_path`; zero internal file-level dependency cycles across the workspace; ARC and `Error` record lifetime hardening.

### 0.6.14

- **`BNCrypto` two-layer API**: safe-default operations and explicit options (`X` and `XWith`) across OS-backed CSPRNG (`RandomBytes`, `RandomInt`, `RandomToken`, `RandomUuidV4`, `UuidV7`, `RandomPassword`), typed keys (`SecretKey`, `PrivateKey`, `PublicKey`, `KeyPair`), authenticated `BNC1` envelopes (`Encrypt`, `Decrypt`, `EncryptWith`, `DecryptWith`, `EncryptText`, `DecryptText`, `EncryptFile`, `DecryptFile`, `EncryptFileWithPassword`, `DecryptFileWithPassword`), streaming hash and MAC (`Hasher`, `MacStream`), Argon2id passwords and key derivation (`HashPassword`, `HashPasswordWith`, `VerifyPassword`, `NeedsRehash`, `DeriveKey`, `DeriveSubkey`, `Hkdf`), Ed25519/ECDSA-P256/X25519 keys with encrypted PKCS#8 PEM and OpenSSH-style `Fingerprint`, FIPS 203/204 post-quantum primitives `ML-KEM-768` and `ML-DSA-65`, and per-call `Crypto.Policy`.
- **Native handle lifetimes and generation-checked tables**: `BNCrypto`, `BNJson`, `BNData`, `BNSqlite`, `BNCompress`, `HOST.Exec` results, and `HOST.Net` sockets/addresses release deterministically at scope exit in compiled code and carry generation-checked handles.
- **Process trees, bounded DNS, and HTTPS trust roots**: `HOST.Exec` timeouts and signals terminate the full process tree (POSIX process groups, Windows Job Objects); `HOST.Net.Resolve` and `Reverse` run on a bounded pool; `BNWeb` HTTPS clients load the OS trust store plus at most one configured PEM (`BN_CA_FILE`, `bn-cacert.pem`, or `bn-ca.pem`).
- **Interactive REPL (`bnr`) and session server**: unified `InteractiveTurnCoordinator` with W1–W5 IR validation and transactional rollback on failed turns, path-optional CLI parsing, and live context-aware autocompletion delegated to the `bn_lsp` engine.
- **Diagnostics, DAP, and frontend checks**: mandatory field initializers on `STRUCT` and `CLASS` declarations without defaults, source-level variable names and single-stop line stepping in DAP, and workspace-wide Clippy safety lints plus `cargo deny` license and advisory gates.

### 0.6.12 (carries 0.6.11)

- **`HOST.FileSystem` directories**: `GetCurrentDirectory`, `SetCurrentDirectory`, `CreateDirectory`, `RemoveDirectory`, `IsDirectory`, private `OpenNew`, `Copy` and `Move`, with codes `IS_NOT_DIRECTORY` (10), `DIRECTORY_NOT_EMPTY` (11) and `ALREADY_EXISTS` (12). No symbolic link is followed, an existing entry is never changed, new entries are owner-only on Unix, and every path obeys the execution policy.
- **`BNCrypto.Key`** with operating-system random keys and nonces, wiped on release.
- **`BNCompress`**: DEFLATE, Gzip and ZIP archives, with `ZIP_SLIP` and size limits and the filesystem policy.
- **`BNMath`**: compensated `Sum`, `Product`, `Dot` and Student's t distribution.
- **Numeric literals**: out-of-range literals are `TYPE_MISMATCH` in every destination; an integer constant with no destination is `INT32`.
- **Native string memory**: `bnc` programs free every new `STRING` buffer (a concatenation, `AS STRING` of a number); before, each one leaked.
- Details: the 0.6.11 and 0.6.12 release notes (https://github.com/cquintella/BasicNext/releases).

### 0.6.10

- **Numerics & Descriptive Statistics (`BNMath`, `BNData`)**:
  - Stable, non-allocating vector reductions: compensated (Neumaier) `MEAN` and corrected two-pass `VARIANCE` and `STDEV` passing NIST StRD benchmarks (NumAcc1–4).
  - New statistical functions: R type 7 `BNMath.Quantile`, sample and population `Skewness` / `Kurtosis`, sample `Covariance` and Pearson `Correlation`, exact `Gcd` and `Lcm` on `INT64`.
  - Missing value operations in `BNData`: `DataFrame.CountNA`, `DropNA`, and `FillNA`.
- **Language & Type Semantics**:
  - Block scope strictly enforced for loop bodies (`FOR`, `FOR EACH`, `REPEAT`), ending lifetime at loop termination.
  - Swift-like alternative narrowing: variables narrow strictly via `IS`, with assignment properly resetting narrowed types.
  - Verified operator precedence for power (`-2 ** 2` is `-4`), compound assignment places evaluated exactly once (`t = t op b`), and strict non-coercion of inexact integer literals to float.

### 0.6.9

- **Interactive REPL (`bnr`) stabilization**: dedicated 64MB execution thread matching interpreter stack budget, resolving stack exhaustion on recursion; entry point encapsulation via `__session_entry` synthesis, eliminating recursion and symbol collision with user-defined `FUNCTION Start()`; variable persistence across REPL turns for ARC-managed types (`STRING`, `OBJECT`, `VECTOR`); clean transparent panic propagation on thread join (`resume_unwind`); line-by-line injection test suite passing all 16 canonical examples with full `bni` parity.
- **Statement-form `INPUT target` with silent `EOF` fallback**: direct support for pure `STRING` targets in `INPUT target` statements with silent `EOF` fallback to empty string `""` across both `bni` and native LLVM runtime (`bn_llvm` / `bn_rt` via `bn_input_str`), while keeping the expression form `INPUT()` strictly typed as `STRING OR EOF`.
- **Toolchain and Quality Gates**: full compliance with all 34 quality gates (`cargo test --test gates`), zero text literals in production code, catalog key integrity.

### 0.6.8

- **Runtime instrumentation and event tracing**: new event-driven layer (`bn_runtime_instrumentation`) embedded in `bn_interp` with zero overhead when inactive; `--trace-events <file>` streams execution history in structured NDJSON format.
- **Function execution profiler**: `--profile table|json` collects execution statistics (call counts, self-time, cumulative time) with high-precision metrics.
- **DAP modernization**: `bn_dap` decoupled from legacy hooks through `DebuggerConsumer`, preserving 100% protocol parity.
- **Modular standard libraries extraction**: domain libraries (`BNWeb`, `BNLog`, `BNSqlite`, `BNData`, `BNJson`, `BNDispatch`, `BNCrypto`, `BNString`, `BNMath`) relocated strictly into separate library crates, decoupling the core compiler and runtime.
- **Native Host parity**: closed gaps in `HOST.Random` and host execution policies across compiler and interpreter.

### 0.6.7

- **Standard C Foreign Function Interface (`BNFfi`)**: C foreign function calls through standard module `BNFfi` with exact cross-backend parity on `bni` and `bnc`, isolated `unsafe` in `bn_rt::ffi`, zero leak lifecycle, and 34 verified ABI symbols.

### 0.6.6

- **Consolidated test system**: 7 integration targets consolidated from 32 root binaries, full baseline migration ledger with zero test loss, Clean Code domain partitioning, and stale-binary guards.

### 0.6.5

- **Typed LLVM and one class model.** `bnc` lowers through a typed in-memory LLVM module. Classes, upcasts, and interface calls use one model on `bni` and `bnc`.
- **Shared domain cores.** `BNSqlite` and `BNJson` run from `bn_core_sqlite` and `bn_core_json` on both backends. `BNWeb` links only when the program imports it, and an HTTP client with a logger writes one access record per request.
- **`HOST.Env` and `bnc --cpu`.** Environment lookup is a host capability. `--cpu native` may use measured CPU kernels; the default artifact stays portable.
- **WebAssembly withdrawn.** `bnc` compiles native executables only.
- **Messages live in the catalog.** Diagnostics and runtime text are catalog entries. `Address.ToString` keeps its string, and `FOR EACH` over an owned vector no longer frees the vector at the loop edge.

### 0.6.4

- **Implicit interpreter execution**: running `bni <file.bn>` directly defaults to `bni run`, preserving program arguments after `--`.
- **One-line Windows PowerShell installation**: single-line installation via `irm https://raw.githubusercontent.com/cquintella/BasicNext/main/scripts/install.ps1 | iex` with automatic GitHub API rate-limit fallback and support for `$env:BN_PREFIX`.
- **BNSqlite library driver**: complete SQLite 3 client integration with support for `:memory:` and file databases, atomic transactions (`Begin`, `Commit`, `Rollback`), parameterized execution, and row mapping into `DataFrame`.
- **Concurrency & Mutex Poisoning Resilience**: asynchronous DNS resolver and connection registries in `bn_rt` recover gracefully from thread panics without crashing the main process or runtime shutdown.
- **Memory Safety & FFI Cast Validation**: eliminated negative integer casts in `sqlite3_column_count`, preventing potential OOM crashes.
- **RAII Resource Management**: intermediate LLVM IR (`.ll`) and object (`.o`) files are guaranteed to be cleaned up deterministically upon any early toolchain failure.
- **CLI Diagnostics Normalization**: fixed help messages in `bnc` and strengthened LLVM backend lowering against unexpected scalar and vector types.

## Documentation

- [Official Website](http://basicnext.org): releases, documentation, and news.
- [Language specification 0.7](language/0.7/0.7.md), with its
  [grammar](language/0.7/0.7.ebnf) and [keywords](language/0.7/keywords.md):
  the normative contract.
- [The Basic Next book](https://github.com/cquintella/basicnext-book): the
  tutorial.
- [Runtime ABI contract](language/0.7/value-memory-abi.md).
- [Module installation and discovery](modules/README.md).
- Edit `.bn` files with the [VS Code extension](https://github.com/cquintella/basicnext-vscode).
  Download the latest `.vsix` from that repository's releases and install it with
  `code --install-extension basicnext-*.vsix`.
  Also available: [Vim / Neovim plugin](https://github.com/cquintella/basicnext-vim)
  and [Jupyter kernel](https://github.com/cquintella/basicnext-jupyter).

## Contributing

Read [CONTRIBUTING.md](CONTRIBUTING.md). A language change starts as a
proposal and changes the specification, with examples, before the code.

## Authors & Credits

- **Carlos Quintella** ([@cquintella](https://github.com/cquintella)) — Creator and BDFL.

## License

[MPL 2.0](LICENSE.md).


The full `scripts/test-battery.sh` includes documentation tests by default;
`DOCTESTS=0` explicitly skips them. The cells of the conformance matrices run
one by one there and with `cargo test`, and four at a time with
`scripts/test.sh`. Set `BN_TEST_MATRIX_JOBS` to a positive integer to choose
the number, capped at the available CPU count. `JOBS` and `THREADS` control
test binaries and libtest threads in the battery separately. Fuzzing remains
an explicit, separate run as described in [`fuzz/README.md`](fuzz/README.md).
