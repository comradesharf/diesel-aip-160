---
name: diesel-aip-160
description: >-
  Use when integrating or querying with the diesel-aip-160 crate (parsing
  AIP-160 filter strings into parameterized Diesel predicates, derives, or
  PostgreSQL full-text search).
---

# diesel-aip-160

- **Install with one backend:** Add `diesel-aip-160` (re-exports `Aip160Filter`, `Aip160Jsonb`, `Aip160PgEnum`) and enable exactly one of `postgres`, `mysql`, or `sqlite` (optionally add `native-types`, `chrono`, `time`, `uuid`, `numeric`, `ipnet-address`, or `network-address`). Enabling multiple backends is a compile error.
- **Derive and compile:** Annotate a named-field model with `#[derive(Aip160Filter)]` and `#[diesel(table_name = your_table)]`, then call `Model::compile_filter(input)?`. Empty/whitespace input returns `Ok(None)`; pass `Some(predicate)` to `.into_boxed::<Backend>().filter(predicate)`. All values are bound as SQL parameters.
- **Filter syntax gotchas:** Supported operators are `=`, `!=`, `<`, `<=`, `>`, `>=`, and `:`. **`OR` binds tighter than `AND`**—use parentheses to group explicitly. `*` is a wildcard in text `=`/`!=` (even quoted); `:` treats `*` as literal except unquoted `field:*` presence checks. Unquoted `null` checks SQL `NULL`; `"null"` matches literal text. No CEL operators (`==`, `&&`) or field-to-field comparisons.
- **Functions:** Built-in portable text functions work on native text fields: `starts_with(field, lit)`, `ends_with(field, lit)`, `contains(field, lit)`, `lower(field)`, `upper(field)`, and `length(field)` (standalone, LHS with composite RHS distribution, RHS, and nested calls; SQL `NULL` preserved; unknown/skipped/custom-adapter/non-text fields rejected; `length` compiles to `CHAR_LENGTH` on MySQL and `length` on PostgreSQL/SQLite). Override or extend with model-level `#[aip160(function_adapter = ...)]` implementing `FunctionAdapter` (runs before built-ins; return `Ok(None)` to fall through or `Err(_)` to fail immediately; `call_query`/`compare_query`/`field_compare_query` emit ranking signals via `compile_query_filter`).
- **Attributes & extensions:** Use `#[aip160(skip)]` to exclude fields, `adapter = ...` for custom `FieldAdapter`, `search(postgres, configuration = "...")` / `search_adapter` for full-text search, `function_adapter = ...` for custom `FunctionAdapter`, and `global_search_adapter` to override default OR expansion.
- **Deep dives:** See `docs/syntax-and-sql.md`, `docs/jsonb-and-enums.md`, `docs/search-and-ranking.md`, and `docs/compiler-and-limits.md`. For verification, run backend tests separately (e.g., `cargo test -p diesel-aip-160 --features sqlite`).
