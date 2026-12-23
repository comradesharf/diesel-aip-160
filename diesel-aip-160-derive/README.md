# diesel-aip-160-derive

Derive macros for compiling AIP-160 filters against Diesel models.

**Status: beta (`0.1.0-beta.8`).** Prefer the macros re-exported by <!-- x-release-please-version -->
[`diesel-aip-160`](../diesel-aip-160), which provides the parser, compiler,
and runtime helpers used by generated code.

## Derived macros

| Macro | Purpose |
| --- | --- |
| `Aip160Filter` | Generates `ModelFilterCompiler` and `Model::compile_filter(&str)` (plus `compile_query_filter` and `compile_search`) from the schema column SQL types. |
| `Aip160Jsonb` | Implements `diesel_aip_160::JsonbPath` to map Rust struct fields (with optional `#[serde(rename = "...")]`) to PostgreSQL JSONB keys. |
| `Aip160PgEnum` | Generates PostgreSQL `FromSql`/`ToSql` codecs for a local tuple wrapper around an external enum (requires `postgres`). |

## Example

```rust
use diesel_aip_160::Aip160Filter;

#[derive(Aip160Filter)]
#[diesel(table_name = records)]
struct Record {
    name: String,
    count: i32,
    optional_name: Option<String>,
    #[aip160(skip)]
    internal_note: String,
}
```

## Supported `#[aip160(...)]` attributes

- `#[aip160(skip)]` — exclude a field from filtering.
- `#[aip160(adapter = path::Adapter)]` — custom `FieldAdapter<Column>` for validation or custom SQL types.
- `#[aip160(search(postgres, configuration = "english"))]` — opt-in PostgreSQL full-text search (optional `vector = schema::document`).
- `#[aip160(search_adapter = path::Search)]` — custom `SearchAdapter<Table>` for a field.
- `#[aip160(global_search_adapter = path::Search)]` — model-level override replacing default OR expansion across searchable fields.
- `#[aip160(value_type = ..., from_value = ..., to_value = ...)]` — label type and fallible codecs for `Aip160PgEnum`.

## Notes

- Models require named fields; generics are not yet supported.
- `skip` cannot be combined with `adapter`, `search`, or `search_adapter`.
- `Aip160Jsonb` supports field-level `#[serde(rename = "...")]`; struct-level `rename_all` is rejected.
- `Aip160PgEnum` ordering follows PostgreSQL enum declaration order unless overridden with a custom `FieldAdapter`.

## Guides & development

- [Syntax, native types, and equivalent SQL](https://github.com/comradesharf/diesel-aip-160/blob/main/docs/syntax-and-sql.md)
- [PostgreSQL JSONB, custom fields, and enums](https://github.com/comradesharf/diesel-aip-160/blob/main/docs/jsonb-and-enums.md)
- [Full-text search and ranking](https://github.com/comradesharf/diesel-aip-160/blob/main/docs/search-and-ranking.md)

```sh
cargo test -p diesel-aip-160-derive
```
