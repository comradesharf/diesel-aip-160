# Full-Text Search and Ranking

Reference for PostgreSQL full-text search, prefix autocomplete, custom search adapters, and ranking signals.
See the [workspace README](../README.md) for a quick overview.

## Opt-in full-text search

Unconfigured models retain the existing escaped, case-insensitive substring
search. Field search (`title:diesel`) and global search (`diesel`) have separate
compiler hooks. The default global hook calls field search for every registered
searchable field and ORs the predicates. Thus it honors each field's search
configuration. A global adapter replaces this expansion entirely, even on a
model with no searchable fields.

Built-in full-text search currently supports **PostgreSQL only**. Enable the
`postgres` feature and opt individual `String` / `Option<String>` fields in:

```rust
# #[cfg(feature = "postgres")]
# mod example {

# pub fn run() -> diesel_aip_160::anyhow::Result<()> {
use diesel::prelude::*;
use diesel_aip_160::{Aip160Filter, Backend};
diesel::table! { articles (id) { id -> Integer, title -> Nullable<Text>, body -> Nullable<Text>, published -> Bool } }
#[derive(Aip160Filter)]
#[diesel(table_name = articles)]
struct Article {
    id: i32,
    #[aip160(search(postgres, configuration = "english"))]
    title: Option<String>,
    body: Option<String>,
    published: bool,
}
let predicate = Article::compile_filter(
    r#"title:"diesel engine" AND body:manual AND published=true AND id>=10"#
)?.unwrap();
let query = articles::table.filter(predicate).select(articles::id);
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

The complete compiling [PostgreSQL search example](https://docs.rs/crate/diesel-aip-160/latest/source/examples/postgres_search.rs)
adds a global adapter over a combined document and prints bound SQL:

```sh
cargo run -p diesel-aip-160 --example postgres_search --features postgres
```

The built-in predicate targets `to_tsvector('english'::regconfig, articles.title)`.
For an expression index, the application must create the **same expression and
configuration**. It does not search a separate vector automatically. Example
application-owned SQL (adapt names/types to your schema):

```sql
CREATE TABLE articles (
    id integer PRIMARY KEY, title text, body text, published boolean NOT NULL,
    document tsvector GENERATED ALWAYS AS (
        to_tsvector('english'::regconfig,
            coalesce(title, '') || ' ' || coalesce(body, ''))
    ) STORED
);
CREATE INDEX articles_title_fts ON articles USING GIN
    (to_tsvector('english'::regconfig, title));
CREATE INDEX articles_document_fts ON articles USING GIN (document);
```

To explicitly search an existing vector for a field, use
`#[aip160(search(postgres, configuration = "english", vector = articles::document))]`.
Declare that schema column as `search::postgres::TsVector` or
`Nullable<TsVector>`. The field itself remains a `String`/`Option<String>` with
ordinary comparisons and presence checks against its original column. The
`vector` target must belong to the model's table. The query configuration must
match the document's construction configuration; the compiler cannot verify
database setup. Static configuration names accept ASCII letters, digits,
underscores, and dots (for schema qualification).

PostgreSQL uses `plainto_tsquery` for exact terms and `phraseto_tsquery` for
phrases. A quoted multiword value means an ordered lexeme phrase,
including stop-word distances, rather than an exact byte substring. Stemming,
stop words, and tokenization follow the explicit configuration. Empty or
stop-word-only queries match no rows. User punctuation is processed as plain
text, without interpreting tsquery operators. The explicit trailing-wildcard
extension below selects prefix semantics before normalization.

Boolean filter grammar is unchanged: `title:"diesel engine"` is one phrase search;
`title:diesel engine` is a title term AND a separate global term. Both quote
styles supported by the parser set the phrase flag. AND, OR, NOT, grouping,
composite field arguments, implicit AND, and AIP-160's OR-before-AND precedence
are unchanged. Unconfigured fields still treat quoted multiword searches as
substrings.

Only search changes. Equality, inequality, ordering, wildcard equality, NULL
checks, `field:*`, and nontext containment retain their behavior. Unquoted
`field:null` stays on the comparison path (and remains invalid for nullable
text); quoted `field:"null"` searches text. Required text retains its previous
literal `field:null` behavior. Global `null` remains a search term; bare global
`*` is rejected as an empty prefix.
NULL search targets produce SQL NULL, also under NOT, so neither a search nor
its negation selects a NULL target. A global OR may still match another field.
Applications may deliberately build combined documents with `coalesce`, as
above, giving that document empty text for missing source columns.

