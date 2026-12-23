//! Integration tests for built-in and custom AIP-160 filter functions across all backends.
#![cfg(any(feature = "postgres", feature = "mysql", feature = "sqlite"))]

use diesel::prelude::*;
use diesel_aip_160::{
    Aip160Filter,
    anyhow::{Result, bail, ensure},
    compiler::QueryFilter,
    diesel_helpers::{Backend, FieldAdapter, FunctionAdapter, Predicate},
    parser::{Argument, Comparable, Comparator, Value},
    ranking::{CompiledQueryFilter, Direction, RankingSignal},
};

diesel::table! {
    users (id) {
        id -> Integer,
        name -> Text,
        bio -> Nullable<Text>,
        tag -> Text,
        age -> Integer,
    }
}

struct TagAdapter;
impl FieldAdapter<users::tag> for TagAdapter {
    fn compare(
        column: users::tag,
        _operator: diesel_aip_160::compiler::ComparisonOperator,
        value: &Value,
    ) -> Result<Predicate<users::table>> {
        Ok(Box::new(column.eq(value.text.clone())))
    }
}

struct CustomFunctions;
impl FunctionAdapter<users::table> for CustomFunctions {
    fn call(name: &str, arguments: &[Argument]) -> Result<Option<Predicate<users::table>>> {
        match name {
            "is_adult" => {
                ensure!(arguments.is_empty(), "is_adult() takes no arguments");
                Ok(Some(Box::new(users::age.ge(18))))
            }
            "contains" => {
                // Override built-in `contains` with an exact equality on `name` for testing precedence.
                if let [
                    Argument::Comparable(Comparable::Member(f)),
                    Argument::Comparable(Comparable::Member(v)),
                ] = arguments
                    && f.len() == 1
                    && f[0].text == "override_me"
                {
                    return Ok(Some(Box::new(users::name.eq(v[0].text.clone()))));
                }
                // Fall through to built-in `contains`.
                Ok(None)
            }
            "bad_fn" => bail!("adapter rejected bad_fn"),
            _ => Ok(None),
        }
    }

    fn call_query(
        name: &str,
        arguments: &[Argument],
    ) -> Result<Option<CompiledQueryFilter<users::table>>> {
        if name == "is_adult" {
            ensure!(arguments.is_empty(), "is_adult() takes no arguments");
            return Ok(Some(QueryFilter {
                predicate: Box::new(users::age.ge(18)),
                signals: vec![RankingSignal::new(
                    "adult_age",
                    users::age,
                    Direction::Descending,
                    "custom.is_adult",
                )],
            }));
        }
        Self::call(name, arguments).map(|p| p.map(QueryFilter::predicate))
    }

    fn compare(
        name: &str,
        arguments: &[Argument],
        operator: Comparator,
        value: &Argument,
    ) -> Result<Option<Predicate<users::table>>> {
        if name == "age_plus" {
            ensure!(arguments.len() == 1, "age_plus() takes 1 integer argument");
            let Argument::Comparable(Comparable::Member(offset_parts)) = &arguments[0] else {
                bail!("age_plus() requires an integer literal");
            };
            let offset: i32 = offset_parts[0].text.parse()?;
            let Argument::Comparable(Comparable::Member(rhs_parts)) = value else {
                bail!("age_plus() comparison requires an integer literal");
            };
            let rhs: i32 = rhs_parts[0].text.parse()?;
            let target = rhs - offset;
            let pred: Predicate<users::table> = match operator {
                Comparator::Equal => Box::new(users::age.eq(target)),
                Comparator::GreaterThan => Box::new(users::age.gt(target)),
                Comparator::GreaterThanOrEqual => Box::new(users::age.ge(target)),
                Comparator::LessThan => Box::new(users::age.lt(target)),
                Comparator::LessThanOrEqual => Box::new(users::age.le(target)),
                _ => bail!("unsupported operator for age_plus()"),
            };
            return Ok(Some(pred));
        }
        Ok(None)
    }

