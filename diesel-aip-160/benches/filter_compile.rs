use diesel_aip_160::Aip160Filter;
use diesel_aip_160::diesel;
use std::hint::black_box;
use std::time::Instant;

diesel::table! {
    users (id) {
        id -> Integer,
        name -> Text,
        bio -> Nullable<Text>,
        status -> Text,
        age -> Integer,
    }
}

#[derive(Aip160Filter)]
#[diesel(table_name = users)]
#[allow(dead_code)]
struct User {
    id: i32,
    name: String,
    bio: Option<String>,
    status: String,
    age: i32,
}

fn bench<F, R>(name: &str, warmup: usize, iterations: usize, samples: usize, mut f: F)
where
    F: FnMut() -> R,
{
    for _ in 0..warmup {
        black_box(f());
    }
    let mut times_ns = Vec::with_capacity(samples);
    for _ in 0..samples {
        let start = Instant::now();
        for _ in 0..iterations {
            black_box(f());
        }
        let elapsed = start.elapsed().as_nanos() as f64 / iterations as f64;
        times_ns.push(elapsed);
    }
    times_ns.sort_by(|a, b| a.total_cmp(b));
    let median = times_ns[samples / 2];
    let p95 = times_ns[(samples * 95) / 100];
    let ops_per_sec = 1_000_000_000.0 / median;
    println!(
        "{name:<36} median={median:>8.1} ns/op  p95={p95:>8.1} ns/op  ({ops_per_sec:>10.0} ops/s)"
    );
}

fn main() {
    let warmup = 500;
    let iterations = 5_000;
    let samples = 21;

    println!("=== diesel-aip-160 filter_compile benchmark (after) ===");
    bench("simple_eq", warmup, iterations, samples, || {
        User::compile_filter(black_box(r#"name = "Alice""#)).unwrap()
    });
    bench("compound_bool", warmup, iterations, samples, || {
        User::compile_filter(black_box(
            r#"name = "Alice" AND (age >= 21 OR status = "active")"#,
        ))
        .unwrap()
    });
    bench("search_and_global", warmup, iterations, samples, || {
        User::compile_filter(black_box("name:diesel AND engine")).unwrap()
    });
    bench("composite_arg", warmup, iterations, samples, || {
        User::compile_filter(black_box("name = (alice OR bob OR carol)")).unwrap()
    });
    bench("query_filter", warmup, iterations, samples, || {
        User::compile_query_filter(black_box("name:diesel AND age >= 21")).unwrap()
    });
    bench("fn_builtin_predicate", warmup, iterations, samples, || {
        User::compile_filter(black_box(
            r#"starts_with(name, "Al") AND contains(bio, "rust")"#,
        ))
        .unwrap()
    });
    bench("fn_builtin_transform", warmup, iterations, samples, || {
        User::compile_filter(black_box(
            r#"lower(name) = lower("Alice") AND length(name) >= 3"#,
        ))
        .unwrap()
    });
    bench("fn_builtin_composite", warmup, iterations, samples, || {
        User::compile_filter(black_box("lower(name) = (alice OR bob OR carol)")).unwrap()
    });
}