### Prefix search and autocomplete (dialect extension)

A single **unquoted trailing `*` in search context** is an explicit extension of
this crate's AIP-160 dialect; it is not standard AIP-160 syntax:

| Filter | PostgreSQL search meaning |
| --- | --- |
| `long_name:sen*` | Every normalized query lexeme is a token prefix; matches Sentral. |
| `sen*` | OR the same prefix search across configured searchable fields. |
| `long_name:sentral` | Whole normalized token, with configuration-specific stemming. |
| `long_name:"Kuala Lumpur"` | Ordered lexeme phrase. |
| `long_name:*` | Existing presence check. |
| `long_name="sen*"` | Existing wildcard equality, independent of full-text search. |

Prefixes match lexeme beginnings, not arbitrary substrings: `sen*` does not match
`Presen`. Single-character prefixes such as `s*` and route codes such as `T7*`
are supported. A single letter can match many index entries, so an index-eligible
query may still be expensive or naturally favor a sequential scan.

Leading/interior/multiple wildcards (`*sen`, `s*n`, `sen**`), empty prefixes
(global `*`), and punctuation-only prefixes (`!!!*`) produce errors. Quoted
asterisks, including `"sen\*"`, remain literal phrase text; PostgreSQL's tokenizer
may discard the punctuation, but it never enables a prefix. Unquoted backslash
escapes are unsupported and rejected by the parser. Empty/punctuation-only exact
or phrase queries match no rows. Stop-word-only prefixes also match no rows.

Prefix capability is explicit. Built-in PostgreSQL text and stored-vector search
support it; ordinary substring fields and adapters without `SUPPORTS_PREFIX`
reject it. Default global prefix search requires **every participating field** to
support prefixes, otherwise compilation fails. Configure all searched text fields,
restrict autocomplete to a field, or supply a prefix-capable global adapter.
MySQL/SQLite have no built-in prefix adapter and never silently fall back to LIKE.

For arbitrary user text, use the typed API rather than constructing filter syntax:

```rust
# #[cfg(feature = "postgres")]
# fn demo() -> diesel_aip_160::anyhow::Result<()> {
use diesel_aip_160::{Aip160Filter, search::{autocomplete_field, SearchTerm}};
diesel::table! { routes (id) { id -> Integer, long_name -> Nullable<Text> } }
#[derive(Aip160Filter)]
#[diesel(table_name = routes)]
struct Route {
    #[aip160(search(postgres, configuration = "simple"))]
    long_name: Option<String>,
}
// "s" -> prefix("s"); "kuala sen" -> exact("kuala") AND prefix("sen").
if let Some(expression) = autocomplete_field("long_name", "kuala sen")? {
    let mut query = Route::compile_search(&expression)?;
    let order = query.ordering(&["relevance"])?;
    // Apply predicate, order, an id tie-breaker, then pagination with Diesel.
    let _ = (query.predicate, order);
}
let expression = SearchTerm::prefix("sen")?.field("long_name");
let _ = Route::compile_search(&expression)?;
# Ok(())
# }
```

`search::autocomplete(text)` builds global searches. Unicode whitespace separates
chunks; punctuation-only chunks are discarded. All retained chunks except the
last are exact, the last is prefix, joined with AND. Trailing whitespace does not
finalize a chunk. Empty/punctuation-only input returns `None` (applications choose
whether to show no suggestions or omit a filter). Quotes, backslashes, `*`, `OR`,
`NOT`, and filter/tsquery operators in these APIs are ordinary text. Case, Unicode,
and punctuation within a chunk are preserved, with no client-side folding,
stemming, or transliteration. PostgreSQL's configured tokenizer/dictionaries
normalize them; a chunk yielding multiple lexemes requires all of them (all
prefixes for the final chunk). Size and term-count limits match the parser.
`SearchTerm::exact`, `phrase`, `prefix`, `.field()`, and `.global()` also allow
explicit construction and Boolean composition using `parser::Expression`.

