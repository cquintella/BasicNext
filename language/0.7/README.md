# Basic Next 0.7 language tree

**Authority for the 0.7.x line**, in order. Opened 2026-11-30 as a copy of the frozen 0.6 tree (`../0.6/`), which opened 2026-09-21. Toolchain surface: `bni` (interpreter) and `bnc` (native compiler) replacing `bn`. S1' introduces `++` / `--` as prefix and postfix expressions (§ [0.6.0 language additions](0.7.md#060-language-additions)).

## Core language authority

| File | Role |
| --- | --- |
| [`0.7.ebnf`](0.7.ebnf) | Normative grammar (ISO 14977-style EBNF) |
| [`0.7.md`](0.7.md) | Normative semantics — amended language specification incorporated inline |
| [`keywords.md`](keywords.md) | Reserved-word, special literal, and operator registry |

## Topical normative contracts and companion documents

| File | Scope |
| --- | --- |
| [`arc-conformance.md`](arc-conformance.md) | ARC / lifetime conformance checklist and test fixtures |
| [`console.md`](console.md) | Host capability: `HOST.Console` text I/O contract |
| [`error.md`](error.md) | Language error model, diagnostic codes, and fatal error contract |
| [`host-env.md`](host-env.md) | Host capability: `HOST.Env` environment capability contract |
| [`host-exec.md`](host-exec.md) | Host capability: `HOST.Exec` process execution contract |
| [`host-net.md`](host-net.md) | Host capability: `HOST.Net` socket capability contract |
| [`host.md`](host.md) | Host capability catalog, binding semantics, and provider rules |
| [`keyboard.md`](keyboard.md) | Host capability: `HOST.Keyboard` non-blocking keyboard input contract |
| [`ide-tooling.md`](ide-tooling.md) | LSP and DAP editor tooling protocol contracts |
| [`memory-migration.md`](memory-migration.md) | Memory model migration guide (legacy scopes to ARC) |
| [`temporal.md`](temporal.md) | Scalar types `DATE`, `TIME`, and `TIMESTAMP` operations |
| [`value-memory-abi.md`](value-memory-abi.md) | Native runtime ABI contract and symbol catalog |

For 0.7.x language changes, edit this tree; `../0.6/` is frozen.
