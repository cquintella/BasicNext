# Basic Next grammar fixtures

These are source-level conformance fixtures for the active grammar,
`language/0.7/0.7.ebnf`. They are intentionally framework-free: `bni check`
must accept every file under `valid/` and reject every file under `invalid/`
with a source-spanned lexical, syntactic, or semantic diagnostic as noted below.

`invalid/codes.tsv` holds the first diagnostic of every file under `invalid/`.
`tests/gate_grammar.rs` checks them, and that the files under `valid/` use every
production of the grammar except those it lists with a reason.

| Fixture | Required result | Main coverage |
| --- | --- | --- |
| `valid/all-constructs.bn` | Accept | Module order, declarations, fixed-width integer types, IEEE special floating literals, `NEW`, calls, assignments, every block, `END` pairs, expressions and casts. |
| `valid/comments-and-blanks.bn` | Accept | Blank lines, line comments, non-nesting block comments and the newline within one. |
| `valid/final-newline-optional.bn` | Accept with its final line ending removed | Synthetic `NEWLINE` before EOF. |
| `valid/cast-precedence.bn` | Accept | Postfix numeric and `BOOLEAN` casts, member access, indexing, calls, exponentiation and unary minus. |
| `valid/type-tests-and-stop.bn` | Accept | Primitive alternative type test and program termination with `STOP`. |
| `valid/start-exit-code.bn` | Accept | `Start` returning an operating-system exit code. |
| `valid/multidimensional-vectors.bn` | Accept | Literal-dimension multidimensional vector type, nested literal, and chained indexing. |
| `valid/function-values-and-control-flow.bn` | Accept | Function value type, call through a binding, signed `STEP`, `CONTINUE FOR`, and bare `RETURN` from `VOID`. |
| `valid/for-variable-sibling-loops.bn` | Accept and run | A counted `FOR` (with and without `AS`) and a `FOR EACH` own their variable: sibling loops reuse the name, and a `LET` of that name after `END FOR` is not a duplicate. Sibling `FOR`, `FOR EACH` and `REPEAT` bodies may declare the same name. |
| `valid/integer-widening-conversion.bn` | Accept | `INT16 AS INT32` is a permitted integral widening conversion. |
| `valid/integer-narrowing-conversion.bn` | Accept | An explicit `INT32 AS INT16` conversion is valid; its range is checked at runtime. |
| `valid/host-capabilities.bn` | Accept | `HOST.Args` command-line arguments, `HOST.Clock`, and pure UTC timestamp conversions. |
| `valid/host-clock-without-import.bn` | Accept | A `HOST` capability reached without `IMPORT`. |
| `valid/function-types-everywhere.bn` | Accept and run | `FUNCTION` types as parameters, locals and alternatives, and in an `IS` test. |
| `valid/open-vector-places.bn` | Accept and run | `T[]` as a parameter, with more dimensions, and in an `IS` test. |
| `valid/operators-and-suffixes.bn` | Accept and run | Operators, compound assignments, integer types, `EPRINT`, destructuring and suffix chains that no other file uses. |
| `valid/exported-constants.bn` | Accept | Module `EXPORT CONST` with inferred scalar types (`PI`, `EULER`, `STRING`, `BOOLEAN`) and explicit `AS FLOAT` / `AS UINT32`. |
| `valid/integer-literal-float-binding.bn` | Accept and run | 0.6.2 C2: decimal, hexadecimal, binary and negative integer literals initialize `FLOAT` / `FLOAT32` bindings. |
| `valid/negative-local-constants.bn` | Accept and run | 0.6.2 C1: inferred local `CONST` from `-1`, `-2.5`, `-0xFF`. |
| `valid/literal-into-numeric-alternative.bn` | Accept and run | A numeric literal in an alternative type takes its default type, else the only alternative of its class. |
| `valid/bracket-literal-into-alternative.bn` | Accept and run | A vector or `STRUCT` literal in an alternative type takes the alternative it is, else the only one that accepts it. |
| `valid/build-float-compare-nan.bn` | Accept and run | IEEE 754 comparisons with `NAN` at run time on both backends (`<>` is `TRUE`). |
| `valid/build-print-general-alternatives.bn` | Accept and run | `PRINT` of a general alternative (`INTEGER OR STRING OR BOOLEAN [OR NULL]`) repeated in one function and through a parameter; the native lowering uses a fresh value id per extracted member. |
| `valid/alternative-widening.bn` | Accept and run | An alternative widens to one that contains all its members (`LET`, argument, return, field, reassignment); `IS` keeps answering for the alternative held. |
| `valid/error-from-fallible-call.bn` | Accept and run | An `Error` received from a fallible call flows through `LET`, parameters and returns. |
| `valid/as-string.bn` | Accept and run | 0.6.2 C3: `AS STRING` on integer, float, and `BOOLEAN` values yields the `PRINT` text on both backends. |
| `valid/import-used-in-types.bn` | Accept, no warning | Imports used only in types (`NEW`, parameter and return types) are used: no `UNUSED_IMPORT`. |
| `valid/is-host-types.bn` | Accept and run | `IS` on `HOST.Net` types, through two import aliases, on both backends. |
| `valid/filesystem.bn` | Accept and run | `HOST.FileSystem` import, `FS.Open`, `FS.File.ReadLine`, `Close`, and `RELEASE`. |
| `valid/filesystem-import-only.bn` | Accept; `bni run --no-filesystem` rejects | Capability is required from the `IMPORT`, even if `Start` does not use `FS`. |
| `valid/bndata-import.bn` | Accept and run | Logical `BNData` resolution, `DataFrame` construction and lifecycle. |
| `valid/bndata-csv.bn` | Accept and run | CSV header parsing, string columns, row/column counts. |
| `valid/bndata-write-csv.bn` | Accept and run | CSV serialization through `Data.WriteCSV`. |
| `valid/bndata-variable-length.bn` | Accept and run | DataFrame vector parameters accept arbitrary fixed lengths. |
| `valid/local-vector-expression-dimension.bn` | Accept and run | Local `LET` bindings may allocate fixed vectors from declaration-time expressions. |
| `valid/bndata-select-negative.bn` | Accept and run | `Select` with a negative index returns `Error`, not `INDEX_OUT_OF_BOUNDS`. |
| `valid/bndata-empty-stats.bn` | Accept and run | Empty-frame `Slice` is `Error`; empty float `Mean` is `NAN`; empty `ZScore` is a 0-row frame. |
| `valid/error-return-narrow.bn` | Accept and run | `IF file IS Error THEN RETURN` narrows `file` to `FS.File`. |
| `valid/temporal-types.bn` | Accept | Built-in temporal value type declarations. |
| `valid/len-and-sizeof.bn` | Accept and run | `LEN` counts numeric values, strings, vectors, and pointer regions; `SIZEOF` reports portable byte sizes. |
| `valid/pointer-named-type.bn` | Accept | Declared named pointer elements in bindings, signatures, and `IS` tests. |
| `valid/pointer-void.bn` | Accept and run | C-style typed-pointer round trip through opaque `POINTER TO VOID`. |
| `valid/upcast-argument.bn` | Accept and run | Upcast to an ancestor class in arguments, `NEW` expressions, and returned values. |
| `valid/interface-inherited-method.bn` | Accept and run | Method dispatch for an interface implemented by an ancestor class. |
| `valid/interface-dispatch-many.bn` | Accept and run | A call through an interface reference reaches each implementing class, an inherited implementation and an override, with arguments and results. |
| `valid/is-interface-alternative.bn` | Accept and run | `IS` on an interface alternative holds for a class that implements it, directly or through an ancestor (a handler chain through `Handler OR NULL` fields). |
| `valid/interface-vector.bn` | Accept and run | A vector of an interface or a base class holds objects of classes that reach it, from a literal and from an element store. |
| `valid/absence-constants.bn` | Accept and run | `NULL`, `NA`, `EOF` `AS BOOLEAN` are `FALSE`; a method returns `EOF` as `STRING OR EOF`. |
| `valid/float32-special-constants.bn` | Accept and run | `NAN`, `INF` and `-INF` converted to `FLOAT32` build natively. |
| `valid/constant-past-int32.bn` | Accept and run | Constant integer expressions past `INT32` (negated minimum, product, sum) initialize an `INT64` binding. |
| `valid/vector-literal-declared-destination.bn` | Accept and run | A vector literal with a declared destination takes its element type: objects of classes that reach an interface or a base class in a `LET`, a field initializer, an argument, a `RETURN` value and an assignment; integer and float literals that fit a wider or narrower element. |
| `valid/vector-literal-declared-destination-rows.bn` | Accept and run (`bni` and `bnc`) | Each row of a two-dimensional vector literal takes the declared element type. |
| `valid/override-intermediate.bn` | Accept and run | Polymorphic dispatch executes the nearest override in a multilevel hierarchy. |
| `valid/region-void-roundtrip.bn` | Accept and run | Typed pointer region round-trip through `POINTER TO VOID` and back with length and elements preserved. |
| `valid/region-of-string.bn` | Accept and run | A region of `STRING`: write, alias after `RELEASE`, one element and `POINTER TO VOID`. |
| `valid/env-import.bn` | Accept and run | `HOST.Env` import and `Env.Has` usage. |
| `invalid/as-string-from-alternative.bn` | Reject (semantic) | `AS STRING` needs a narrowed value, not `INTEGER OR Error`. `STRING AS STRING` is the identity. |
| `invalid/env-without-import.bn` | Reject (semantic) | `HOST.Env` read outside the body of `Start` is `HOST_START_SCOPE` (0.7.1; no `IMPORT` is needed). |
| `invalid/class-vector-without-initializer.bn` | Reject (semantic) | A vector of a class has no default (`LET v AS Box[2]` needs `=`). |
| `invalid/len-on-boolean.bn` | Reject (semantic) | `LEN` does not accept `BOOLEAN`. |
| `invalid/len-on-single-pointer.bn` | Reject (semantic) | `LEN` accepts pointer regions, not a single-value pointer. |
| `invalid/sizeof-function-value.bn` | Reject (semantic) | `SIZEOF` does not accept a function value. |
| `valid/cls-and-beep.bn` | Accept | `HOST.Console.Cls()` and `HOST.Console.Beep()` methods. |
| `valid/console-print-at.bn` | Accept; run on a TTY | In-bounds 1-based positioned console output. |
| `valid/console-print-at-column-oob.bn` | Accept; runtime error on a TTY | Column one past `NumCols()` is out of bounds. |
| `valid/console-print-at-row-oob.bn` | Accept; runtime error on a TTY | Row one past `NumRows()` is out of bounds. |
| `invalid/cls-without-operand.bn` | Reject (syntax) | `CLS` is an ordinary identifier in 0.2, not a statement; a bare name is not a call. |
| `invalid/beep-on-integer.bn` | Reject (semantic) | `BEEP` is an ordinary identifier; there is no `BEEP` statement. |
| `invalid/withdrawn-console-statements.bn` | Reject (semantic) | `CLS(HOST.Console)` / `BEEP(HOST.Console)` are not 0.2 statements. |
| `invalid/filesystem-unknown-mode.bn` | Reject (semantic) | `FS.Open` rejects literal modes outside `READ`, `WRITE`, `APPEND`. |
| `invalid/filesystem-seek.bn` | Reject (semantic) | File seeking is outside the 0.2 surface. |
| `invalid/filesystem-directory-api.bn` | Reject (semantic) | Listing a directory is outside the 0.6.12 surface. |
| `invalid/import-after-declaration.bn` | Reject (syntax) | Import ordering. |
| `invalid/import-after-constant.bn` | Reject (syntax) | An `IMPORT` cannot follow a module `EXPORT CONST`. |
| `valid/private-module-constant.bn` | Accept | A module-level `CONST` without `EXPORT` is private to the module. |
| `invalid/module-constant-expression.bn` | Reject (syntax) | `-1 + 2` is an expression, not a `constant-literal`. |
| `invalid/module-constant-out-of-range.bn` | Reject (semantic) | Inferred `INT32` constant `0x80000000` is out of range. |
| `invalid/module-constant-negative-unsigned.bn` | Reject (semantic) | `AS UINT32 = -1` is out of range. |
| `invalid/float-binding-inexact-integer.bn` | Reject (semantic) | `16777217` is not exact in `FLOAT32`. |
| `invalid/inexact-integer-literal-float.bn` | Reject (semantic) | `9007199254740993` (`2^53 + 1`) does not take the type of a `FLOAT` operand. |
| `invalid/gcd-uint64-argument.bn` | Reject (semantic) | A `UINT64` argument to `BNMath.Gcd` may not fit `INT64`. |
| `invalid/literal-ambiguous-numeric-alternative.bn` | Reject (semantic) | A literal in `INT8 OR INT16` has no default-type or single same-class alternative. |
| `invalid/bracket-literal-ambiguous-alternative.bn` | Reject (semantic) | `INT16[2] OR INT64[2] = [1, 2]`: both accept the literal and it is neither. |
| `invalid/vector-literal-unrelated-element.bn` | Reject (semantic) | A vector literal element not assignable to the declared element type is `TYPE_MISMATCH` naming that element. |
| `invalid/alternative-duplicate-member.bn` | Reject (semantic) | `INTEGER OR INT32` repeats a member after alias resolution. |
| `invalid/async-parameter-user-class-named-queue.bn` | Reject (semantic) | A user class named `Queue` is not a dispatch handle, so it is not a valid `ASYNC` parameter: the module decides, not the name. |
| `invalid/alternative-narrowing-without-is.bn` | Reject (semantic) | `INT32 OR NULL OR Error` stored as `INT32 OR NULL` without an `IS` test. |
| `valid/is-binding-field.bn` | Accept and run | `field IS T AS name` names the value in `THEN`, on the right of `AND`, and after a branch that returns. |
| `valid/is-binding-while.bn` | Accept and run | `WHILE field IS T AS name` walks a list. |
| `invalid/is-binding-assignment.bn` | Reject (semantic) | The name of a tested value is constant. |
| `invalid/is-binding-narrows-nothing.bn` | Reject (semantic) | A test alone in a `LET` narrows nothing, so no code can use its name. |
| `invalid/is-binding-null-test.bn` | Reject (syntax) | `IS NULL` takes no name: only the test of a type does. |
| `invalid/is-binding-out-of-scope.bn` | Reject (semantic) | The name ends with the branch the test narrows. |
| `invalid/is-binding-repeated-name.bn` | Reject (semantic) | The name repeats a local in scope. |
| `valid/is-not.bn` | Accept and run | `x IS NOT T` tests and narrows as `NOT (x IS T)`; naming uses `NOT (x IS T AS name)`. |
| `invalid/not-is.bn` | Reject (syntax) | `x NOT IS T`: the two words are `IS NOT`. |
| `valid/field-first-value.bn` | Accept and run | The `CONSTRUCTOR` gives a field without a default its first value on every path. |
| `invalid/field-first-value-missing.bn` | Reject (semantic) | `FIELD_NOT_INITIALIZED`: a path leaves the field without a value. |
| `invalid/field-first-value-read.bn` | Reject (semantic) | `FIELD_NOT_INITIALIZED`: the field is read before its first value. |
| `invalid/error-without-initializer.bn` | Reject (semantic) | An `Error` binding has no default value. |
| `invalid/parameter-assignment.bn` | Reject (semantic) | A parameter is constant (Swift ARC model): no assignment. |
| `invalid/parameter-increment.bn` | Reject (semantic) | `++` assigns, so it cannot target a parameter. |
| `invalid/release-field.bn` | Reject (semantic) | `RELEASE` takes a local or a parameter; a field lets go with `= NULL`. |
| `invalid/release-static.bn` | Reject (semantic) | `RELEASE` takes a local or a parameter; a `STATIC` lets go with `= NULL`. |
| `valid/release-local-and-parameter.bn` | Accept and run | `RELEASE` of locals of any type, and of a parameter (ends the callee binding only). |
| `invalid/error-field-without-initializer.bn` | Reject (semantic) | An `Error` field has no default value. |
| `invalid/error-vector-without-initializer.bn` | Reject (semantic) | A vector of `Error` has no default value. |
| `invalid/float-binding-integer-variable.bn` | Reject (semantic) | Only literals convert; an `INTEGER` binding needs `AS FLOAT`. |
| `invalid/import-host-bare.bn` | Reject (syntax) | `HOST` import requires a dotted capability name. |
| `invalid/mismatched-end.bn` | Reject (syntax) | Exact `END <KEYWORD>` matching. |
| `invalid/untyped-let.bn` | Reject (syntax) | Mandatory `AS` on a binding. |
| `invalid/invalid-lvalue.bn` | Reject (syntax) | Assignment target cannot be an expression. |
| `invalid/cross-type-equality.bn` | Reject (semantic) | Equality does not coerce `STRING` to `BOOLEAN`. |
| `invalid/for-variable-shadows-enclosing.bn` | Reject (semantic) | A `FOR` nested in a `FOR` of the same variable is `DUPLICATE_NAME`. |
| `invalid/for-variable-redeclares-local.bn` | Reject (semantic) | A `FOR` variable named like a local of an enclosing block is `DUPLICATE_NAME`. |
| `invalid/for-each-variable-shadows-parameter.bn` | Reject (semantic) | A `FOR EACH` variable named like a parameter is `DUPLICATE_NAME`. |
| `invalid/for-body-binding-after-end-for.bn` | Reject (semantic) | A `LET` in a counted `FOR` body is not visible after `END FOR` (`NAME_NOT_FOUND`). |
| `invalid/for-each-body-binding-after-end-for.bn` | Reject (semantic) | A `LET` in a `FOR EACH` body is not visible after `END FOR` (`NAME_NOT_FOUND`). |
| `invalid/repeat-body-binding-after-end-repeat.bn` | Reject (semantic) | A `LET` in a `REPEAT` body is not visible after `END REPEAT` (`NAME_NOT_FOUND`). |
| `invalid/invalid-stop-code.bn` | Reject (semantic) | `STOP` requires an `INTEGER` exit code from `0` through `255`. |
| `invalid/out-of-range-exit-code.bn` | Reject (semantic) | `Start` exit codes are limited to `0` through `255`. |
| `invalid/bare-stop.bn` | Reject (syntax) | `STOP` always requires an exit-code expression. |
| `invalid/bare-continue.bn` | Reject (syntax) | `CONTINUE` always names a loop kind. |
| `invalid/continue-outside-loop.bn` | Reject (semantic) | `CONTINUE FOR` requires an enclosing `FOR`. |
| `invalid/zero-for-step.bn` | Reject (semantic) | A literal `STEP 0` is invalid. |
| `invalid/void-return-value.bn` | Reject (semantic) | A `VOID` function cannot return a value. |
| `invalid/nonvoid-bare-return.bn` | Reject (semantic) | A value-producing function cannot use bare `RETURN`. |
| `invalid/uninitialized-pointer.bn` | Reject (semantic) | A non-defaultable `LET` type requires an initializer. |
| `valid/static-field-type-default.bn` | Accept and run | Defaultable `STATIC` fields omit `=` and use the `LET` type default. |
| `invalid/static-pointer-uninitialized.bn` | Reject (semantic) | A `STATIC POINTER` field still requires an initializer. |
| `invalid/pointer-unknown-named-type.bn` | Reject (semantic) | A named pointer element must resolve to a declared or imported type. |
| `invalid/pointer-void-index.bn` | Reject (semantic) | An opaque pointer must convert to a typed pointer before indexing. |
| `invalid/new-void.bn` | Reject (syntax) | `POINTER TO VOID` is opaque; `NEW VOID` is not an allocation form. |
| `invalid/new-boolean-region.bn` | Reject (syntax) | A region holds a numeric type or `STRING`. |
| `invalid/void-vector.bn` | Reject (syntax) | `VOID` cannot be a vector element. |
| `invalid/signature-vector-expression-dimension.bn` | Reject (syntax) | Signature vector dimensions remain literal-only. |
| `invalid/ragged-vector-literal.bn` | Reject (semantic) | A nested vector literal must match every declared dimension. |
| `invalid/local-vector-negative-dimension.bn` | Reject (semantic) | Local vector dimensions must be non-negative at declaration time. |
| `invalid/removed-host-memory.bn` | Reject (semantic) | `HOST.Memory` is deferred and is not a 0.1 capability. |
| `invalid/host-capability-lowercase.bn` | Reject (syntax) | Capability names after `HOST.` must start with a capital letter. |
| `invalid/bad-input-call.bn` | Reject (syntax) | `INPUT` accepts no arguments. |
| `invalid/malformed-number.bn` | Reject (lexical) | Unsupported float form. |
| `invalid/caret-exponentiation.bn` | Reject (lexical) | `^` is not an exponentiation operator in 0.1. |
| `invalid/malformed-binary.bn` | Reject (lexical) | A binary literal cannot contain a digit other than `0` or `1`. |
| `invalid/malformed-hexadecimal.bn` | Reject (lexical) | A hexadecimal literal requires hexadecimal digits. |
| `invalid/bad-escape.bn` | Reject (lexical) | Only `\"`, `\\`, `\n`, `\t`, and `\r` string escapes exist. |
| `invalid/unterminated-string.bn` | Reject (lexical) | String opening delimiter span. |
| `invalid/unterminated-comment.bn` | Reject (lexical) | Block-comment opening span. |
| `invalid/nested-comment.bn` | Reject (syntax) | Block comments do not nest. |

`valid/final-newline-optional.bn` is stored with a normal final newline for
repository portability. The conformance runner must also feed the same bytes
without its final `LF` and expect acceptance.

The existing files in `examples/` are also normative parse examples. In
particular, `examples/rpn-calculator.bn` exercises method calls, alternative
types, vectors, `NEW`, and nested `ELSE IF`.
