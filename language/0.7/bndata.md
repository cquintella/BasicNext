# BNData standard library 0.2

## Status

Accepted 0.2 standard-library contract. Nothing here is 0.1. The
implementation sprint follows `HOST.FileSystem`.

## Access

`BNData` is not a prelude. Every use requires an import:

```basic
IMPORT BNData AS Data
IMPORT HOST.FileSystem AS FS
```

Its logical name is `BNData`. The standard-library source location is
`modules/bn/BNData.bn`; programs continue to use `IMPORT BNData AS Data`,
not a filesystem path. The namespace is not a language keyword and adds no
grammar production.

Variable-size `TYPE[]` is not part of 0.2. `Data.DataFrame` is a class that
owns its columns. It does not return borrowed pointers, and it does not
spell `INTEGER[]`.

## CSV

UTF-8 text. `separator` is a `STRING` of `LEN` 1; it must not be `"` or a
line ending. Fields may be quoted with `"`; an embedded quote is `""`.
`ReadCSV` yields **string columns only**. Numeric conversion is
`ConvertToInteger` / `ConvertToFloat` on that frame.

```basic
LET file AS FS.File OR Error = FS.Open("vendas.csv", FS.READ)
IF file IS Error THEN
    RETURN
END IF
LET tabela AS Data.DataFrame OR Error = Data.ReadCSV(file, TRUE, ";")
LET closed AS VOID OR Error = file.Close()
```

| Function | Meaning |
| --- | --- |
| `Data.ReadCSV(file AS FS.File, hasHeader AS BOOLEAN, separator AS STRING) AS Data.DataFrame OR Error` | Read remaining text of `file` as rows. `hasHeader TRUE` takes the first row as column names. |
| `Data.WriteCSV(file AS FS.File, table AS Data.DataFrame, writeHeader AS BOOLEAN, separator AS STRING) AS VOID OR Error` | Write `table`. |

`ReadCSV` stores every field as `STRING`. Empty fields are the empty
string, not `NA`. A ragged row (wrong field count) or an unterminated
quoted field returns `Error`. `WriteCSV` writes the whole table in one host write and returns `Error` if
that write fails; it does not report success after a partial write.
Statistics methods require an integer or float column; they return `Error`
on a string column. After `ReadCSV`, convert:

```basic
LET conv AS VOID OR Error = tabela.ConvertToFloat("preco")
LET media AS FLOAT OR Error = tabela.Mean("preco")
```

## DataFrame

```basic
LET df AS Data.DataFrame = NEW Data.DataFrame()
LET nomes AS STRING[3] = ["Ana", "Carlos", "João"]
LET idades AS INTEGER[3] = [28, 35, 42]
df.AddStringColumn("Nome", nomes)
df.AddIntegerColumn("Idade", idades)
```

`NEW Data.DataFrame()` creates an empty frame. A `DataFrame` instance,
including those returned by `ReadCSV`, `Select`, and `Slice`, is an ARC value
(0.5.0): it is released when its last strong binding leaves scope or is
`RELEASE`d. There is no `DELETE`. A user class must not
`EXTENDS Data.DataFrame`.

`Add*Column` appends a fixed-size vector. The parameter accepts every
declared length of that element type (`INTEGER[1]`, `INTEGER[2]`, …). That
is the 0.2 library vector-parameter rule, not a user type `INTEGER[n]`.
Every column must have the same length; a mismatch returns `Error`. The
first column sets `RowCount`. Duplicate column names return `Error`,
including duplicate CSV headers and a `Select` that repeats a column
index.

| Method | Meaning |
| --- | --- |
| `AddIntegerColumn(name AS STRING, values)` | `values` is any fixed-size `INTEGER` vector. Append an integer column. |
| `AddFloatColumn(name AS STRING, values)` | Any fixed-size `FLOAT` vector. |
| `AddStringColumn(name AS STRING, values)` | Any fixed-size `STRING` vector. |
| `AddBooleanColumn(name AS STRING, values)` | Any fixed-size `BOOLEAN` vector. |
| `RowCount() AS INTEGER` | Number of rows. |
| `ColumnCount() AS INTEGER` | Number of columns. |
| `ColumnName(index AS INTEGER) AS STRING OR Error` | Name at a 0-based column index. |
| `SetLabel(oldLabel AS STRING, newLabel AS STRING) AS VOID OR Error` | Rename one column in place. |
| `Transpose() AS DataFrame OR Error` | Return a string-valued transposition. |
| `AppendRows(other AS DataFrame) AS DataFrame OR Error` | Return a new frame with the rows of both frames; labels, order, and non-empty column types must match. |
| `AppendColumns(other AS DataFrame) AS DataFrame OR Error` | Return a new frame with the columns of both frames; row counts must match and labels must remain unique. |
| `Join(other AS DataFrame, leftKey AS STRING, rightKey AS STRING) AS DataFrame OR Error` | Inner join. |
| `LeftJoin(other AS DataFrame, leftKey AS STRING, rightKey AS STRING) AS DataFrame OR Error` | Keep every row of the receiver. |
| `RightJoin(other AS DataFrame, leftKey AS STRING, rightKey AS STRING) AS DataFrame OR Error` | Keep every row of `other`. |
| `FullJoin(other AS DataFrame, leftKey AS STRING, rightKey AS STRING) AS DataFrame OR Error` | Keep all rows of both frames. |