    fn field_compare(
        field: &str,
        operator: Comparator,
        name: &str,
        arguments: &[Argument],
    ) -> Result<Option<Predicate<users::table>>> {
        if field == "age" && name == "double" {
            ensure!(arguments.len() == 1, "double() takes 1 integer argument");
            let Argument::Comparable(Comparable::Member(parts)) = &arguments[0] else {
                bail!("double() requires an integer literal");
            };
            let n: i32 = parts[0].text.parse()?;
            let target = n * 2;
            let pred: Predicate<users::table> = match operator {
                Comparator::Equal => Box::new(users::age.eq(target)),
                Comparator::GreaterThanOrEqual => Box::new(users::age.ge(target)),
                _ => bail!("unsupported operator for double()"),
            };
            return Ok(Some(pred));
        }
        Ok(None)
    }
}

#[derive(Aip160Filter)]
#[diesel(table_name = users)]
#[aip160(function_adapter = CustomFunctions)]
#[allow(dead_code)]
struct User {
    id: i32,
    name: String,
    bio: Option<String>,
    #[aip160(adapter = TagAdapter)]
    tag: String,
    age: i32,
}

#[derive(Aip160Filter)]
#[diesel(table_name = users)]
#[allow(dead_code)]
struct PlainUser {
    id: i32,
    name: String,
    bio: Option<String>,
    #[aip160(skip)]
    tag: String,
    age: i32,
}

fn col(name: &str) -> String {
    #[cfg(feature = "postgres")]
    {
        format!(r#""users"."{name}""#)
    }
    #[cfg(not(feature = "postgres"))]
    {
        format!("`users`.`{name}`")
    }
}

fn bind(idx: usize) -> String {
    #[cfg(feature = "postgres")]
    {
        format!("${idx}")
    }
    #[cfg(not(feature = "postgres"))]
    {
        let _ = idx;
        "?".to_owned()
    }
}

fn length_fn() -> &'static str {
    #[cfg(feature = "mysql")]
    {
        "CHAR_LENGTH"
    }
    #[cfg(not(feature = "mysql"))]
    {
        "length"
    }
}

fn sql(filter: &str) -> String {
    let pred = User::compile_filter(filter).unwrap().unwrap();
    diesel::debug_query::<Backend, _>(&users::table.filter(pred)).to_string()
}

