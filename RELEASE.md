# Releasing diesel-aip-160

Releases are automated with [Release Please](https://github.com/googleapis/release-please)
and [crates.io Trusted Publishing](https://crates.io/docs/trusted-publishing)
via [.github/workflows/release-please.yml](.github/workflows/release-please.yml).
Both workspace crates release together in lockstep under a single `vX.Y.Z` tag.

## How releases work

1. Merge conventional commits to `main`:
   - `fix:` bumps patch (`0.1.0` → `0.1.1`)
   - `feat:` bumps minor (`0.1.0` → `0.2.0`)
   - `feat!:` or `BREAKING CHANGE:` bumps minor while pre-1.0 (`bump-minor-pre-major: true`)
   - To request a specific version (such as promoting from `0.1.0-beta.8` to `0.1.0`, or later to `1.0.0`), include a `Release-As: X.Y.Z` footer in a commit message.
2. Release Please (configured with `"release-type": "simple"` because the `rust` strategy does not support `version.workspace = true` or virtual workspace roots) opens and maintains a release PR that updates:
   - `[workspace.package].version` in `Cargo.toml`
   - `diesel-aip-160-derive` dependency version in `diesel-aip-160/Cargo.toml`
   - `CHANGELOG.md`
   - Marked version pins in `diesel-aip-160/README.md`, `diesel-aip-160-derive/README.md`, and `docs/syntax-and-sql.md`
3. When the release PR is merged, Release Please creates the `vX.Y.Z` tag and GitHub Release, then the `publish` job publishes `diesel-aip-160-derive`, waits for crates.io index availability, and publishes `diesel-aip-160`. The workflow runs `cargo publish` without `--locked` because `Cargo.lock` is not updated by Release Please's `simple` strategy.

## One-time repository setup

- On **crates.io**, enable Trusted Publishing for both `diesel-aip-160-derive` and `diesel-aip-160` referencing:
  - Repository owner: `comradesharf`
  - Repository name: `diesel-aip-160`
  - Workflow filename: `release-please.yml`
- On **GitHub**, enable *Allow GitHub Actions to create and approve pull requests* under Repository Settings → Actions → General.

## Validate before merging a release PR

Run backend configurations separately because enabling multiple backends is unsupported.

```sh
cargo fmt --all -- --check
cargo clippy --workspace --locked --all-targets
cargo test --workspace --locked
cargo test --workspace --locked --all-targets --features sqlite-integration,native-types
cargo test --workspace --locked --all-targets --features mysql,native-types
cargo test --workspace --locked --all-targets --features postgres,native-types
cargo test --workspace --locked --doc --features postgres,native-types
cargo test --workspace --locked --doc --features mysql,native-types
cargo test --workspace --locked --doc --features sqlite-integration,native-types
for backend in sqlite-integration mysql postgres; do
  cargo clippy --workspace --locked --all-targets --features "$backend,native-types"
  RUSTDOCFLAGS="-D warnings" cargo doc --workspace --locked --no-deps --features "$backend,native-types"
done
./scripts/test-native-types.sh
```

The final command requires Docker and executes the native database tests.
Review any ignored tests separately; ordinary Cargo tests do not execute them.

## Manual publish fallback

If the automated publish job needs to be completed manually, publish the derive crate first so the runtime crate's versioned dependency can resolve on crates.io:

```sh
cargo publish -p diesel-aip-160-derive --locked --dry-run
cargo publish -p diesel-aip-160-derive --locked
cargo publish -p diesel-aip-160 --locked --dry-run
cargo publish -p diesel-aip-160 --locked
```