Prefix SQL leaves the indexed document expression exactly
`to_tsvector('simple'::regconfig, column)`. The bound query text is normalized by
`to_tsvector(configuration, $1)` in a row-independent scalar subquery. Its lexemes
are escaped for tsquery (doubling quotes and backslashes), suffixed with `:*`,
joined with AND, and cast directly to `tsquery`. The direct cast avoids applying
dictionaries twice to already normalized lexemes. No raw user text is SQL or
tsquery syntax. Matching and `ts_rank_cd` use this identical query construction;
exact, phrase, and prefix identities remain distinct during deduplication.
NULL targets remain SQL NULL under NOT; relevance NULL scores remain zero.

Keep the **index expression and configuration aligned**, including any schema
qualification, column choice, and stored-vector construction. This implementation
adds no coalesce, concatenation, or other wrapper to indexed text targets.
`EXPLAIN` tests use representative fixtures and assert GIN eligibility with
sequential scans discouraged; they do not require the planner to choose GIN on
tiny tables or broad terms and do not snapshot entire plans.

### Migrating search adapters and compilers

Search-only hooks now accept `&search::SearchTerm` instead of `&parser::Value`:
`SearchAdapter::{search, search_query}`, compiler field/global search hooks, and
`search::postgres::{text, vector, text_query, vector_query}`. Read `term.kind`
(`SearchKind::Exact`, `Phrase`, `Prefix`) instead of `value.quoted`. Comparison
adapters still receive `Value`; equality, wildcard equality, and presence dispatch
are unchanged. `Expression` gains `Search { field, term }`; exhaustive matches
must handle it. `search` is available even without a database feature.

Adapters implement `const SUPPORTS_PREFIX: bool = true` only when both matching
and ranked search honor prefixes. It defaults to false. Custom compilers implement
`supports_prefix(Some(field))` and, for custom global search, `supports_prefix(None)`.
Pass the term unchanged to built-in PostgreSQL helpers, or implement equivalent
bound, backend-aware semantics. Do not turn prefix input into substring matching.
Generic callers can use `compiler::compile_ast` / `compile_query_ast`; derived
models expose `compile_search(&Expression)` for ranked typed queries.

### Custom search adapters

`diesel_helpers::SearchAdapter<Table>` is independent of `FieldAdapter<Column>`.
It receives `&search::SearchTerm` with literal text and explicit semantics and returns
`anyhow::Result<Predicate<Table>>`, a typed, boxed Diesel boolean expression.
Use `#[aip160(search_adapter = MySearch)]` on a field, or
`#[aip160(global_search_adapter = CombinedDocument)]` on a model:

```rust
# #[cfg(feature = "postgres")]
# mod example {

# pub fn run() -> diesel_aip_160::anyhow::Result<()> {
use diesel_aip_160::{Aip160Filter, Predicate, SearchAdapter, CompiledQueryFilter};
use diesel_aip_160::search::{SearchTerm, postgres};
diesel::table! {
    use diesel::sql_types::*;
    use diesel_aip_160::search::postgres::TsVector;
    articles (id) { id -> Integer, document -> Nullable<TsVector> }
}
struct CombinedDocument;
impl SearchAdapter<articles::table> for CombinedDocument {
    const SUPPORTS_PREFIX: bool = true;
    fn search(value: &SearchTerm) -> diesel_aip_160::anyhow::Result<Predicate<articles::table>> {
        postgres::vector(articles::document, "english", value)
    }
    fn search_query(value: &SearchTerm) -> diesel_aip_160::anyhow::Result<CompiledQueryFilter<articles::table>> {
        postgres::vector_query(articles::document, "english", value)
    }
}
#[derive(Aip160Filter)]
#[diesel(table_name = articles)]
#[aip160(global_search_adapter = CombinedDocument)]
struct Article { id: i32 }
let query = Article::compile_query_filter("diesel")?.unwrap();
assert_eq!(query.signals.len(), 1);
# Ok(())
# }
# }
# fn main() -> diesel_aip_160::anyhow::Result<()> {
# #[cfg(feature = "postgres")]
# example::run()?;
# Ok(())
# }
```

Adapters can choose other registered targets or application-defined expressions
and query semantics. They must bind input and preserve SQL NULL behavior;
identifiers and SQL structure must come from trusted application code. Nullable
Diesel expressions can use `assume_not_null()` for the boxed Bool metadata; this
does not alter SQL NULL propagation. Search never passes through
`ComparisonOperator`, which continues to map `:` to equality for custom field
comparisons without a search adapter. Search adapters opt their field into
default global search, including fields also using `adapter = MyFieldAdapter`.
Unquoted `:*` and `:null` bypass field search adapters and retain comparison
validation. Built-in search cannot be combined with `adapter` or
`search_adapter`; `skip` cannot be combined with any adapter/search option.
Other field types require custom search adapters.

