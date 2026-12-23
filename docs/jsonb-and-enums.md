# PostgreSQL JSONB, Custom Fields, and Enums

Reference for `Aip160Jsonb` dotted paths, `FieldAdapter` custom fields, and `Aip160PgEnum` codecs.
See the [workspace README](../README.md) for a quick overview.

## PostgreSQL JSONB

Enable `postgres` and use `Aip160Jsonb` to map fields in a JSONB value to stored
keys. For a Diesel table named `records` with `id -> Integer` and
`payload -> Jsonb`:

```rust
# #[cfg(feature = "postgres")]
# mod example {

# pub fn run() -> diesel_aip_160::anyhow::Result<()> {
use diesel::prelude::*;
use diesel_aip_160::{Aip160Filter, Aip160Jsonb, Backend};
diesel::table! { records (id) { id -> Integer, payload -> Jsonb } }

#[derive(Aip160Jsonb)]
struct Payload {
    #[serde(rename = "displayName")]
    display_name: String,
    details: diesel_aip_160::serde_json::Value,
}
#[derive(Aip160Filter)]
#[diesel(table_name = records)]
struct Record { id: i32, payload: Payload }

let predicate = Record::compile_filter("payload.display_name=Alice")?.unwrap();
let query = records::table.filter(predicate);
println!("{}", diesel::debug_query::<Backend, _>(&query));
# Ok(())
# }
# }
# fn main() -> diesel_aip_160::anyhow::Result<()> {
# #[cfg(feature = "postgres")]
# example::run()?;
# Ok(())
# }
```

Example filters:

```text
payload.display_name=Alice
payload.details.enabled=true
payload.details:*
payload.details:'{"enabled":true}'
```

Dotted paths use PostgreSQL `#>` extraction. `:` performs JSONB containment
(`@>`), while `:*` checks that the path exists, including a stored JSON null.
Paths and values are bound as parameters. The first path segment uses the Rust
field name, so `payload.display_name` maps to the stored key `displayName`.
Subsequent segments address stored JSON keys directly.

