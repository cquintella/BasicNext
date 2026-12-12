# Modules

Place project-owned Basic Next modules under this directory. Import paths are
logical names, not filesystem paths.

`bn/` contains the standard-library source modules still shipped by this
repository (`BNMath`, `BNData`, and other `BN*` modules). Every such module requires `IMPORT`.
Project code must not be placed there.

## BNString

`BNString` is distributed by `bnstd` as a source-only extras module:
`CLASS String` + `CLASS Tokenizer`
over the primary `STRING` (Carlos 2026-09-12). Import as `IMPORT BNString AS S`.
See `bnstd/language/0.7/bnstring.md` (in the bnstd repository).
Install it into the configured home's `share/bn/modules/bn` directory. It needs
no binding descriptor or native archive.

## Precompiled module objects

There is **no** `.bno` / compile-cache artifact format in the toolchain today.
**Intent for 0.5.x:** ship precompiled objects for `modules/bn/*` when the
pipeline exists. Until then, standard-library modules are **source `.bn` only**.
Do not invent an ad-hoc binary format in-tree.

