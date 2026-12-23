# Syntax, Native Types, and Equivalent SQL

Detailed reference for supported SQL types, AIP-160 filter syntax, and generated SQL predicates.
See the [workspace README](../README.md) for a quick overview.

## Native types and literal formats

Enable optional Rust representation integrations as needed:

```toml
diesel-aip-160 = { version = "=0.1.0-beta.8", features = ["postgres", "chrono", "uuid", "numeric", "ipnet-address"] } # x-release-please-version
```

`chrono`, `time`, `uuid`, `numeric` (BigDecimal), `ipnet-address`, and
`network-address` (ipnetwork) forward to Diesel's corresponding integrations.
`native-types` enables all of these except the alternative `network-address`.
No representation dependency is enabled by default. Schema type dispatch also
works when your application already enables a representation through Diesel.
For SQLite temporal models, enable the matching `chrono` or `time` feature
on this crate so literals match Diesel's storage format and UTC conversion.
SQLite temporal comparisons preserve the precision of Diesel's serializer
without conversion through SQLite date functions.
Temporal validation uses `chrono` or `time` when enabled; otherwise the database
validates temporal literals.

| SQL family | Filter example | Behavior |
| --- | --- | --- |
| Boolean | `enabled=true` | Unquoted `true` / `false`; native ordering |
| Signed/unsigned integers | `code=65535` | Unquoted, checked against the SQL type's bit width |
| Float/double | `score>=1.25e-3` | Unquoted finite values within the target type's range |
| Numeric/decimal | `amount=12345678901234567890.123456789` | Exact decimal parsing; no float conversion on PostgreSQL/MySQL |
| Binary | `bytes="0xdeadbeef"` | Quoted even-length hexadecimal, including empty `0x` |
| Date/time/timestamp | `created_at>="2026-10-17T12:34:56"` | Quoted ISO values; timezone-aware types use RFC 3339 offsets |
| UUID/network/MAC/WAL position | `network="192.168.1.0/24"` | Quoted canonical strings |
| PostgreSQL interval/money | `duration="1 day 2 hours"` | Quoted native strings; database validates format |
| PostgreSQL array | `tags:"{rust,diesel}"` | Quoted PostgreSQL array literal; `:` means contains |
| PostgreSQL range | `window:"[1,10)"` | Quoted native range literal; `:` means contains |
| PostgreSQL multirange | `windows:"{[1,10),[20,30)}"` | Quoted native multirange literal; `:` means contains |
| PostgreSQL record | `pair='(7,"seven")'` | Typed row comparison; empty unquoted record fields represent NULL |
| JSON | `payload='{"enabled":true}'` | Validated JSON; equality, inequality, and backend-supported containment |
| PostgreSQL `Citext` | `name=alice` | Database case-insensitive comparisons and text search |
| PostgreSQL internal `CChar` | `flag="a"` | One quoted byte or an unquoted unsigned 8-bit integer |

Comparisons use database-native ordering. Unsupported operators return an error.
PostgreSQL `Json` comparisons convert to JSONB; MySQL JSON containment uses
`JSON_CONTAINS`. SQLite JSON/JSONB equality compares `json(...)` text, so object
key order remains significant; SQLite JSON containment is rejected. PostgreSQL
JSONB retains dotted paths and structured Rust key mappings described below.

Unquoted `null` checks SQL NULL for nullable native columns; `:*` checks presence.
For PostgreSQL JSONB, dotted `=null` compares JSON null, while dotted `:*` checks
path existence. Root nullable JSONB `=null` checks SQL NULL. Nonnullable JSONB
retains its existing `=null` JSON-null comparison.

PostgreSQL complex literals are bound as text and cast to trusted built-in SQL
types. Their complete format validation happens when executing the query.
Record elements are individually bound and typed. MySQL decimals use a cast
with a scale derived from the literal (maximum 65 digits and 30 fractional
places); values outside those native limits are rejected. SQLite numeric
precision follows SQLite's floating-point storage behavior.

## Filter syntax

These examples use the `Record` model above:

| Filter | Meaning |
| --- | --- |
| `name=Alice` | Exact text equality |
| `name!=Alice` | Text inequality |
| `id>=10` | Integer comparison |
| `name="Alice Smith"` | A quoted value containing spaces |
| `name="Ali*"` | Text equality with a `*` wildcard |
| `name:lic` | Case-insensitive text substring search |
| `note=null` | Nullable text is NULL |
| `note!=null` or `note:*` | Nullable text is not NULL |
| `name:*` or `id:*` | Always true for a nonnullable scalar field |
| `Alice` | Case-insensitive substring search across all filterable text fields |
| `name=(Alice OR Bob)` | Apply the comparison to either literal |
| `name=Alice AND id>=10` | Combine predicates with AND |
| `NOT (name=Alice OR name=Bob)` | Negate a group |

Supported comparison operators are `=`, `!=`, `<`, `<=`, `>`, `>=`, and `:`.
For signed 32-bit and 64-bit integers, `:` behaves as equality. Integers must
be unquoted decimal values within the SQL column's signed or unsigned range;
quoted numbers, fractions, negative unsigned values, and overflow are rejected.
`i64` accepts the full uint32 range, including
`4294967295`, without precision loss. Nullable integers support `=null`,
`!=null`, and `:*`; ordering against NULL is rejected. Other comparisons and
logical negation retain SQL three-valued NULL semantics.

Logical operators use uppercase `AND`, `OR`, and `NOT`; adjacent expressions
also imply AND. A leading `-` can negate an expression. **OR binds more tightly
than AND**: `name=Alice AND id=1 OR id=2` means
`name=Alice AND (id=1 OR id=2)`. Use parentheses to make grouping explicit.

For text `=` and `!=`, `*` is a wildcard even inside quotes. For text `:` and
global search, `*` is literal except for the unquoted presence check `field:*`.
SQL LIKE characters `%`, `_`, and backslash are escaped in search patterns.

By default, text `:` and global search use `LOWER(column) LIKE LOWER(pattern)` on SQLite,
MySQL, and PostgreSQL. For example, `name:ali` matches `Alice`, `ALICE`, and
`Malik`. Case conversion follows the database's Unicode, locale, and collation
rules; SQLite's built-in `LOWER` handles ASCII case conversion only. This does
not guarantee accent-insensitive matching. Substring searches may need
backend-specific indexing for large tables.

Text comparisons (`=`, `!=`, and ordering) and `*` wildcard equality retain
their existing SQL operator and collation behavior; they are not normalized
with `LOWER`. NULL and presence checks and JSONB containment are unchanged.

Unquoted `null` has NULL semantics for nullable scalar fields; `note="null"`
matches the literal string instead. SQL NULL behavior still applies when
negating predicates over nullable columns.

This is AIP-160 filter syntax: CEL operators such as `==` and `&&` and
field-to-field comparisons are unsupported. For example, `name=note` compares
the name to the literal text `note`.

## Functions

Filter functions are supported in standalone predicate position (`fn(args...)`),
restriction left-hand side (`fn(args...) op val`, with automatic distribution
over composite right-hand sides like `lower(name) = (alice OR bob)`),
restriction right-hand side (`field op fn(args...)`), and nested calls.

### Built-in text functions

Derived models enable these portable built-in functions on registered **native
text fields** by default (unknown, skipped, custom-adapter, and non-text fields
are rejected):

| Function | Example | SQL semantics |
| --- | --- | --- |
| `starts_with(field, lit)` | `starts_with(name, "Al")` | Case-insensitive escaped `LIKE` prefix match (`lower(col) LIKE lower('%...')`); SQL `NULL` preserved |
| `ends_with(field, lit)` | `ends_with(name, "ce")` | Case-insensitive escaped `LIKE` suffix match; SQL `NULL` preserved |
| `contains(field, lit)` | `contains(bio, "rust")` | Case-insensitive escaped `LIKE` substring match; SQL `NULL` preserved |
| `lower(field)` | `lower(name) = "alice"` / `lower(name) = lower("Alice")` / `name = lower("Alice")` | `lower(...)` comparison (`=`/`!=` with unquoted `null` checks SQL `IS NULL` / `IS NOT NULL`) |
| `upper(field)` | `upper(name) = "ALICE"` / `upper(name) = upper("alice")` | `upper(...)` comparison (`=`/`!=` with unquoted `null` checks SQL `IS NULL` / `IS NOT NULL`) |
| `length(field)` | `length(name) >= 5` | `CHAR_LENGTH(col)` on MySQL; `length(col)` on PostgreSQL and SQLite; accepts unquoted integer literal (or `null` for `=`/`!=` on nullable text) |

