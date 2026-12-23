# diesel-aip-160

Parse AIP-160 filter strings, validate them against model fields, and compile
them into typed, parameterized Diesel predicates.

**Status: beta (`0.1.0-beta.8`).** Both crates share this prerelease version. <!-- x-release-please-version -->
The public API and filter behavior may change between beta releases.

`diesel-aip-160` re-exports `Aip160Filter`, `Aip160Jsonb`, and `Aip160PgEnum`;
applications do not need a separate derive dependency.

## Installation

Enable exactly one database backend (`sqlite`, `mysql`, or `postgres`):

```toml
[dependencies]
diesel-aip-160 = { version = "=0.1.0-beta.8", features = ["sqlite"] } # x-release-please-version
diesel = { version = "2", default-features = false, features = ["sqlite"] }
```

| Feature | Purpose |
| --- | --- |
| `postgres`, `mysql`, `sqlite` | Mutually exclusive backend selection |
| `postgres-integration`, `mysql-integration`, `sqlite-integration` | Backend plus driver for execution tests |
| `chrono`, `time`, `uuid`, `numeric` | Optional Rust value integrations |
| `ipnet-address`, `network-address` | Alternative network address representations |
| `native-types` | Convenience group: `chrono`, `time`, `uuid`, `numeric`, `ipnet-address` |

No backend is enabled by default; enabling multiple backends is a compile error.
For `mysql` and `postgres`, enable the matching feature on your app's `diesel`
dependency when connecting to a database.

## Quickstart

```rust
# #[cfg(any(feature = "sqlite", feature = "mysql", feature = "postgres"))]
# mod example {
# pub fn run() -> diesel_aip_160::anyhow::Result<()> {
use diesel::prelude::*;
use diesel_aip_160::{Aip160Filter, Backend};

diesel::table! {
    records (id) { id -> Integer, name -> Text, note -> Nullable<Text> }
}

#[derive(Aip160Filter)]
#[diesel(table_name = records)]
struct Record {
    id: i32,
    name: String,
    note: Option<String>,
}

let mut query = records::table.into_boxed::<Backend>();
if let Some(predicate) = Record::compile_filter("name=Alice AND note:*")? {
    query = query.filter(predicate);
}
println!("{}", diesel::debug_query::<Backend, _>(&query));
# Ok(())
# }
# }
# fn main() -> diesel_aip_160::anyhow::Result<()> {
# #[cfg(any(feature = "sqlite", feature = "mysql", feature = "postgres"))]
# example::run()?;
# Ok(())
# }
```

Equivalent PostgreSQL SQL:

```sql
SELECT records.id, records.name, records.note
FROM records
WHERE records.name = $1 AND records.note IS NOT NULL;
-- binds: ["Alice"]
```

Empty or whitespace-only filters return `Ok(None)`. Values are always bound as
SQL parameters. Exclude fields from filtering with `#[aip160(skip)]`.

## Spec conventions

- **Operators:** `=`, `!=`, `<`, `<=`, `>`, `>=`, and type-specific `:` (text substring, signed integer equality, or container containment).
- **Logical keywords:** uppercase `AND`, `OR`, `NOT` (or leading `-`); adjacent expressions imply `AND`.
- **Precedence:** **`OR` binds tighter than `AND`** (`a=1 AND b=2 OR b=3` means `a=1 AND (b=2 OR b=3)`). Use parentheses to group explicitly.
- **Quoting & wildcards:** `*` is a wildcard in text `=`/`!=` (even when quoted); `:` treats `*` as literal except unquoted `field:*` presence checks (and the opt-in PostgreSQL prefix `term*` dialect extension).
- **NULL semantics:** unquoted `null` checks SQL `NULL` on nullable columns; quoted `"null"` matches literal text.
- **Scope:** no CEL operators (`==`, `&&`), function calls, or field-to-field comparisons.

## Guides & reference

- [Syntax, native types, and equivalent SQL](https://github.com/comradesharf/diesel-aip-160/blob/main/docs/syntax-and-sql.md)
- [PostgreSQL JSONB, custom fields, and enums](https://github.com/comradesharf/diesel-aip-160/blob/main/docs/jsonb-and-enums.md)
- [Full-text search and ranking](https://github.com/comradesharf/diesel-aip-160/blob/main/docs/search-and-ranking.md)
- [Compiler API, limits, and testing](https://github.com/comradesharf/diesel-aip-160/blob/main/docs/compiler-and-limits.md)
- [Runnable examples](https://docs.rs/crate/diesel-aip-160/latest/source/examples/) · [Changelog](https://github.com/comradesharf/diesel-aip-160/blob/main/CHANGELOG.md)
