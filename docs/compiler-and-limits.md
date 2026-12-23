# Compiler API, Limits, and Testing

Reference for parser-only usage, custom `Aip160FilterCompiler` backends, limits, and local test suites.
See the [workspace README](../README.md) for a quick overview.

## Compiler API

Parsing is also available without a backend or Diesel dependency:

```rust
use diesel_aip_160::parser::parse_filter;
let expression = parse_filter("name=Alice AND id>=10")?;
assert!(expression.is_some());
assert!(parse_filter("   ")?.is_none());
# Ok::<(), diesel_aip_160::anyhow::Error>(())
```

Parsing preserves literal spelling and quoting; compilation interprets values
against registered fields and their SQL types.

[`compiler.rs`](https://docs.rs/crate/diesel-aip-160/latest/source/src/compiler.rs) exposes
`compile(source, &compiler) -> anyhow::Result<Option<C::Predicate>>` and the
`Aip160FilterCompiler` trait. `Aip160Filter` generates a compiler named after
the model, such as `RecordFilterCompiler`. In the SQLite example, the direct
equivalent of `Record::compile_filter(filter)` is:

```rust
# #[cfg(any(feature = "sqlite", feature = "mysql", feature = "postgres"))]
# mod example {
# use diesel::prelude::*;
# use diesel_aip_160::{Aip160Filter, Backend};
# diesel::table! { records (id) { id -> Integer, name -> Text, note -> Nullable<Text> } }
# #[derive(Aip160Filter)]
# #[diesel(table_name = records)]
# struct Record { id: i32, name: String, note: Option<String> }
# pub fn run() -> diesel_aip_160::anyhow::Result<()> {
let predicate = diesel_aip_160::compiler::compile(
    "name=Alice AND id>=10", &RecordFilterCompiler,
)?;
assert!(predicate.is_some());
# Ok(())
# }
# }
# fn main() -> diesel_aip_160::anyhow::Result<()> {
# #[cfg(any(feature = "sqlite", feature = "mysql", feature = "postgres"))]
# example::run()?;
# Ok(())
# }
```

For a custom backend, implement `Aip160FilterCompiler` with your own predicate
type. Supply field types, searchable text fields, constants, and logical
composition. Return `FieldType::Native` for built-in fields and implement
`native_compare` to interpret the original `parser::Comparator` and
`parser::Value`, including quoting, wildcard equality, containment, and NULL
semantics. Implement `ilike` for default substring searches. Override `field_search`
and `global_search` to receive `search::SearchTerm`, including explicit search
kind. Declare prefix capability with `supports_prefix`. Application-defined
fields use `FieldType::Custom { nullable }` and `custom_compare`. See the
[changelog](https://github.com/comradesharf/diesel-aip-160/blob/main/CHANGELOG.md) for beta migration notes.

## Validation and limits

The parser accepts at most 16,384 input bytes, 512 tokens, and 32 levels of
nesting. Errors are returned as `anyhow::Error`; syntax diagnostics include byte
offsets. Empty input is valid and returns `None`. Field names must be registered
by the derive; values, JSON paths, search terms, and adapter literals are bound.
Field names from a filter never become free-form SQL identifiers.

Compilation validates syntax, registered fields, operator compatibility, NULL
rules, and supported literal formats. PostgreSQL native complex literal formats
and configuration existence can require database validation at execution time.
A SQL error is therefore still possible after successful compilation.
`table!` declarations, derives, and compilation create no database objects.

Known boundaries:

- Use one backend per build. There is no cross-backend runtime connection switch.
- AIP-160 functions, CEL operators, and field-to-field comparisons are rejected.
- Derive models require named fields and currently do not support generics.
  Fields map to their Rust names; custom SQL column renaming is not inferred.
- `Aip160Jsonb` supports direct field `serde(rename = "...")`, not `rename_all`,
  `flatten`, or serialization-direction-specific renames. It maps the first path
  segment only. Do not rely on Serde skipped fields being automatically excluded.
- Derive expansion currently expects the dependency to be named `diesel_aip_160`;
  Cargo dependency aliases are not resolved.
- The SQL types are selected from the Diesel schema. Application adapters own
  domain validation, casts, NULL scoring, and operation-specific query languages.
- Built-in full-text relevance is PostgreSQL-only. Spatial/vector/fuzzy/time
  metrics require custom adapters; weighting and normalization are deferred.

## Run examples and tests

Run these development commands from a checkout of the workspace repository.

For local database development, start PostgreSQL and MySQL with Docker Compose:

```sh
docker compose up -d --wait
```

Both databases use database name, username, and password `aip160`. They are
available only on localhost with these connection URLs:

- PostgreSQL: `postgres://aip160:aip160@localhost:5432/aip160`
- MySQL: `mysql://aip160:aip160@localhost:3306/aip160`

These credentials are for local development. Data persists in named Docker
volumes across `docker compose down`. To delete the database data as well, run
`docker compose down -v`.

Use the PostgreSQL URL as `AIP160_TEST_DATABASE_URL` for the optional integration
test above.

The included examples print SQL and do not require a running database:

```sh
cargo run -p diesel-aip-160 --example sqlite --features sqlite
cargo run -p diesel-aip-160 --example mysql --features mysql
cargo run -p diesel-aip-160 --example postgres --features postgres
```

Run the complete native-type suite through the existing Docker Compose databases:

```sh
./scripts/test-native-types.sh
```

The script builds `Dockerfile.test`, starts healthy databases, and runs all tests
separately for PostgreSQL, MySQL, and SQLite using `compose.test.yaml`. The tests
execute bound Diesel queries against real databases, checking every native type
family, nullable values, precision boundaries, and containment. SQLite runs
inside the test container using an in-memory database and bundled SQLite
(`sqlite-integration`), including JSONB support (SQLite 3.45 or newer). Test containers are
removed after each run; database and build-cache volumes persist.

Run tests separately for each backend because backend features are mutually
exclusive:

```sh
cargo test --workspace
cargo test -p diesel-aip-160 --features sqlite
cargo test -p diesel-aip-160 --features mysql
cargo test -p diesel-aip-160 --features postgres
```

The repository pins its Rust toolchain in
[`rust-toolchain.toml`](https://github.com/comradesharf/diesel-aip-160/blob/main/rust-toolchain.toml).