Joins use exact column labels as keys and return a new frame. The receiver's
columns come first; the right key is omitted and its unmatched values are
placed in the receiver key column. Key cells equal to `NA` do not match. A
duplicated non-key label returns `Error`; use `SetLabel` before the join.
Unmatched non-key cells are `NA`.

Cell accessors use 0-based `row` and a column name. A missing name or row
out of range returns `Error`. A type mismatch (asking `GetInteger` of a
string column) returns `Error`. Empty / missing numeric cells are `NA`.

| Method | Meaning |
| --- | --- |
| `GetInteger(row AS INTEGER, name AS STRING) AS INTEGER OR NA OR Error` | Integer cell. |
| `GetFloat(row AS INTEGER, name AS STRING) AS FLOAT OR NA OR Error` | Float cell. |
| `GetString(row AS INTEGER, name AS STRING) AS STRING OR NA OR Error` | String cell. Empty string is a value, not `NA`. A missing cell (`NA` from a join) stays `NA`. |
| `GetBoolean(row AS INTEGER, name AS STRING) AS BOOLEAN OR NA OR Error` | Boolean cell. |

There is no `df[i, j]` syntax.

## Column conversion

These methods replace an existing **string** column in place. They do not
add a column and they do not change `RowCount`. After a successful
conversion, `GetInteger` / `GetFloat` and the statistics methods apply.

Conversion uses the core `VAL` rule per cell, then `AS INTEGER` or assignment to
`FLOAT` as in 0.1 (range-checked). Leading and trailing spaces are handled
as `VAL` specifies (leading spaces skipped; trailing non-numeric text
ignored). A cell whose `LEN` is 0 after skipping leading spaces becomes
`NA`, not `0`.

| Method | Meaning |
| --- | --- |
| `ConvertToInteger(name AS STRING) AS VOID OR Error` | Replace string column `name` with integer cells (`INTEGER OR NA`). |
| `ConvertToFloat(name AS STRING) AS VOID OR Error` | Replace string column `name` with float cells (`FLOAT OR NA`). |

A missing name, or a column that is not `STRING`, returns `Error`.
`AS INTEGER` overflow on a cell returns `Error` and leaves the frame
unchanged (no partial conversion).

## Statistics on a column

These instance methods use the same algorithms and `NAN` / `NA` rules as
`BNMath` descriptive statistics. The named column must be integer or float;
otherwise `Error`.

A cell that is `NA` (a missing datum) is left out of the statistic, as
pandas `skipna=True` does (BDFL decision, 2026-10-26): `Mean` of
`1.0`, `NA`, `3.0` is `2.0`. A column whose cells are all `NA` counts as
empty: `Mean`, `Median`, `Quartile*`, `Range`, `Stdev` and `Variance` are
`NAN`, `Mode` is `NA`, and `Min` / `Max` return the empty-column `Error`
(BDFL decision, 2026-10-26). `NAN` is a value, not a missing datum: a `NAN` cell propagates as in
`BNMath`, so a column with `NA` and `NAN` gives `NAN`.

