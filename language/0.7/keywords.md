# Basic Next 0.7 Keyword Registry

This registry is normative together with [`0.7.ebnf`](0.7.ebnf) and
[`0.7.md`](0.7.md). It inherits the 0.4 reserved-word set
except as amended below.

## 0.5.0 changes (ARC)

| Change | Detail |
|---|---|
| **Removed** | `DELETE` — purged from language DNA (not class-only deprecation). |
| **Added** | `WEAK` — weak class-type qualifier: `AS WEAK ClassName` (typically with `OR NULL`); dead weak reads as `NULL`. |
| **Added** | `RELEASE` — optional advanced: early end of a binding (primary, fixed vector, struct, or class object); class = drop one strong; use-after-release is an error; not element-remove on fixed vectors. |
| **Retained** | `ASYNC`, `AWAIT` — `ASYNC(Fn, …)` submits a task and modifies no declaration (`ASYNC FUNCTION` removed; BDFL decision, 2026-12-31); typed `AWAIT` yields `T OR Error` when the ticket comes from `FUNCTION … AS T` or `… AS T OR Error` (semantics in 0.7.md). |
| **Retained** | `NEW`, `DESTRUCTOR` — allocation and destructor bodies remain; lifetime is ARC, not manual dispose. |

`ASYNC` and `AWAIT` remain exact-uppercase reserved words. `BNDispatch` remains an
explicitly imported external module. `PARALLEL` and `SYSTEM` were removed from
the reserved-word list in 0.7.8 (BDFL decision, 2026-12-29) and are ordinary
identifiers.
Weak class types use the reserved word `WEAK` in `AS WEAK ClassName` forms.

HOST resource teardown uses capability methods (`Close`, `*_close`), which are
**identifiers on host types**, not the removed `DELETE` keyword.

<!-- reserved-words:start -->
```text
AND
AS
ASYNC
AWAIT
BOOLEAN
BYTE
CLASS
CONST
CONSTRUCTOR
CONTINUE
DATE
DESTRUCTOR
DIV
EACH
ELSE
END
EOF
EPRINT
EXIT
EXPORT
EXTENDS
FALSE
FLOAT
FLOAT32
FLOAT64
FOR
FUNCTION
HOST
IF
IMPLEMENTS
IMPORT
IN
INPUT
INT16
INT32
INT64
INT8
INTEGER
INTERFACE
IS
LEN
LET
NA
NEW
NOT
NULL
OR
OVERRIDE
POINTER
PRINT
PRIVATE
PROTECTED
PUBLIC
RELEASE
REPEAT
RETURN
SELF
SHL
SHR
SIZEOF
STATIC
STEP
STOP
STRING
STRUCT
SUPER
THEN
TIME
TIMESTAMP
TIMEZONE
TO
TRUE
UINT16
UINT32
UINT64
UNTIL
VOID
WEAK
WHILE
XOR
```
<!-- reserved-words:end -->

<!-- special-float-literals:start -->
```text
INF
NAN
```
<!-- special-float-literals:end -->

The language declares the names below itself: its built-in functions and the
types that are visible without an import. They are identifiers, not reserved
words, and no program may declare them again
([0.7.md](0.7.md), "Scopes and bindings"; BDFL decision, 2027-01-01).

<!-- language-names:start -->
```text
ASC
CHAR
Date
Error
Float
RequireLive
STR
TYPEOF
Task
Time
TimeZone
Timestamp
VAL
```
<!-- language-names:end -->

## 0.5.1 changes

0.5.1 adds **no reserved word**. `HOST.Exec` is a capability reached through
`IMPORT HOST.Exec AS <alias>`; `Exec`, `Run`, `Result`, `ReturnCode`, `Stdout`
and `Stderr` are identifiers on host types, not keywords.

## 0.5.2 changes

Surface shipped in 0.5.2. Since
2026-09-19 the lexer registry is generated from **this** file and
`0.7.ebnf` (`crates/bn_frontend/build.rs`), so `PROTECTED` and `OVERRIDE` are
reserved words in the shipped lexer from that build on; `PROTECTED` semantics
ship with O3, `OVERRIDE` semantics with O2.

| Change | Detail |
|---|---|
| **Added (O3)** | `PROTECTED` — third `visibility`: same class and `EXTENDS` subclasses only. |
| **Added (O2)** | `OVERRIDE` — required marker on a method that overrides an inherited instance method. |
| **Operators (S1)** | `++` / `--` — postfix statement tokens in 0.5.2, sugar for `+= 1` / `-= 1`. Tokens, not reserved words. (Expanded in 0.6.0 S1' to prefix and postfix expressions and statements.) |
| **No keyword** | I1 qualified import, O4 factories. O1 downcast is deferred (its surface, `AS` vs `TRYCAST`, is decided with it). |

## 0.7.0 changes

0.7.0 adds **no reserved word**: the line opened with the words of 0.6 (BDFL decision, 2026-11-30).

## 0.7.1 changes

| Change | Detail |
|---|---|
| **Added** | `EPRINT` — statement `EPRINT [ expression-list ]`: the `PRINT` rendering written to standard error (BDFL decision, 2026-12-05; [0.7.md, Console methods](0.7.md#console-methods), [console.md](console.md)). A program that used `EPRINT` as a name is refused; `Eprint` stays an identifier. |
| **No keyword** | `HOST.<capability>` without `IMPORT` and the `Start`-only `HOST.Args` / `HOST.Env` reads add no reserved word. |

## 0.6.0 changes

0.6.0 adds **no reserved word**. The toolchain surface splits into `bni` (interpreter) and `bnc` (native compiler) replacing `bn`. S1' expands `++` / `--` operators from statement-only sugar to prefix and postfix expressions (`++x`, `--x`, `x++`, `x--`) and statements.

## 0.6.5 changes

0.6.5 adds **no reserved word**. `HOST.Env` is a capability reached through
`IMPORT HOST.Env AS <alias>`; `Env`, `Get`, `Has` are identifiers on host types,
not keywords.

## 0.7.8 changes

| Change | Detail |
|---|---|
| **Removed** | `PARALLEL`, `SYSTEM` — removed from the reserved-word list (BDFL decision, 2026-12-29); both are ordinary identifiers. |

### Reserved words and letter case (BDFL decision, 2027-01-01)

A keyword is written in uppercase: `FOR`, `IF`, `WHILE`. Only that spelling is
the keyword in a grammar production.

No declaration takes a reserved word as its name, in uppercase or in lowercase:
`LET let AS INTEGER = 10` and a function named `FOR` are both `DUPLICATE_NAME`.
The same holds for `NAN` and `INF`. A spelling that mixes the two cases is an
ordinary identifier, unless it is one of the names that the language declares
(the last list above): `New`, `Release`, `String` and `Len` are valid names,
`Date` and `Time` are not.

Where the word begins another construct, the line is read as that construct and
the error is a syntax error: a `STRUCT` field named `IF`, a method named
`CONSTRUCTOR`.

This replaces the rule of 2026-10-28, which left the lowercase spellings free.

Toolchain note: root `build.rs` reads this registry and
`language/0.7/0.7.ebnf`. ARC/migration notes live in this tree
(`arc-conformance.md`, `memory-migration.md`).
