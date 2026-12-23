# diesel-aip-160 workspace

Parse AIP-160 filter strings into typed, parameterized Diesel predicates and
optional ranking signals. Supports PostgreSQL, MySQL, and SQLite.

The project is in beta; breaking changes between beta versions are expected.

## Crates & links

- [`diesel-aip-160`](diesel-aip-160/README.md) — runtime parser, compiler, native types, search, and ranking ([docs.rs](https://docs.rs/diesel-aip-160))
- [`diesel-aip-160-derive`](diesel-aip-160-derive/README.md) — `Aip160Filter`, `Aip160Jsonb`, and `Aip160PgEnum` derive macros
- [Changelog](CHANGELOG.md) · [Release process](RELEASE.md) · [Checklist](CHECKLIST.md)

## Spec conventions

- **Operators:** `=`, `!=`, `<`, `<=`, `>`, `>=`, and type-specific `:` (text substring, signed integer equality, or container containment).
- **Logical keywords:** uppercase `AND`, `OR`, `NOT` (or leading `-`); adjacent expressions imply `AND`.
- **Precedence:** **`OR` binds tighter than `AND`** (`a=1 AND b=2 OR b=3` means `a=1 AND (b=2 OR b=3)`). Use parentheses to group explicitly.
- **Quoting & wildcards:** `*` is a wildcard in text `=`/`!=` (even when quoted); `:` treats `*` as literal except unquoted `field:*` presence checks (and the opt-in PostgreSQL prefix `term*` dialect extension).
- **NULL semantics:** unquoted `null` checks SQL `NULL` on nullable columns; quoted `"null"` matches literal text.
- **Scope:** no CEL operators (`==`, `&&`), function calls, or field-to-field comparisons.

## Guides

- [Syntax, native types, and equivalent SQL](docs/syntax-and-sql.md)
- [PostgreSQL JSONB, custom fields, and enums](docs/jsonb-and-enums.md)
- [Full-text search and ranking](docs/search-and-ranking.md)
- [Compiler API, limits, and testing](docs/compiler-and-limits.md)

## Documentation (docs-as-code)

- Markdown guides live in `docs/` alongside the code and are updated in the same PR as behavior changes.
- `diesel-aip-160/README.md` is embedded directly into rustdoc and its Rust example runs as a doctest.
- Detailed examples live under `diesel-aip-160/examples/` and `diesel-aip-160/tests/` and are validated by Cargo.

## Quick checks

Backend features are mutually exclusive; run each backend configuration separately:

```sh
cargo test --workspace
cargo test --workspace --all-targets --features sqlite-integration,native-types
cargo test --workspace --all-targets --features mysql,native-types
cargo test --workspace --all-targets --features postgres,native-types
cargo test --workspace --doc --features postgres,native-types
cargo doc -p diesel-aip-160 --no-deps --features postgres,native-types
```

Use `scripts/test-native-types.sh` for the Docker Compose integration suite.
The Rust toolchain is pinned in `rust-toolchain.toml`.