`serde_json::Value` can also be used directly as a JSONB field when arbitrary
keys are needed. `Aip160Jsonb` supports field-level `#[serde(rename = "...")]`;
struct-level `rename_all` is rejected. Dotted JSONB filtering requires PostgreSQL; SQLite JSONB supports root
comparisons, as described in the native-type reference. See the [JSONB tests](https://docs.rs/crate/diesel-aip-160/latest/source/tests/derive.rs) for a complete
schema and query examples.

## Custom fields and PostgreSQL enums

For local wrappers around dependency enums, derive
[`Aip160PgEnum`](#enum-codec-reference) to generate
PostgreSQL `FromSql`/`ToSql` implementations using a label value type and two
fallible conversion functions. Your application owns the enum mapping and
validation. Models using these wrappers (or `Option<Wrapper>`) filter automatically
without field attributes. Literal values go through the wrapper's decoder and
are bound as the enum SQL type; ordering follows PostgreSQL declaration order.
Use a field adapter to override this behavior, for example for numeric ordering.

Parsing an enum label as a numeric `value_type` validates its code but does
not change PostgreSQL's comparison order. For custom validation, supply a field
adapter. This standalone example uses an integer SQL column and an
application-specific Rust field type:

```rust
# #[cfg(any(feature = "sqlite", feature = "mysql", feature = "postgres"))]
# mod example {

# pub fn run() -> diesel_aip_160::anyhow::Result<()> {
use diesel::prelude::*;
use diesel_aip_160::{Aip160Filter, FieldAdapter, Predicate};
use diesel_aip_160::{compiler::ComparisonOperator, parser::Value};
diesel::table! { routes (id) { id -> Integer, route_type -> Integer } }
struct RouteCode;
struct ValidatedRoute;
impl FieldAdapter<routes::route_type> for ValidatedRoute {
    fn compare(column: routes::route_type, op: ComparisonOperator, value: &Value)
        -> diesel_aip_160::anyhow::Result<Predicate<routes::table>>
    {
        diesel_aip_160::anyhow::ensure!(!value.quoted, "expected an unquoted route code");
        let code: i32 = value.text.parse()?;
        diesel_aip_160::anyhow::ensure!([3, 100, 1702].contains(&code), "unknown route code");
        match op {
            ComparisonOperator::Equal => Ok(Box::new(column.eq(code))),
            ComparisonOperator::LessThan => Ok(Box::new(column.lt(code))),
            _ => diesel_aip_160::anyhow::bail!("unsupported route comparison"),
        }
    }
}
#[derive(Aip160Filter)]
#[diesel(table_name = routes)]
struct Route {
    #[aip160(adapter = ValidatedRoute)]
    route_type: RouteCode,
}
let predicate = Route::compile_filter("route_type<100")?.unwrap();
let query = routes::table.filter(predicate);
# let _ = query;
# Ok(())
# }
# }
# fn main() -> diesel_aip_160::anyhow::Result<()> {
# #[cfg(any(feature = "sqlite", feature = "mysql", feature = "postgres"))]
# example::run()?;
# Ok(())
# }
```

Implement `diesel_helpers::FieldAdapter<Column>` for the adapter. Its
`compare(column, ComparisonOperator, &parser::Value)` returns
`anyhow::Result<Predicate<Column::Table>>`. The column is the statically
registered Diesel column; `Value` preserves literal text and quoting. Validate
and map the literal before building typed Diesel expressions. Adapters can
reject unsupported operators. `:` maps to equality for custom fields; text
wildcard and substring handling never applies. Custom fields without a search adapter are excluded from
global text search, and unknown fields or traversals are rejected.

For nullable adapter fields, the compiler allows unquoted `null` only with
`=`/`!=`, and sends `:*` as `!=null`. The adapter must emit `IS NULL`/`IS NOT
NULL` for these requests. Nonnullable `:*` is constant true. Quoted `"null"`
remains an ordinary adapter literal. Compare nullable values with Diesel's
`assume_not_null()` expression wrapper when needed; it changes Rust typing
without changing SQL NULL semantics.

For actual PostgreSQL enum columns, the complete, compiling [PostgreSQL enum example](https://docs.rs/crate/diesel-aip-160/latest/source/examples/postgres_enums.rs)
shows `Aip160PgEnum` codecs and automatic filtering of stored GTFS labels in
`NativeRoute`. Its `Route` model overrides filtering with numeric route ordering
for labels `3`, `100`, `1702`, nullable BIGINT `order`, and application mappings
from protobuf pickup/drop-off literals `1`–`4` to stored
GTFS labels `0`–`3`. The numeric adapter explicitly casts enum → text → BIGINT
using a fixed application SQL expression, so `3 < 100 < 1702` regardless of
PostgreSQL enum declaration order. The pickup adapter binds a value of the
custom PostgreSQL SQL type and deliberately rejects ordering. For declaration
ordering instead, an adapter can use typed enum `.lt()`/`.gt()` expressions.

With the test declaration `('1702', '3', '100')`, the two models differ:

| Filter | `NativeRoute` (stored labels) | `Route` (application adapters) |
| --- | --- | --- |
| `route_type<100` | Matches labels `1702` and `3` | Matches only label `3` |
| `route_type='3'` | Accepts the quoted label | Rejects quoted numeric codes |
| `continuous_pickup=1` | Matches stored label `1` | Matches stored label `0` |
| `continuous_pickup>1` | Uses PostgreSQL enum order | Rejects ordering |
| `continuous_drop_off=null` | Checks `IS NULL` | Checks `IS NULL` |
| `continuous_drop_off:*` | Checks `IS NOT NULL` | Checks `IS NOT NULL` |

Native enum filtering supports all six comparison operators and `:` as equality,
accepting quoted or unquoted labels through the codec. The example's adapters
require unquoted codes: `NumericRoute` accepts only `3`, `100`, and `1702`, and
`ProtobufPickup` accepts only `1` through `4`. Quoted `null` fails validation
in both models. Ordinary comparisons retain SQL NULL semantics under `NOT`;
for example, `NOT continuous_drop_off=1` does not select NULL rows.

All values must be bound parameters. Never concatenate user literals, labels,
paths, or field names into SQL. Adapter SQL expressions are trusted application
code, and the application owns cast validity for its entire stored enum domain.
For example, a numeric adapter is inappropriate for enums with nonnumeric
stored labels. The library contains no GTFS mappings or enum ordering policy.

Existing JSONB structs continue to opt in with `Aip160Jsonb`/`JsonbPath` (and
`serde_json::Value` remains supported). Unknown custom SQL types require an
adapter or `skip`; built-in SQL types dispatch directly from the schema.

Run the enum SQL-generation tests without a database:

```sh
cargo test -p diesel-aip-160 --features postgres --example postgres_enums
cargo run -p diesel-aip-160 --features postgres --example postgres_enums
```

An optional ignored integration test executes Diesel queries against PostgreSQL
with deliberately reordered enum declarations. The Rust schema declarations do
not create database objects. The test creates session-local types
and a temporary table only. It requires native libpq and an explicitly selected
test database:

```sh
AIP160_TEST_DATABASE_URL=postgres://user:password@localhost/test_db \
  cargo test -p diesel-aip-160 --features postgres-integration \
  --example postgres_enums postgres_executes -- --ignored
```

`postgres` continues to enable SQL generation without native libraries;
`postgres-integration` additionally enables Diesel's PostgreSQL connection driver.

### Enum codec reference

For a local single-field tuple wrapper, derive `Aip160PgEnum` together with
Diesel's `AsExpression` and `FromSqlRow`. The required attributes are:

```text
#[derive(Debug, diesel::expression::AsExpression, diesel::deserialize::FromSqlRow,
         diesel_aip_160::Aip160PgEnum)]
#[diesel(sql_type = RouteTypeEnum)]
#[aip160(value_type = i16, from_value = route_type_from_code, to_value = route_type_to_code)]
pub struct GtfsRouteType(pub RouteType);
```

Here `RouteTypeEnum` is your Diesel SQL type and `RouteType` comes from your
dependency. Move your existing domain mappings into two functions:

| Function | Input | Return type |
| --- | --- | --- |
| `route_type_from_code` | `i16` | `diesel::deserialize::Result<RouteType>` |
| `route_type_to_code` | `&RouteType` | `diesel::deserialize::Result<i16>` |

The derive generates `FromSql<RouteTypeEnum, Pg>` and
`ToSql<RouteTypeEnum, Pg>`, including UTF-8 decoding, `i16` parsing, label
formatting, and error propagation. Remove your manual implementations.
`value_type` can also be `String` for nonnumeric labels; it must implement
`FromStr` and `Display`, with parse errors convertible to Diesel's boxed error.
Both conversion functions return `Result`; their errors must convert to
`Box<dyn std::error::Error + Send + Sync>`. The serializer borrows the wrapped
value, so the inner type need not be `Copy` or `Clone`.

If the dependency already provides compatible fallible conversions, use
paths such as `RouteType::try_from` directly. The derive cannot infer the
mapping or validation rules of an external enum. A local wrapper keeps the
Diesel implementations compatible with Rust's orphan rules.

The derive accepts wrappers without `Copy` or `Clone` and serializes by borrowing
the inner value. Nullable wrappers, aliases, and qualified wrapper paths are
supported by `Aip160Filter`. It does not generate the SQL enum declaration or
choose label mappings. The complete source example linked above includes both
codec generation and custom numeric-ordering adapters.