Custom adapters work on PostgreSQL, MySQL, and SQLite. Built-in `search(mysql, ...)`
and `search(sqlite, ...)` are rejected, as is a PostgreSQL search configuration
compiled with a different backend; explicit full-text requests never silently
fall back to substring matching. MySQL requires a suitable FULLTEXT index and
MATCH column list. SQLite FTS5 requires an FTS virtual table and MATCH target,
usually related to source rows through rowid. Implement those application-specific
targets in an adapter; binding query text does not neutralize the backend's own
query language, so adapters must define and validate their query semantics.

Official backend requirements:
[PostgreSQL query semantics](https://www.postgresql.org/docs/current/textsearch-controls.html),
[PostgreSQL tables and indexes](https://www.postgresql.org/docs/current/textsearch-tables.html),
[MySQL FULLTEXT/MATCH](https://dev.mysql.com/doc/refman/8.4/en/fulltext-natural-language.html),
and [SQLite FTS5](https://www.sqlite.org/fts5.html).
The compiler creates no migrations, indexes, or search documents and manages no
maintenance triggers. Ranking signals are opt-in; result ordering remains explicit.

## Ranking signals and ordering

`compile_filter()` remains unchanged. `compile_query_filter()` is opt-in and
returns `Option<ranking::CompiledQueryFilter<Table>>`: a `predicate` plus
`signals`. Empty input returns `None`. Parsing and validation use the same
compiler traversal and derived field registry. A predicate decides which rows
match; a signal describes a metric; an ordering policy selects metrics and their
priority. No ordering is applied automatically, including for filters that emit
signals. Filters without signals retain their existing predicates.

A search annotation such as
`#[aip160(search(postgres, configuration = "english"))]` emits a signal named
`relevance` with SQL type `Float`, preferred direction `Descending`, and operation
`postgres.full_text`. It uses `ts_rank_cd` with exactly the matching target,
configuration, and explicit query kind (plain exact, phrase, or normalized prefix). `vector = articles::document` also
ranks that stored vector. All user values are bound. Scores use
`COALESCE(..., 0.0::real)` so missing text scores zero rather than sorting first;
predicates still preserve SQL NULL, including under NOT. Default substring
search, equality, presence, and JSON containment emit no built-in signals.

Migrate a full-text query from:

```rust
# #[cfg(feature = "postgres")]
# mod example {
# use diesel::prelude::*;
# use diesel_aip_160::{Aip160Filter, Backend};
# diesel::table! { articles (id) { id -> Integer, title -> Nullable<Text>, body -> Nullable<Text>, published -> Bool } }
# #[derive(Aip160Filter)]
# #[diesel(table_name = articles)]
# struct Article {
#     id: i32,
#     #[aip160(search(postgres, configuration = "english"))]
#     title: Option<String>,
#     body: Option<String>,
#     published: bool,
# }
# pub fn run() -> diesel_aip_160::anyhow::Result<()> {
let predicate = Article::compile_filter("title:diesel")?.unwrap();
let query = articles::table.filter(predicate);
# let _ = query;
# Ok(())
# }
# }
# fn main() -> diesel_aip_160::anyhow::Result<()> {
# #[cfg(feature = "postgres")]
# example::run()?;
# Ok(())
# }
```

to explicit relevance ordering:

```rust
# #[cfg(feature = "postgres")]
# mod example {
# use diesel::prelude::*;
# use diesel_aip_160::{Aip160Filter, Backend};
# diesel::table! { articles (id) { id -> Integer, title -> Nullable<Text>, body -> Nullable<Text>, published -> Bool } }
# #[derive(Aip160Filter)]
# #[diesel(table_name = articles)]
# struct Article {
#     id: i32,
#     #[aip160(search(postgres, configuration = "english"))]
#     title: Option<String>,
#     body: Option<String>,
#     published: bool,
# }
# pub fn run() -> diesel_aip_160::anyhow::Result<()> {
let mut compiled = Article::compile_query_filter("title:diesel")?.unwrap();
let order = compiled.ordering(&["relevance"])?;
let query = articles::table
    .filter(compiled.predicate)
    .order(order)
    .then_order_by(articles::id) // Application-owned stable tie-breaker.
    .limit(20)
    .offset(40);
# let _ = query;
# Ok(())
# }
# }
# fn main() -> diesel_aip_160::anyhow::Result<()> {
# #[cfg(feature = "postgres")]
# example::run()?;
# Ok(())
# }
```

Signals expose `name`, `direction`, and `operation`; `sql_type()` reports the
immutable Diesel SQL type metadata. Applications
can inspect or consume the public `signals` vector and build their own ordering:

```rust
# #[cfg(feature = "postgres")]
# mod example {
# use diesel::prelude::*;
# use diesel_aip_160::{Aip160Filter, Backend};
# diesel::table! { articles (id) { id -> Integer, title -> Nullable<Text>, body -> Nullable<Text>, published -> Bool } }
# #[derive(Aip160Filter)]
# #[diesel(table_name = articles)]
# struct Article {
#     id: i32,
#     #[aip160(search(postgres, configuration = "english"))]
#     title: Option<String>,
#     body: Option<String>,
#     published: bool,
# }
# pub fn run() -> diesel_aip_160::anyhow::Result<()> {
let mut compiled = Article::compile_query_filter("title:diesel")?.unwrap();
let relevance = compiled.take_signal("relevance")?
    .into_expression::<diesel::sql_types::Float>()?;
let query = articles::table.filter(compiled.predicate)
    .order(relevance.desc()).then_order_by(articles::id).limit(20);
# let _ = query;
# Ok(())
# }
# }
# fn main() -> diesel_aip_160::anyhow::Result<()> {
# #[cfg(feature = "postgres")]
# example::run()?;
# Ok(())
# }
```

The SQL type must match exactly; `into_expression` returns an error for a
mismatch. No SQL casts or numeric conversions are added. `ordering(&["name"])`
selects one metric; `ordering(&["distance", "relevance"])` orders by ascending
distance first, then descending relevance. Each uses the signal's preferred
direction. Empty policies, repeated policy names, missing names, and ambiguous
signal names are errors; invalid policies do not consume signals. Signals with
the same name from custom operations remain independent and must be resolved
by the application (for example, select a contribution from `signals` or rename
it before building the policy). A custom adapter that reuses an already compiled
composite score returns that score as an independent metric; it is not treated
as a single raw full-text leaf or silently combined with another compiler's
`relevance` signal.

### Ranking SQL

For `title:diesel`, selecting `relevance` and appending an ID tie-breaker
produces this PostgreSQL query shape. Query text is bound separately where the
predicate and ranking expression appear; it is never inserted into SQL:

```sql
SELECT articles.id
FROM articles
WHERE to_tsvector('english'::regconfig, articles.title)
      @@ plainto_tsquery('english'::regconfig, $1)
ORDER BY COALESCE(ts_rank_cd(
    to_tsvector('english'::regconfig, articles.title),
    plainto_tsquery('english'::regconfig, $2)
), 0.0::real) DESC, articles.id ASC
LIMIT $3 OFFSET $4;
-- binds: ["diesel", "diesel", 20, 40]
```

Quoted `title:"diesel engine"` uses `phraseto_tsquery` in both expressions.
Stored-vector search uses `articles.document` in both places instead of
`to_tsvector(...)`. Multiple distinct positive searches produce
`GREATEST(COALESCE(ts_rank_cd(...), 0.0::real), ...)`; repeated identical searches
are removed before SQL generation. This is a strongest-match score with no
term/field coverage bonus.

The distance/label example below has this portable ordering shape:

```sql
SELECT places.id, places.label
FROM places
WHERE places.id >= $1
ORDER BY abs(places.id - $2) ASC, places.label DESC, places.id ASC
LIMIT $3 OFFSET $4;
-- binds: [0, 7, 20, 40]
```

PostgreSQL uses numbered placeholders; MySQL and SQLite use `?`. The generic
ordering layer adds directions and priorities; metric SQL comes from the typed
adapter expression. No user-defined SQL renderer is required.

### Boolean policy

- AND and OR concatenate leaf contributions. They do not infer a common scale,
  combine unrelated metrics, or gate signals by the truth of a branch.
- Signals from **unmatched OR branches contribute**, as do signals inside a
  failed AND branch when another OR branch admits the row. This avoids imposing
  text-specific zero/fallback rules on distance, similarity, or other adapters.
  A custom metric may itself include a typed conditional expression if needed.
- NOT toggles signal polarity; odd negation drops contributions and double
  negation restores them. Parenthesized restrictions such as
  `title:(diesel OR NOT engine)` follow the same rule. Predicate truth semantics
  and SQL three-valued logic are unchanged.
- The built-in text policy alone takes the maximum positive full-text score as one
  `relevance` signal. It deduplicates identical target/configuration/literal/
  search-kind contributions, including global/field overlap and fields sharing a
  stored vector. Distinct contributions use `GREATEST`, so equivalent quoted,
  case-folded, or stemmed queries cannot inflate the score even when their
  literal spellings differ. This strongest-match policy also avoids rewarding
  repeated matches across fields; it does not add term/field coverage bonuses.
  Negative terms never boost relevance.
- Default global search expands the registered searchable fields and collects
  their signals, retaining each field's configuration. An explicit global
  adapter replaces that expansion and owns its scoring policy.

### Custom metrics

Existing `SearchAdapter::search` and `FieldAdapter::compare` implementations
continue to work unchanged and emit no signals. Override `search_query` or
`compare_query` to return `compiler::QueryFilter { predicate, signals }`.
`RankingSignal::new` accepts a typed nonaggregate Diesel expression on the
model's table. Different signals can use different SQL types, including custom
SQL types; no `QueryFragment` implementation is required from applications.
Adapters must bind values and define their metric's NULL handling and meaning
on rows that do not satisfy that leaf.

For example, a one-dimensional distance adapter can use ordinary integer
expressions, with no spatial extension:

```rust
# #[cfg(any(feature = "sqlite", feature = "mysql", feature = "postgres"))]
# mod example {

# pub fn run() -> diesel_aip_160::anyhow::Result<()> {
use diesel::prelude::*;
use diesel_aip_160::{Aip160Filter, CompiledQueryFilter, Direction, Predicate,
    QueryFilter, RankingSignal, SearchAdapter, search::SearchTerm};
diesel::table! { places (id) { id -> Integer, label -> Text } }
diesel::define_sql_function! {
    fn abs(value: diesel::sql_types::Integer) -> diesel::sql_types::Integer;
}
struct Distance;
impl SearchAdapter<places::table> for Distance {
    fn search(_: &SearchTerm) -> diesel_aip_160::anyhow::Result<Predicate<places::table>> {
        Ok(Box::new(places::id.ge(0)))
    }
    fn search_query(value: &SearchTerm) -> diesel_aip_160::anyhow::Result<CompiledQueryFilter<places::table>> {
        let center: i32 = value.text.parse()?;
        Ok(QueryFilter {
            predicate: Self::search(value)?,
            signals: vec![
                RankingSignal::new("distance", abs(places::id - center),
                    Direction::Ascending, "demo.distance"),
                RankingSignal::new("label", places::label,
                    Direction::Descending, "demo.label"),
            ],
        })
    }
}
#[derive(Aip160Filter)]
#[diesel(table_name = places)]
#[aip160(global_search_adapter = Distance)]
struct Place { id: i32 }
let mut compiled = Place::compile_query_filter("7")?.unwrap();
let order = compiled.ordering(&["distance", "label"])?;
let query = places::table.filter(compiled.predicate)
    .order(order).then_order_by(places::id).limit(20).offset(40);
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

A caller selects `ordering(&["distance"])`, or prioritizes several independent
metrics, and appends its own ID tie-breaker before limit/offset. See
[the generic adapter tests](https://docs.rs/crate/diesel-aip-160/latest/source/tests/ranking_adapters.rs) for a
compiling distance/priority example and SQLite execution, and
[the PostgreSQL search example](https://docs.rs/crate/diesel-aip-160/latest/source/examples/postgres_search.rs) for
full-text migration and a ranked global stored-vector adapter.

Fuzzy matching, geographic distance, vector similarity, and time proximity can
use these adapter hooks; production implementations are not supplied. Weighted
combinations, normalization, automatic explicit-user-order reconciliation,
pagination policy, and stable tie-breakers are outside this API. PostgreSQL
built-ins require the `postgres` feature; custom metrics work on each backend.
For non-Diesel compilers, `compiler::QueryFilterCompiler` provides the same
opt-in hooks with an application-chosen signal type and finalization policy;
`compiler::compile_query` reuses `Aip160FilterCompiler` dispatch.