### Custom `FunctionAdapter`

Register a single model-level adapter with `#[aip160(function_adapter = MyFunctions)]`
implementing `diesel_aip_160::FunctionAdapter<table::table>`:

- The adapter runs **before** built-in functions and can override them.
- Return `Ok(None)` to fall through to built-in functions; `Err(_)` fails immediately.
- Implement `call_query`, `compare_query`, or `field_compare_query` to emit
  opt-in ranking signals via `compile_query_filter` (negated signals are dropped
  under odd `NOT` polarity).

### Choose syntax by data type

The column's **Diesel SQL type** determines which literals and operators are
accepted. The field names below are illustrative; replace them with fields in
your model. Types such as UUID, arrays, and ranges require a backend that
supports them. See [native types and literal formats](#native-types-and-literal-formats)
for optional representation features and backend limitations.

| Data type | Example filters | How it works |
| --- | --- | --- |
| Text (`Text`, `VarChar`) | `name=Alice`, `name="Alice Smith"`, `name:ali`, `name="Ali*"` | `=` compares text; `:` searches for a case-insensitive substring; `*` in `=` / `!=` is a wildcard. Quote spaces or special characters. |
| Boolean (`Bool`) | `enabled=true`, `enabled!=false` | Use lowercase, unquoted `true` or `false`; `"true"` and `1` are rejected. |
| Signed integer (`SmallInt`, `Integer`, `BigInt`) | `age>=18`, `balance<0`, `id=(1 OR 2)` | Use unquoted whole numbers within the SQL type's range. Ordering is numeric. |
| MySQL unsigned integer | `code=65535`, `code>=100` | Use unquoted nonnegative whole numbers within the unsigned column's range. |
| Floating point (`Float`, `Double`) | `score>=1.25`, `ratio<1e-3` | Use unquoted finite numbers; scientific notation is accepted. |
| Decimal (`Numeric`) | `amount>=19.95` | Use an unquoted decimal. PostgreSQL and MySQL preserve decimal precision; SQLite follows floating-point storage behavior. |
| Date (`Date`) | `day="2026-10-17"` | Quote an ISO date. |
| Time (`Time`) | `clock>="12:34:56"` | Quote an ISO time; fractional seconds are supported. |
| Timestamp (`Timestamp`) | `created_at>="2026-10-17T12:34:56"` | Quote an ISO timestamp without a timezone. |
| Timestamp with timezone | `created_at>="2026-10-17T12:34:56Z"`, `created_at<"2026-10-18T00:00:00+08:00"` | Quote an RFC 3339 timestamp with `Z` or an explicit offset. |
| Binary (`Binary`) | `bytes="0xdeadbeef"` | Quote hexadecimal bytes with a `0x` prefix and an even number of hex digits. |
| UUID (`Uuid`) | `key="550e8400-e29b-41d4-a716-446655440000"` | Quote the UUID string. |
| Network (`Inet`, `Cidr`) | `network="192.168.1.0/24"` | Quote the address, optionally with a prefix length. |
| PostgreSQL array | `tags="{rust,diesel}"`, `tags:"{rust}"` | `=` compares the array; `:` checks that it contains the supplied array. Use a quoted PostgreSQL array literal. |
| PostgreSQL range / multirange | `window:"[1,10)"`, `windows:"{[1,10)}"` | `:` checks containment of the supplied range or multirange. Quote the native literal. |
| JSON (`Json`) | `payload='{"enabled":true}'`, `payload:'{"enabled":true}'` | Quote valid JSON. `=` / `!=` compare values; `:` checks containment on PostgreSQL and MySQL. SQLite rejects containment. |
| PostgreSQL JSONB (`Jsonb`) | `payload.enabled=true`, `payload.count>=10`, `payload:'{"enabled":true}'` | Dotted paths compare JSON values; `:` checks JSONB containment. Unquoted booleans/numbers stay JSON booleans/numbers; quoted scalar values become JSON strings. |
| Nullable column (`Nullable<T>`, usually `Option<T>`) | `note=null`, `note!=null`, `note:*` | Unquoted `null` checks SQL NULL; `!=null` and `:*` check for a non-NULL value. Ordinary values follow the underlying type's rules. |
| Custom SQL type / enum | `route_type=3`, `route_type>=100` | `Aip160PgEnum` wrappers reuse their conversions and PostgreSQL enum ordering; other custom fields use an explicit adapter. See [custom fields and PostgreSQL enums](jsonb-and-enums.md#custom-fields-and-postgresql-enums). |

Use `=` / `!=` for equality and `<`, `<=`, `>`, `>=` for ordering where the
type and backend support it. `:` is type-specific: text substring search,
signed 32/64-bit integer equality, or container containment. It is not a general
alias for equality on booleans, floats, decimals, or other scalar types.
The unquoted presence check `field:*` is handled separately.

For example, a model with text `name`, boolean `enabled`, integer `age`,
decimal `amount`, timestamp `created_at`, and nullable text `note` can combine
typed predicates in one filter:

```text
name:ali AND enabled=true AND age>=18 AND amount<100.00 AND created_at>="2026-10-17T00:00:00" AND note:*
```

Quoting changes literal interpretation: `age=18` is valid but `age="18"` is
rejected; `note=null` checks SQL NULL while `note="null"` matches text.
For JSONB, `payload.count=10` compares a JSON number while
`payload.count="10"` compares a JSON string. A dotted JSONB `=null` compares
JSON null, and dotted `:*` checks path existence, including JSON null.

### Equivalent SQL by data type

Each SQL fragment below can be used after `WHERE`. Semicolon-separated
fragments correspond to separate filter examples, in the same order as the
examples above. Values are shown inline for readability; the library binds
values and JSON paths as parameters. Identifier quoting, table qualifiers,
parentheses, and some casts are omitted. PostgreSQL syntax is used unless a
backend is named explicitly.

| Data type | Equivalent SQL predicates |
| --- | --- |
| Text | `name = 'Alice'`; `name = 'Alice Smith'`; `LOWER(name) LIKE LOWER('%ali%') ESCAPE E'\\'`; `name LIKE 'Ali%' ESCAPE E'\\'` |
| Boolean | `enabled = TRUE`; `enabled != FALSE` |
| Signed integer | `age >= 18`; `balance < 0`; `(id = 1 OR id = 2)` |
| MySQL unsigned integer | `code = 65535`; `code >= 100` |
| Floating point | `score >= 1.25`; `ratio < 1e-3` |
| Decimal | PostgreSQL: `amount >= CAST('19.95' AS numeric)`; MySQL: `amount >= CAST('19.95' AS DECIMAL(65,2))`; SQLite: `amount >= 19.95` |
| Date | `day = CAST('2026-10-17' AS date)` |
| Time | `clock >= CAST('12:34:56' AS time)` |
| Timestamp | `created_at >= CAST('2026-10-17T12:34:56' AS timestamp)` |
| Timestamp with timezone | `created_at >= CAST('2026-10-17T12:34:56Z' AS timestamptz)`; `created_at < CAST('2026-10-18T00:00:00+08:00' AS timestamptz)` |
| Binary | PostgreSQL: `bytes = decode('deadbeef', 'hex')`; MySQL / SQLite: `bytes = X'deadbeef'`. The library binds decoded bytes directly. |
| UUID | `key = CAST('550e8400-e29b-41d4-a716-446655440000' AS uuid)` |
| Network | For `Inet`: `network = CAST('192.168.1.0/24' AS inet)`; for `Cidr`, use `cidr` instead. |
| PostgreSQL array | For `Array<Text>`: `tags = CAST('{rust,diesel}' AS text[])`; `tags @> CAST('{rust}' AS text[])` |
| PostgreSQL range / multirange | For integer ranges: `"window" @> CAST('[1,10)' AS int4range)`; `windows @> CAST('{[1,10)}' AS int4multirange)` |
| JSON (PostgreSQL) | `CAST(payload AS jsonb) = CAST('{"enabled":true}' AS jsonb)`; `CAST(payload AS jsonb) @> CAST('{"enabled":true}' AS jsonb)` |
| JSON (MySQL) | `payload = CAST('{"enabled":true}' AS JSON)`; `JSON_CONTAINS(payload, CAST('{"enabled":true}' AS JSON))` |
| JSON (SQLite) | `json(payload) = json('{"enabled":true}')`; containment is rejected. |
| PostgreSQL JSONB | `(payload #> ARRAY['enabled']) = 'true'::jsonb`; `(payload #> ARRAY['count']) >= '10'::jsonb`; `(payload #> ARRAY[]::text[]) @> '{"enabled":true}'::jsonb` |
| Nullable column | `note IS NULL`; `note IS NOT NULL`; `note IS NOT NULL` |
| Custom SQL type / enum | With the example `NumericRoute` adapter: `CAST(CAST(route_type AS TEXT) AS BIGINT) = 3`; `CAST(CAST(route_type AS TEXT) AS BIGINT) >= 100`. Other adapters define their own SQL. |

For MySQL temporal columns, the generated value casts use `DATE`, `TIME(6)`,
and `DATETIME(6)`. SQLite binds temporal strings normalized to Diesel's storage
format when the matching `chrono` or `time` feature is enabled. SQLite and MySQL
bind booleans as `1` / `0`. Text search on those backends uses the same
`LOWER(...) LIKE LOWER(...)` expression with a bound backslash escape character
instead of PostgreSQL's `E'\\'` notation.

Additional PostgreSQL native types from the literal-format table translate as
follows:

| Filter | Equivalent SQL predicate |
| --- | --- |
| `duration="1 day 2 hours"` (`Interval`) | `duration = CAST('1 day 2 hours' AS interval)` |
| `price="$12.34"` (`Money`) | `price = CAST('$12.34' AS money)` |
| `mac="08:00:2b:01:02:03"` (`MacAddr`) | `mac = CAST('08:00:2b:01:02:03' AS macaddr)` |
| `position="0/16B6C50"` (`PgLsn`) | `position = CAST('0/16B6C50' AS pg_lsn)` |
| `pair='(7,"seven")'` (`Record<(Integer, Text)>`) | `pair = ROW(7, 'seven')` |
| `name=alice` (`Citext`) | `name = CAST('alice' AS citext)`; the database's `citext` operators provide case-insensitive equality. |
| `flag="a"` (`CChar`) | `flag = CAST('a' AS "char")`; the library binds the single byte using Diesel's `CChar` type. |

JSONB quoting and presence checks have distinct SQL meanings:

| Filter | Equivalent SQL predicate |
| --- | --- |
| `payload.count=10` | `(payload #> ARRAY['count']) = '10'::jsonb` |
| `payload.count="10"` | `(payload #> ARRAY['count']) = '"10"'::jsonb` |
| `payload.count=null` | `(payload #> ARRAY['count']) = 'null'::jsonb` |
| `payload.count:*` | `(payload #> ARRAY['count']) IS NOT NULL` |
| `payload=null` (nullable JSONB column) | `payload IS NULL` |

The combined filter above is equivalent to this PostgreSQL query predicate:

```sql
WHERE LOWER(name) LIKE LOWER('%ali%') ESCAPE E'\\'
  AND enabled = TRUE
  AND age >= 18
  AND amount < CAST('100.00' AS numeric)
  AND created_at >= CAST('2026-10-17T00:00:00' AS timestamp)
  AND note IS NOT NULL
```