| Method | Meaning |
| --- | --- |
| `Mean(name AS STRING) AS FLOAT OR Error` | Arithmetic mean. |
| `Median(name AS STRING) AS FLOAT OR Error` | Tukey / `BNMath.MEDIAN`. |
| `Quartile1(name AS STRING) AS FLOAT OR Error` | `BNMath.QUARTILE1`. |
| `Quartile3(name AS STRING) AS FLOAT OR Error` | `BNMath.QUARTILE3`. |
| `Mode(name AS STRING) AS FLOAT OR NA OR Error` | `BNMath.MODE`. |
| `Stdev(name AS STRING) AS FLOAT OR Error` | Sample `n−1`. |
| `Variance(name AS STRING) AS FLOAT OR Error` | Sample `n−1`. |
| `Range(name AS STRING) AS FLOAT OR Error` | `BNMath.RANGE`. |
| `Min(name AS STRING) AS FLOAT OR Error` | Minimum as `FLOAT`. |
| `Max(name AS STRING) AS FLOAT OR Error` | Maximum as `FLOAT`. |
| `ZScore(name AS STRING) AS Data.DataFrame OR Error` | New one-column `FLOAT` frame: `(x − mean) / Stdev` using sample `n−1`. `NA` cells stay `NA`. `NAN` in the column, `n<2`, or zero deviation yield `NAN` z-scores. Missing or non-numeric column → `Error`. |

## Missing values (0.6.10)

Decided (BDFL decision, 2026-10-26) (BDFL decision, 2026-10-27). A missing column name
is `Data.NOT_FOUND`, as everywhere in this module.

| Method | Meaning |
| --- | --- |
| `CountNA(name AS STRING) AS INTEGER OR Error` | The number of `NA` cells in column `name`, of any type. |
| `DropNA() AS Data.DataFrame OR Error` | A new frame with the same columns, without every row that has `NA` in any column; the row order is kept. The receiver is unchanged. |
| `FillNA(name AS STRING, value AS FLOAT) AS VOID OR Error` | Replace, in place, every `NA` cell of the numeric column `name` with `value`. |

`FillNA` keeps the column's type. A column whose other cells are `INTEGER`
receives `value` as an `INTEGER`: `value` must then be a whole number within
`INTEGER`, or the call is `Data.INVALID_ARGUMENT` and the column is
unchanged. A column with a `FLOAT` cell receives `value` as `FLOAT`, `NAN`
included. A `STRING` or `BOOLEAN` column is `Data.TYPE_MISMATCH`. A column
whose cells are all `NA` has no type yet and receives `value` as `FLOAT`.
(The error codes and the all-`NA` rule are derived from the module's error
table, 2026-10-27, to be confirmed by the BDFL.)

## Copy-out interop with `BNMath`

A caller that already allocated a region may copy a column into it. The
region is an ordinary `POINTER TO T[]` allocation under ARC (0.5); it is
freed when the caller's last strong pointer binding ends. `LEN` of `dest`
must equal
`RowCount()`; otherwise `Error`.

| Method | Meaning |
| --- | --- |
| `CopyIntegerColumn(name AS STRING, dest AS POINTER TO INTEGER[]) AS VOID OR Error` | Copy; `NA` cells are not valid for this copy and return `Error`. |
| `CopyFloatColumn(name AS STRING, dest AS POINTER TO FLOAT[]) AS VOID OR Error` | Copy; `NA` is not valid and returns `Error`. |
| `CopyStringColumn(name AS STRING, dest AS POINTER TO VOID)` | Not in 0.2. |

After a successful integer or float copy, `BNMath.MEAN(dest)` and the other
vector functions apply.

## Subsets

Both methods return a **new** `DataFrame`. They do not mutate the receiver.
There is no operator overloading.

| Method | Meaning |
| --- | --- |
| `Select(rows, columns) AS Data.DataFrame OR Error` | Discrete 0-based row and column indices. `rows` and `columns` are any fixed-size `INTEGER` vectors. |
| `Slice(startRow AS INTEGER, rowCount AS INTEGER, startCol AS INTEGER, colCount AS INTEGER) AS Data.DataFrame OR Error` | Contiguous block. |

Out-of-range indices return `Error`.

## Errors

Every function and method in `BNData` that returns `T OR Error` yields an
`Error` value on failure with `Code`, `Operation`, `Message`, and `Cause`.
`Code` is one of:

| Constant | Value | When |
| --- | ---: | --- |
| `Data.INVALID_ARGUMENT` | 1 | An invalid CSV separator; a negative slice bound; a destination of another length; column length mismatch; row counts differ; duplicate column name or label |
| `Data.NOT_FOUND` | 2 | A column name that does not exist |
| `Data.TYPE_MISMATCH` | 3 | A column of another type (or NA where none is allowed); a failed column conversion; column types differ |
| `Data.OUT_OF_RANGE` | 4 | A row or column index outside the frame |
| `Data.IO_FAILED` | 5 | Reading or writing the CSV file failed (the FS `Error` keeps its own code in `Cause`) |
| `Data.INVALID_FORMAT` | 6 | Ragged rows or unparsable CSV |