#[test]
fn builtin_predicate_functions_generate_escaped_ilike() {
    let s = sql(r#"starts_with(name, "Al%")"#);
    assert!(
        s.contains(&format!(
            "lower({}) LIKE lower({}) ESCAPE {}",
            col("name"),
            bind(1),
            bind(2)
        )),
        "{s}"
    );
    assert!(s.contains(r#"Al\\%%"#), "{s}");

    let s = sql(r#"ends_with(name, "_ce")"#);
    assert!(
        s.contains(&format!(
            "lower({}) LIKE lower({}) ESCAPE {}",
            col("name"),
            bind(1),
            bind(2)
        )),
        "{s}"
    );
    assert!(s.contains(r#"%\\_ce"#), "{s}");

    let s = sql(r#"contains(bio, "a\\b")"#);
    assert!(
        s.contains(&format!(
            "lower({}) LIKE lower({}) ESCAPE {}",
            col("bio"),
            bind(1),
            bind(2)
        )),
        "{s}"
    );
    assert!(s.contains(r#"%a\\\\b%"#), "{s}");
}

#[test]
fn builtin_transform_functions_and_nulls() {
    let s = sql(r#"lower(name) = "Alice""#);
    assert!(
        s.contains(&format!("lower({}) = {}", col("name"), bind(1))),
        "{s}"
    );

    let s = sql(r#"lower(name) = lower("Alice")"#);
    assert!(
        s.contains(&format!("lower({}) = lower({})", col("name"), bind(1))),
        "{s}"
    );

    let s = sql(r#"upper(name) != upper("Bob")"#);
    assert!(
        s.contains(&format!("upper({}) != upper({})", col("name"), bind(1))),
        "{s}"
    );

    let s = sql(r#"name = lower("Alice")"#);
    assert!(
        s.contains(&format!("{} = lower({})", col("name"), bind(1))),
        "{s}"
    );

    let s = sql("length(name) >= 5");
    assert!(
        s.contains(&format!("{}({}) >= {}", length_fn(), col("name"), bind(1))),
        "{s}"
    );

    let s = sql("lower(bio) = null");
    assert!(s.contains(&format!("{} IS NULL", col("bio"))), "{s}");

    let s = sql("length(bio) != null");
    assert!(s.contains(&format!("{} IS NOT NULL", col("bio"))), "{s}");

    let s = sql("lower(name) = (alice OR bob)");
    assert!(
        s.contains(&format!(
            "(lower({}) = {}) OR (lower({}) = {})",
            col("name"),
            bind(1),
            col("name"),
            bind(2)
        )),
        "{s}"
    );
}

#[test]
fn builtin_rejects_invalid_fields_and_arguments() {
    for bad in [
        "starts_with(age, '1')",
        "starts_with(tag, 'a')",
        "starts_with(unknown, 'a')",
        "lower(age) = 1",
        "length(name) = '5'",
        "length(name):5",
        "length(name) = null",
        "starts_with(name)",
        "lower(name, bio) = 'a'",
        "name = length('abc')",
    ] {
        assert!(User::compile_filter(bad).is_err(), "expected error: {bad}");
    }
    assert!(PlainUser::compile_filter("starts_with(tag, 'a')").is_err());
    assert!(PlainUser::compile_filter("is_adult()").is_err());
}

#[test]
fn custom_function_adapter_positions_precedence_and_fallthrough() {
    let s = sql("is_adult()");
    assert!(s.contains(&format!("{} >= {}", col("age"), bind(1))), "{s}");

    let s = sql("age_plus(5) >= 20");
    assert!(s.contains(&format!("{} >= {}", col("age"), bind(1))), "{s}");

    let s = sql("age = double(10)");
    assert!(s.contains(&format!("{} = {}", col("age"), bind(1))), "{s}");

    let s = sql("age_plus(5) = (20 OR 25)");
    assert!(
        s.contains(&format!(
            "({} = {}) OR ({} = {})",
            col("age"),
            bind(1),
            col("age"),
            bind(2)
        )),
        "{s}"
    );

    // Adapter overrides built-in `contains` for `override_me`, falls through otherwise.
    let s = sql(r#"contains(override_me, "Alice")"#);
    assert!(s.contains(&format!("{} = {}", col("name"), bind(1))), "{s}");
    let s = sql(r#"contains(name, "Ali")"#);
    assert!(
        s.contains(&format!(
            "lower({}) LIKE lower({}) ESCAPE {}",
            col("name"),
            bind(1),
            bind(2)
        )),
        "{s}"
    );

    // Adapter Err short-circuits immediately.
    let err = User::compile_filter("bad_fn()").err().unwrap().to_string();
    assert!(err.contains("adapter rejected bad_fn"), "{err}");
}

#[test]
fn query_filter_collects_and_negates_function_signals() {
    let compiled = User::compile_query_filter("is_adult()").unwrap().unwrap();
    assert_eq!(compiled.signals.len(), 1);
    assert_eq!(compiled.signals[0].name, "adult_age");

    let negated = User::compile_query_filter("NOT is_adult()")
        .unwrap()
        .unwrap();
    assert!(negated.signals.is_empty());

    let double = User::compile_query_filter("NOT (NOT is_adult())")
        .unwrap()
        .unwrap();
    assert_eq!(double.signals.len(), 1);
}

#[cfg(any(
    feature = "sqlite-integration",
    feature = "postgres-integration",
    feature = "mysql-integration"
))]
macro_rules! assert_executes {
    ($conn:expr) => {{
        let mut ids = |filter: &str| -> Vec<i32> {
            let pred = User::compile_filter(filter).unwrap().unwrap();
            users::table
                .filter(pred)
                .select(users::id)
                .order(users::id.asc())
                .load::<i32>($conn)
                .unwrap()
        };

        assert_eq!(ids(r#"starts_with(name, "al_")"#), vec![3]);
        assert_eq!(ids(r#"ends_with(name, "ICE")"#), vec![1, 3]);
        assert_eq!(ids(r#"contains(bio, "50%")"#), vec![3]);
        assert_eq!(ids(r#"NOT contains(bio, "rust")"#), vec![3, 4]);
        assert_eq!(ids(r#"lower(name) = "alice""#), vec![1]);
        assert_eq!(ids(r#"lower(name) = lower("ALICE")"#), vec![1]);
        assert_eq!(ids(r#"name = lower("BOB")"#), vec![2]);
        assert_eq!(ids(r#"length(name) = 3"#), vec![2]);
        assert_eq!(ids(r#"length(name) = 4"#), vec![4]);
        assert_eq!(ids(r#"length(name) >= 5"#), vec![1, 3]);
        assert_eq!(ids("lower(bio) = null"), vec![2]);
        assert_eq!(ids("is_adult()"), vec![1, 3, 4]);
        assert_eq!(ids("age_plus(5) = 30"), vec![3]);
        assert_eq!(ids("age = double(15)"), vec![1]);
    }};
}

#[cfg(feature = "sqlite-integration")]
#[test]
fn sqlite_executes_builtin_and_custom_functions() {
    let mut conn = SqliteConnection::establish(":memory:").unwrap();
    diesel::sql_query(
        "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL, bio TEXT, tag TEXT NOT NULL, age INTEGER NOT NULL)",
    )
    .execute(&mut conn)
    .unwrap();
    diesel::sql_query(
        "INSERT INTO users VALUES (1, 'Alice', 'Loves Rust', 'core', 30), (2, 'bob', NULL, 'web', 16), (3, 'Al_ice', '50% faster', 'core', 25), (4, 'café', 'warm', 'web', 20)",
    )
    .execute(&mut conn)
    .unwrap();

    assert_executes!(&mut conn);
}

#[cfg(feature = "postgres-integration")]
#[test]
#[ignore = "requires AIP160_TEST_DATABASE_URL"]
fn postgres_executes_builtin_and_custom_functions() {
    let url = std::env::var("AIP160_TEST_DATABASE_URL").expect("AIP160_TEST_DATABASE_URL");
    let mut conn = PgConnection::establish(&url).unwrap();
    diesel::sql_query(
        "CREATE TEMPORARY TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL, bio TEXT, tag TEXT NOT NULL, age INTEGER NOT NULL)",
    )
    .execute(&mut conn)
    .unwrap();
    diesel::sql_query(
        "INSERT INTO users VALUES (1, 'Alice', 'Loves Rust', 'core', 30), (2, 'bob', NULL, 'web', 16), (3, 'Al_ice', '50% faster', 'core', 25), (4, 'café', 'warm', 'web', 20)",
    )
    .execute(&mut conn)
    .unwrap();

    assert_executes!(&mut conn);
}

#[cfg(feature = "mysql-integration")]
#[test]
#[ignore = "requires AIP160_MYSQL_DATABASE_URL"]
fn mysql_executes_builtin_and_custom_functions() {
    let url = std::env::var("AIP160_MYSQL_DATABASE_URL").expect("AIP160_MYSQL_DATABASE_URL");
    let mut conn = MysqlConnection::establish(&url).unwrap();
    diesel::sql_query(
        "CREATE TEMPORARY TABLE users (id INTEGER PRIMARY KEY, name VARCHAR(255) NOT NULL, bio TEXT, tag VARCHAR(255) NOT NULL, age INTEGER NOT NULL)",
    )
    .execute(&mut conn)
    .unwrap();
    diesel::sql_query(
        "INSERT INTO users VALUES (1, 'Alice', 'Loves Rust', 'core', 30), (2, 'bob', NULL, 'web', 16), (3, 'Al_ice', '50% faster', 'core', 25), (4, 'café', 'warm', 'web', 20)",
    )
    .execute(&mut conn)
    .unwrap();

    assert_executes!(&mut conn);
}
