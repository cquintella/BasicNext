# BNMath standard library

## Status

Accepted standard-library contract for Basic Next 0.1, with the 0.2 surface
in [Conversion, constants, and statistics (0.2)](#conversion-constants-and-statistics-02).
The 0.1 interpreter implements the 0.1 surface. The 0.2 additions are
specified here and implemented in the 0.2 `BNMath` sprint.

## Access

`BNMath` is an external standard-library module under `modules/bn/BNMath.bn`.
Every use requires an import; the alias is used for member calls.

```basic
IMPORT BNMath AS Math
LET decay AS FLOAT = Math.EXP(-time / tau)
LET distance AS FLOAT = Math.HYPOT(dx, dy)
LET update AS FLOAT = Math.FMA(rate, delta, value)
```

`BNMath.*` is the canonical mathematics API. The former `Math.*` and
unqualified prelude spellings are not aliases in 0.1.

## Numeric model

Each floating function accepts `FLOAT32` or `FLOAT` arguments. A unary function
returns its argument type; mixed `FLOAT32`/`FLOAT` arguments use the ordinary
floating widening rule and return `FLOAT`. Integral arguments require an
explicit conversion to a floating type.

Floating results follow the Basic Next IEEE 754 model: `NAN`, signed zero,
`INF`, and `-INF` are values, not runtime errors. Except for `FMA`, an operation
is evaluated as its mathematical function and rounded once to the result type
using `roundTiesToEven`. `FMA` evaluates the exact product plus exact addend and
rounds only the final result. Implementations must not substitute `a * b + c`
for `BNMath.FMA(a, b, c)`.

All functions propagate `NAN` unless a function-specific rule below says
otherwise. A finite argument outside a real function's domain yields `NAN`;
overflow yields the appropriately signed infinity. `BNMath` does not expose IEEE
status flags or traps in 0.1.

## Integer and general numeric functions

| Function | Signature and result |
| --- | --- |
| `BNMath.ABS(value)` | Any numeric type; returns the same type. A signed integer minimum raises `NUMERIC_OVERFLOW`. |
| `BNMath.MIN(left, right)` | Two compatible numeric operands; uses normal numeric promotion and returns that promoted type. `NAN` propagates. |
| `BNMath.MAX(left, right)` | Two compatible numeric operands; uses normal numeric promotion and returns that promoted type. `NAN` propagates. |
| `BNMath.SIGN(value)` | Any numeric type; returns the same type with `-1`, `0`, or `1`. `NAN` returns `NAN`; either signed zero returns zero with its original sign. |

`BNMath.ABS(-INF)` returns `INF`. `BNMath.MIN` and `BNMath.MAX` compare infinities in
their ordinary numeric order.

## Rounding functions

| Function | Signature and result |
| --- | --- |
| `BNMath.FLOOR(value)` | `FLOAT32` or `FLOAT`; same type, rounded toward negative infinity. |
| `BNMath.CEIL(value)` | `FLOAT32` or `FLOAT`; same type, rounded toward positive infinity. |
| `BNMath.TRUNC(value)` | `FLOAT32` or `FLOAT`; same type, rounded toward zero. |
| `BNMath.ROUND(value, digits)` | `FLOAT32` or `FLOAT`, plus `INTEGER`; same float type, decimal rounding with ties to even. `digits` may be negative, zero, or positive. |

For these functions, `NAN` propagates, infinities are unchanged, and a zero
result preserves the input zero's sign where IEEE 754 defines one.

## Exponential, logarithmic, and power functions

| Function | Signature and result |
| --- | --- |
| `BNMath.EXP(value)` | `FLOAT32` or `FLOAT`; same type. |
| `BNMath.LOG(value)` | Natural logarithm; `FLOAT32` or `FLOAT`; same type. |
| `BNMath.LOG10(value)` | Base-10 logarithm; `FLOAT32` or `FLOAT`; same type. |
| `BNMath.LOG2(value)` | Base-2 logarithm; `FLOAT32` or `FLOAT`; same type. |
| `BNMath.POW(base, exponent)` | Two compatible floating operands; promoted floating type. |

`BNMath.EXP(-INF)` is positive zero and `BNMath.EXP(INF)` is `INF`. The logarithms
of positive zero are `-INF`; logarithms of a negative finite value or `-INF`
are `NAN`; logarithms of `INF` are `INF`. `BNMath.POW` returns `NAN` when the
real-valued power is undefined, including a negative finite base with a
non-integral exponent.

## Trigonometric functions

| Function | Signature and result |
| --- | --- |
| `BNMath.SIN(value)`, `BNMath.COS(value)`, `BNMath.TAN(value)` | `FLOAT32` or `FLOAT`; same type. Angles are radians. |
| `BNMath.ASIN(value)`, `BNMath.ACOS(value)`, `BNMath.ATAN(value)` | `FLOAT32` or `FLOAT`; same type. Angles are radians. |
| `BNMath.ATAN2(y, x)` | Two compatible floating operands; promoted floating type, in radians. |

`SIN`, `COS`, and `TAN` of either infinity return `NAN`. `ASIN` and `ACOS`
return `NAN` for finite arguments outside `[-1, 1]`; `ATAN` accepts every
floating value. `ATAN2` uses the signs of zero to select the correct quadrant.

### Mathematical constants (0.6.10)

| Member | Kind and result |
| --- | --- |
| `BNMath.Pi` | Attribute (`EXPORT CONST`), `FLOAT`: the IEEE 754 binary64 value nearest to π, `3.141592653589793`. |
| `BNMath.Euler` | Attribute (`EXPORT CONST`), `FLOAT`: the IEEE 754 binary64 value nearest to e, `2.718281828459045`. |

BDFL decisions, 2026-10-26: the constants are attributes in the object
style, named `Pi` and `Euler` (not `PI` or `E`). Each literal is the
shortest decimal that reads back as that binary64 value, so `bni` and `bnc`
hold the same bits on every platform.

### Integer divisors (0.6.10)

| Member | Kind and result |
| --- | --- |
| `BNMath.Gcd(a, b)` | Method, `(a AS INT64, b AS INT64) AS INT64`: the greatest common divisor, the largest integer that divides both, never negative. `Gcd(a, 0)` is `|a|` and `Gcd(0, 0)` is `0`. |
| `BNMath.Lcm(a, b)` | Method, `(a AS INT64, b AS INT64) AS INT64`: the least common multiple, the smallest non-negative integer that both divide, `|a| / Gcd(a, b) * |b|`. A zero argument gives `0`. |

Decided (BDFL decision, 2026-10-27). An argument may be of any
integer type whose values all fit `INT64` (every signed type, `BYTE`,
`UINT16`, `UINT32`); a `UINT64` argument is a `TYPE_MISMATCH`, as it may not
fit (write `AS INT64`). The result is computed exactly; a result outside
`INT64` stops the program with `NUMERIC_OVERFLOW`, naming the exact value:
`Gcd(MIN_INT64, 0)` is `2^63`, and `Lcm(2^62, 3)` is `3 · 2^62`. Both
backends give the same results and diagnostics.

### Angle conversions (0.6.10)

| Member | Kind and result |
| --- | --- |
| `BNMath.DegreeToRad(degrees)` | Method; `FLOAT32` or `FLOAT`, same type. Degrees to radians. |
| `BNMath.RadToDegree(radians)` | Method; `FLOAT32` or `FLOAT`, same type. Radians to degrees. |

BDFL decision, 2026-10-26: new `BNMath` members follow the language's
object style (an attribute and methods, as `df.Mean`), and the mathematics
is exact to the binary64 model. Each method is one multiplication by a fixed
ratio, so the result is the same on every backend and platform:
`DegreeToRad(x)` is `x * r`, where `r` is the binary64 value of
`BNMath.Pi / 180.0` (`0.017453292519943295`), and `RadToDegree(x)` is
`x * d`, where `d` is the binary64 value of `180.0 / BNMath.Pi`
(`57.29577951308232`). The product is computed in binary64 and rounded to
`FLOAT32` for a `FLOAT32` argument, as for the other functions here. `NAN`
propagates, infinities keep their sign, and a zero keeps its sign.
`DegreeToRad(180.0)` is `BNMath.Pi` and `RadToDegree(BNMath.Pi)` is `180.0`.


## Stable compound functions

| Function | Signature and result |
| --- | --- |
| `BNMath.SQRT(value)` | `FLOAT32` or `FLOAT`; same type. |
| `BNMath.HYPOT(x, y)` | Two compatible floating operands; promoted floating type. |
| `BNMath.FMA(a, b, c)` | Three compatible floating operands; promoted floating type. |

`BNMath.SQRT` returns `NAN` for negative finite input or `-INF`, `INF` for
`INF`, and preserves `-0.0`. `BNMath.HYPOT` computes `sqrt(x*x + y*y)` without
spurious intermediate overflow or underflow; its result is non-negative.
`BNMath.FMA` is the only fused multiply-add operation in 0.1.

## UTC timestamp conversions

`TIMESTAMP` is a signed count of milliseconds from the Unix epoch. These pure
functions do not read a clock:

| Function | Signature and result |
| --- | --- |
| `BNMath.TOHOUR(timestamp)` | `TIMESTAMP` to `INTEGER` from `0` through `23`, in UTC. |
| `BNMath.TOWEEKDAY(timestamp)` | `TIMESTAMP` to ISO 8601 `INTEGER`; Monday is `1` and Sunday is `7`, in UTC. |
| `BNMath.TODATE(timestamp)` | `TIMESTAMP` to UTC `DATE`. A timestamp outside the years 0001 through 9999 raises `FORMAT_OUT_OF_RANGE` (BDFL decision, 2026-11-20). |
| `BNMath.TOTIME(timestamp)` | `TIMESTAMP` to UTC `TIME`. A timestamp outside the years 0001 through 9999 raises `FORMAT_OUT_OF_RANGE` (BDFL decision, 2026-11-20). |
| `BNMath.TOTIMESTAMP(date, time)` | UTC `DATE` and `TIME` to `TIMESTAMP`. |

Negative timestamps use Euclidean day division, so instants before the Unix
epoch produce the corresponding UTC hour and weekday. The full parse, format,
and temporal-type contract is in [Temporal standard library 0.1](temporal.md).

## Conversion, constants, and statistics (0.2)

`Float.TryParse` is not part of Basic Next 0.2. Numeric text conversion moved
to the built-in global function `VAL(text AS STRING) AS FLOAT` (BDFL decision,
2026-12-07; see [`0.7.md`, Core `VAL` and `STR` built-ins](0.7.md#core-val-and-str-built-ins));
`BNMath` no longer exports `VAL`. Temporal `Date.Parse`, `Time.Parse`, and
`Timestamp.Parse` are unchanged.

`BNMath` still has no Portuguese aliases. Teaching maps `SEN→SIN` and so on;
they are not names in the namespace. Angles remain radians. Randomness is
`HOST.Random`, not `BNMath`.

`BNMath.MIN` and `BNMath.MAX` keep their two-argument scalar forms from 0.1
and gain a one-argument vector form below. That arity split is a documented
`BNMath` exception; it is not language overloading.

### `VAL` (moved to core)

`VAL` was moved out of `BNMath` into the core language built-ins (BDFL
decision, 2026-12-07). Its classic BASIC prefix-parsing semantics remain
identical:

```basic
LET x AS FLOAT = VAL("  12abc")    // 12.0
LET y AS INTEGER = VAL("3.9") AS INTEGER
```

- Leading spaces are skipped.
- The longest numeric prefix is converted; the rest of the string is
  ignored.
- The decimal separator is `.` only: `VAL("3.14")` is `3.14`, `VAL("3,14")`
  is `3.0` (prefix `"3"`). `VAL("12abc")` is `12.0`.
- `VAL("")` and a string with no digits after the skipped spaces are `0.0`.
- The function does not return `Error` and does not raise `PARSE_ERROR`.
- A binary (`0b`) or hexadecimal (`0x`) prefix is not recognized as a base;
  `VAL("0x10")` reads the leading `0`.
- An optional sign may appear after the skipped spaces: `VAL("-2.5")` is
  `-2.5`.
- Integer results use an explicit `AS INTEGER` (range-checked as in 0.1).
- The numeric prefix is an optional sign, then decimal digits, then an
  optional fractional part `.` plus digits. There is no exponent (`e`/`E`
  ends the prefix). `INF` and `NAN` are not recognized as values.

| Input | `VAL` |
| --- | --- |
| `"  12abc"` | `12.0` |
| `"3,14"` | `3.0` |
| `"1e10"` | `1.0` |
| `"INF"` | `0.0` |
| `"NAN"` | `0.0` |
| `"-"` | `0.0` |
| `"+2"` | `2.0` |
| `"0.0.1"` | `0.0` |
| `""` | `0.0` |

### Range constants

These are namespace members, not calls. They are accessible both directly on
the module namespace (`Math.MAX_INTEGER`) and through the exported `Limits`
class (`Math.Limits.MAX_INTEGER`); both spellings fold to the same compile-time
constants. Their types match the named BN type. Integer `MIN`/`MAX` are the
inclusive representable endpoints. Unsigned `MIN` is `0`. Floating `MAX` is the
largest finite value; floating `MIN` is the most-negative finite value;
`MIN_POSITIVE_*` is the smallest positive normal.

| Name | Type | Value |
| --- | --- | --- |
| `BNMath.MAX_INT8` / `BNMath.Limits.MAX_INT8` | `INT8` | `127` |
| `BNMath.MIN_INT8` / `BNMath.Limits.MIN_INT8` | `INT8` | `-128` |
| `BNMath.MAX_INT16` / `BNMath.Limits.MAX_INT16` | `INT16` | `32767` |
| `BNMath.MIN_INT16` / `BNMath.Limits.MIN_INT16` | `INT16` | `-32768` |
| `BNMath.MAX_INTEGER` / `BNMath.MAX_INT32` | `INTEGER` | `2147483647` |
| `BNMath.MIN_INTEGER` / `BNMath.MIN_INT32` | `INTEGER` | `-2147483648` |
| `BNMath.MAX_INT64` / `BNMath.MAX_TIMESTAMP` | `INT64` | `9223372036854775807` |
| `BNMath.MIN_INT64` / `BNMath.MIN_TIMESTAMP` | `INT64` | `-9223372036854775808` |
| `BNMath.MAX_BYTE` / `BNMath.Limits.MAX_BYTE` | `BYTE` | `255` |
| `BNMath.MIN_BYTE` / `BNMath.Limits.MIN_BYTE` | `BYTE` | `0` |
| `BNMath.MAX_UINT16` / `BNMath.Limits.MAX_UINT16` | `UINT16` | `65535` |
| `BNMath.MIN_UINT16` / `BNMath.Limits.MIN_UINT16` | `UINT16` | `0` |
| `BNMath.MAX_UINT32` / `BNMath.Limits.MAX_UINT32` | `UINT32` | `4294967295` |
| `BNMath.MIN_UINT32` / `BNMath.Limits.MIN_UINT32` | `UINT32` | `0` |
| `BNMath.MAX_UINT64` / `BNMath.Limits.MAX_UINT64` | `UINT64` | `18446744073709551615` |
| `BNMath.MIN_UINT64` / `BNMath.Limits.MIN_UINT64` | `UINT64` | `0` |
| `BNMath.MAX_FLOAT32` / `BNMath.Limits.MAX_FLOAT32` | `FLOAT32` | IEEE 754 binary32 largest finite |
| `BNMath.MIN_FLOAT32` / `BNMath.Limits.MIN_FLOAT32` | `FLOAT32` | IEEE 754 binary32 most-negative finite |
| `BNMath.MIN_POSITIVE_FLOAT32` / `BNMath.Limits.MIN_POSITIVE_FLOAT32` | `FLOAT32` | IEEE 754 binary32 smallest positive normal |
| `BNMath.MAX_FLOAT` / `BNMath.MAX_FLOAT64` | `FLOAT` | IEEE 754 binary64 largest finite |
| `BNMath.MIN_FLOAT` / `BNMath.MIN_FLOAT64` | `FLOAT` | IEEE 754 binary64 most-negative finite |
| `BNMath.MIN_POSITIVE_FLOAT` / `BNMath.MIN_POSITIVE_FLOAT64` | `FLOAT` | IEEE 754 binary64 smallest positive normal |

`MAX_INTEGER` and `MAX_INT32` are the same member with two spellings of the
same `INTEGER`/`INT32` alias pair; likewise `FLOAT`/`FLOAT64` and
`INT64`/`TIMESTAMP`. Whether accessed as `Math.<Name>` or `Math.Limits.<Name>`,
implementations fold them to the same constants and must not expose two distinct
storage locations.

### Descriptive statistics

The operand is a fixed-size numeric vector of any declared length (`FLOAT[3]`,
`INTEGER[10]`, … — library vector-parameter rule) or a numeric region
`POINTER TO T[]` or `POINTER TO T[n]`, where `T` is an integer or floating
type. Integers used in `MEAN`, `MEDIAN`, `QUARTILE1`, `QUARTILE3`, `STDEV`,
`VARIANCE`, and `MODE` are converted to `FLOAT` elementwise before the
reduction. There is no `Statistics` namespace and no `QUARTILE2` name: the
second quartile is `MEDIAN`.

A null pointer raises the 0.1 pointer diagnostic. The element count `n` is
`LEN(values)`, using the 0.2 rule that `LEN` on a region pointer is that
region's element count.

| Function | Meaning |
| --- | --- |
| `BNMath.MEAN(values)` | Arithmetic mean as `FLOAT`. |
| `BNMath.MEDIAN(values)` | 50th percentile as `FLOAT`. |
| `BNMath.QUARTILE1(values)` | First quartile as `FLOAT`. |
| `BNMath.QUARTILE3(values)` | Third quartile as `FLOAT`. |
| `BNMath.MODE(values)` | Unique most-frequent value as `FLOAT OR NA`. Tie or empty → `NA`. |
| `BNMath.STDEV(values)` | Sample standard deviation (`n−1`) as `FLOAT`. |
| `BNMath.VARIANCE(values)` | Sample variance (`n−1`) as `FLOAT`. |
| `BNMath.PVariance(values)` | Population variance (`n`) as `FLOAT` (0.6.10). |
| `BNMath.PStdev(values)` | Population standard deviation, the `SQRT` of `PVariance`, as `FLOAT` (0.6.10). |
| `BNMath.Skewness(values)` | Sample skewness G1 (type 2, Excel `SKEW`), as `FLOAT` (0.6.10). |
| `BNMath.Kurtosis(values)` | Sample excess kurtosis G2 (type 2, Excel `KURT`), as `FLOAT` (0.6.10). |
| `BNMath.PSkewness(values)`, `BNMath.PKurtosis(values)` | Population skewness g1 and excess kurtosis g2 (type 1), as `FLOAT` (0.6.10). |
| `BNMath.Quantile(values, p)` | The `p` quantile, R type 7 (linear interpolation), as `FLOAT` (0.6.10). |
| `BNMath.Covariance(x, y)` | Sample covariance (`n−1`) of two vectors of the same length, as `FLOAT` (0.6.10). |
| `BNMath.Correlation(x, y)` | Pearson correlation of two vectors of the same length, as `FLOAT` in `[−1, 1]` (0.6.10). |
| `BNMath.RANGE(values)` | `MAX(values) − MIN(values)` as `FLOAT`. |
| `BNMath.MIN(values)` / `BNMath.MAX(values)` | One argument: min/max of the vector, element type. Two arguments: existing scalar `MIN(a, b)`. |

`NAN` in the data propagates. Empty `MEAN` / `MEDIAN` / `QUARTILE*` /
`RANGE` → `NAN`. Empty one-argument `MIN`/`MAX` raises
`INDEX_OUT_OF_BOUNDS`, regardless of the numeric element type. `STDEV` /
`VARIANCE` with `n<2` → `NAN`. `PStdev` / `PVariance` with `n<1` → `NAN`;
with one value they are `0.0` (BDFL decision, 2026-10-27).

#### Order, summation and overflow (0.6.10)

Decided (BDFL decision, 2026-10-26). `MEAN`, `VARIANCE`, `STDEV` and
`RANGE` read the values in index order and neither sort nor copy
them. Only `MEDIAN`, `QUARTILE1`, `QUARTILE3` and `MODE` sort a copy.

- `MEAN` resolves the non-finite values first: any `NAN` gives `NAN`; `INF`
  and `-INF` together give `NAN`; otherwise an `INF` gives `INF` and a
  `-INF` gives `-INF`. With finite values, `MEAN` is the compensated
  (Neumaier) sum in index order, divided by `n`. A sum that overflows gives
  `INF` or `-INF`, with the sign of the overflow: `MEAN([MAX_FLOAT,
  MAX_FLOAT])` is `INF`. The result therefore follows the index order:
  `[MAX_FLOAT, MAX_FLOAT, -MAX_FLOAT]` overflows and gives `INF`, while
  `[-MAX_FLOAT, MAX_FLOAT, MAX_FLOAT]` gives `MAX_FLOAT / 3`. The
  compensation recovers what a plain sum loses: `MEAN([1e16, 1, -1e16, 1])`
  is `0.5`.
- `VARIANCE` uses the corrected two-pass algorithm (Chan, Golub and
  LeVeque; BDFL decision, 2026-10-26): with `m` the `MEAN` of the
  values and `d = x − m` for each value in index order, the variance is
  `(Σd² − (Σd)² / n) / (n − 1)`, both sums compensated as `MEAN`'s.
  `STDEV` is the `SQRT` of `VARIANCE`. An infinite value gives `NAN`. With
  finite values, as for `MEAN`, a sum that overflows gives `INF` (BDFL
  decision, 2026-10-26): `VARIANCE([MAX_FLOAT, -MAX_FLOAT])` is `INF`, and
  so are `VARIANCE([MAX_FLOAT, MAX_FLOAT])`, whose mean overflows, and
  `VARIANCE([1e154, -1e154, 1e154, -1e154])`, whose squares overflow,
  although their true variances (`0` and about `1.33e308`) are finite.
- `PVariance` and `PStdev` are the same algorithm with `n` in place of
  `n − 1`, and the same rules for infinite values and overflow.
- `RANGE` is the maximum minus the minimum, both taken in one pass.

Only `+`, `−`, `×`, `÷` and `SQRT` are used, each correctly rounded, with no
fused multiply-add, so the four reductions give the same bits on every
platform and on both backends.

Quartile algorithm (Tukey hinges): sort a copy into non-decreasing order.
`MEDIAN` is the middle element when `n` is odd, or the mean of the two
central elements when `n` is even (that mean is `FLOAT`). `QUARTILE1` is
the median of the lower half; `QUARTILE3` is the median of the upper half.
When `n` is odd the overall median element is excluded from both halves.

`Quantile(values, p)` is R's type 7 (`quantile(x, p, type = 7)`, R 4.5.1;
BDFL decision, 2026-10-27). `p` is any numeric argument, read as
`FLOAT`. Sort a copy `x[1] ≤ … ≤ x[n]`; let `index = 1 + (n − 1) · p`,
`lo = FLOOR(index)` and `hi = CEIL(index)` (R applies no fuzz to type 7).
The result is `x[lo]`, or, when
`index > lo` and `x[hi] ≠ x[lo]`, `(1 − h) · x[lo] + h · x[hi]` with
`h = index − lo`. An empty vector, a `NAN` value, and a `p` that is `NAN`
or outside `[0, 1]` give `NAN` (R stops with an error for the last).
Infinite values take part as in R: the quantile between `−INF` and `INF`
is `NAN`.

`Covariance(x, y)` and `Correlation(x, y)` (BDFL decision, 2026-10-27, for them and their
overflow rules) take two numeric vectors or regions of the
same length, of any element types; different lengths stop the program
with `VECTOR_LENGTH_MISMATCH`. With `d = x − MEAN(x)` and
`e = y − MEAN(y)` in index order, the covariance is the corrected
two-pass `(Σde − Σd · Σe / n) / (n − 1)`, every sum compensated, and the
correlation is that co-moment divided by the square roots of the two
corrected sums of squares, then held in `[−1, 1]` (as R's `cor`, against
the last rounding). `n < 2`, a `NAN` or infinite value, and for
`Correlation` a vector whose values are all equal give `NAN`. When a sum
overflows, the sums are taken again on the values scaled by a power of
two, which is exact: `Covariance` then gives its true value, or `INF` or
`-INF` with the true sign when that value is beyond `MAX_FLOAT`
(`Covariance([MAX_FLOAT, -MAX_FLOAT], [-MAX_FLOAT, MAX_FLOAT])` is
`-INF`), and `Correlation`, which no scaling changes, always gives its
true value.

The shape statistics (BDFL decision, 2026-10-27) use the deviations
`d = x − MEAN(x)` of the values and the sums `S2 = Σd² − (Σd)² / n`,
`S3 = Σd³`, `S4 = Σd⁴`, each compensated: `PSkewness` is
`g1 = √n · S3 / S2^(3/2)`; `Skewness` is `G1 = g1 · √(n(n − 1)) / (n − 2)`
and needs `n ≥ 3`; `PKurtosis` is `g2 = (n · S4 − 3 · S2²) / S2²`;
`Kurtosis` is `G2 = (n − 1)((n + 1)(n · S4 − 3 · S2²) + 6 · S2²) /
((n − 2)(n − 3) · S2²)`, the same as `((n + 1) g2 + 6)(n − 1) / ((n − 2)(n − 3))`,
and needs `n ≥ 4`. These forms keep exact sums exact (`PKurtosis` of
`1, 2, 3, 4, 10` is `-0.212`). Below the size, with a zero variance or with
an infinite value the result is `NAN`. The shape does not change when every
value is multiplied by the same positive number, so the values are first
scaled by the power of two that brings the largest magnitude near 1: exact,
and no sum overflows (derived from the `Correlation` rule, 2026-10-27; to be
confirmed by the BDFL).

`MODE` converts each element to `FLOAT` and counts exact `FLOAT` equality.
As with every descriptive reduction, any `NAN` input propagates to `NAN`;
mode ties without `NAN` return `NA`.

### Algebraic reductions (0.6.11)

`BNMath.Sum(values)`, `BNMath.Product(values)` and `BNMath.Dot(x, y)`
(BDFL decision, 2026-10-27). The operand is the same
numeric vector or region as the descriptive statistics, and each element
is converted to `FLOAT` the same way. The result is `FLOAT`. The walk is
in index order and allocates nothing beyond that conversion: no copy and
no sort. Only `+`, `−`, `×` and `÷` are used, each correctly rounded, so
the three give the same bits on every platform and on both backends.

| Function | Meaning |
| --- | --- |
| `BNMath.Sum(values)` | The compensated (Neumaier) sum. An empty vector is `0.0`. |
| `BNMath.Product(values)` | The product. An empty vector is `1.0`. |
| `BNMath.Dot(x, y)` | The compensated sum of the products `x[i] · y[i]`. |

`Sum` resolves non-finite values as `MEAN` does, and then returns the sum
rather than the mean. Any `NAN` gives `NAN`. `INF` together with `-INF`
gives `NAN`; otherwise an infinity gives that infinity. With finite
values the compensated sum keeps the overflow it reaches, `INF` or
`-INF` with the sign of that overflow, and does not add further terms:
`Sum([MAX_FLOAT, MAX_FLOAT])` is `INF`, and
`Sum([1e16, 1, -1e16, 1])` is `2.0`.

`Product` decides zero, infinity and overflow from the whole vector, so
that decision does not depend on order. Any `NAN` gives `NAN`. A zero
(including `-0.0`) together with an infinity gives `NAN`; a zero with no
infinity gives a zero whose sign is the sign of the product, even when
the other factors would overflow. Each finite factor is split into a
magnitude in `[0.5, 1)` and a power of two. The powers are added. The
magnitudes are multiplied in index order, so the last bits of a finite
product follow that order, as `Sum` does, while a product that overflows
the `FLOAT` range is `INF` or `-INF` with the sign of the product in
either order. `Product([2.0, -3.0, 4.0])` is `-24.0`.
`Product([1e308, 1e10, -1e-10])` is finite, and so is the same factors
in the other order.

`Dot` stops the program with `VECTOR_LENGTH_MISMATCH` when the lengths
differ, the same diagnostic as `Covariance`. Two empty vectors give
`0.0`. Any `NAN`, and a product `0 · INF`, give `NAN`. A product that
overflows is an infinity; `INF` together with `-INF` among the products
gives `NAN`, and one sign of infinity gives that infinity. Otherwise the
products are summed as `Sum`. `Dot([MAX_FLOAT, MAX_FLOAT], [1.0, -1.0])`
is `0.0`. `Dot([1e308, 1e308], [1e308, -1e308])` is `NAN`: each product
overflows, even though the true sum is finite.

### Student's t (0.6.11)

`BNMath.StudentT(t, df)`, `BNMath.StudentTPvalue(t, df)` and
`BNMath.StudentTQuantile(p, df)` (BDFL decision, 2026-10-27). Each
argument is numeric and is read as `FLOAT`.
`df` is the degrees of freedom. The three are one rule in `bn_core_math`,
built from `+`, `−`, `×`, `÷` and `SQRT` only, so both backends and every
platform produce the same bits. The cumulative value and the p-value are
that beta, not a correctly rounded special function: on the conformance
points they lie within 9 units in the last place of a 28-digit evaluation
of the same series. R 4.5.1 `pt` is not correctly rounded, and on some of
those points it is farther from the series than this implementation.
`StudentTQuantile(p, df)` for `p > 0.5` inverts `StudentT` to within one
unit in the last place. `StudentTQuantile(p, df)` is the exact negation of
`StudentTQuantile(1 − p, df)`, including when `1 − p` is not the floating
value closest to the complement. R 4.5.1 `qt` is not exactly antisymmetric
and not correctly rounded; on this set it differs by at most 51 units.

`StudentT(t, df)` is the lower cumulative distribution, R's `pt(t, df,
lower.tail = TRUE)`. `StudentTPvalue(t, df)` is the two-tailed p-value,
the regularized incomplete beta `I_x(df / 2, 1 / 2)` with
`x = df / (df + t²)`, which is R's `2 * pt(-abs(t), df)` without
subtracting two close probabilities. For `t ≥ 0` the cumulative value is
`1 − StudentTPvalue(t, df) / 2`; for `t < 0` it is
`StudentTPvalue(t, df) / 2`.

`StudentTQuantile(p, df)` is the inverse of `StudentT` for `p` in
`(0, 1)`, R's `qt(p, df)`. `p = 0` is `-INF`, `p = 1` is `INF`, and
`p = 0.5` is `0.0`. A `p` that is `NAN` or outside `[0, 1]` is `NAN`.

A `NAN` argument is `NAN`. `df ≤ 0` is `NAN`. A positive infinite `df`,
and a finite `df` so large that the beta terms overflow, is the standard
normal distribution of `t` (the limit of the t distribution): `StudentT`
is its cumulative value and `StudentTQuantile` is its quantile.
`StudentT(INF, df)` is `1.0` and `StudentT(-INF, df)` is `0.0` for
`df > 0`; the two-tailed p-value of an infinite `t` is `0.0`.

### Reproducibility requirement

The reference interpreter and a future compiler must produce the same result
for every documented special-value case. Before implementation, add numeric
conformance vectors for signed zero, subnormal values, infinities, `NAN`,
domain boundaries, `FMA` single-rounding cases, `VAL` prefixes, empty and
`n<2` statistics, and `MODE` ties.
