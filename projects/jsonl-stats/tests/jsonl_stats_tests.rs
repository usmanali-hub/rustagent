use std::io::Cursor;

use jsonl_stats::{analyze, to_json, Config, Report, WhereFilter};

fn run(input: &str, config: &Config) -> Report {
    analyze(Cursor::new(input.as_bytes()), config).expect("in-memory read cannot fail")
}

fn fields_config(fields: &[&str]) -> Config {
    Config {
        numeric_fields: fields.iter().map(|s| s.to_string()).collect(),
        ..Config::default()
    }
}

fn assert_close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-9,
        "expected {expected}, got {actual}"
    );
}

#[test]
fn stats_match_hand_computed_values() {
    // Values 1..=10. Percentiles by linear interpolation between closest
    // ranks (rank = p/100 * (n-1)):
    //   p50: rank 4.5  -> between 5 and 6  -> 5.5
    //   p95: rank 8.55 -> between 9 and 10 -> 9.55
    //   p99: rank 8.91 -> between 9 and 10 -> 9.91
    let input: String = (1..=10).map(|i| format!("{{\"x\": {i}}}\n")).collect();
    let report = run(&input, &fields_config(&["x"]));
    assert_eq!(report.total_lines, 10);
    assert_eq!(report.records, 10);
    assert_eq!(report.matched, 10);
    let s = report.fields[0].stats.as_ref().expect("stats present");
    assert_eq!(s.count, 10);
    assert_close(s.min, 1.0);
    assert_close(s.max, 10.0);
    assert_close(s.sum, 55.0);
    assert_close(s.mean, 5.5);
    assert_close(s.p50, 5.5);
    assert_close(s.p95, 9.55);
    assert_close(s.p99, 9.91);
}

#[test]
fn percentiles_on_four_values() {
    // [10, 20, 30, 40]: p50 rank 1.5 -> 25; p95 rank 2.85 -> 38.5;
    // p99 rank 2.97 -> 39.7.
    let input = "{\"x\": 40}\n{\"x\": 10}\n{\"x\": 30}\n{\"x\": 20}\n";
    let report = run(input, &fields_config(&["x"]));
    let s = report.fields[0].stats.as_ref().unwrap();
    assert_close(s.p50, 25.0);
    assert_close(s.p95, 38.5);
    assert_close(s.p99, 39.7);
    assert_close(s.mean, 25.0);
}

#[test]
fn single_value_percentiles_equal_the_value() {
    let report = run("{\"x\": 7.5}\n", &fields_config(&["x"]));
    let s = report.fields[0].stats.as_ref().unwrap();
    assert_eq!(s.count, 1);
    assert_close(s.p50, 7.5);
    assert_close(s.p95, 7.5);
    assert_close(s.p99, 7.5);
    assert_close(s.min, 7.5);
    assert_close(s.max, 7.5);
}

#[test]
fn malformed_lines_are_counted_not_fatal() {
    let input = "{\"x\": 1}\nnot json\n{\"x\": 2}\n{\"x\": \n\n{\"x\": 3}\n";
    let report = run(input, &fields_config(&["x"]));
    assert_eq!(report.total_lines, 6);
    assert_eq!(report.malformed_lines, 2);
    assert_eq!(report.blank_lines, 1);
    assert_eq!(report.records, 3);
    let s = report.fields[0].stats.as_ref().unwrap();
    assert_eq!(s.count, 3);
    assert_close(s.sum, 6.0);
}

#[test]
fn missing_and_non_numeric_fields_are_counted_separately() {
    let input = "\
{\"x\": 1}
{\"y\": 2}
{\"x\": \"high\"}
{\"x\": null}
{\"x\": true}
{\"x\": 3}
";
    let report = run(input, &fields_config(&["x"]));
    let f = &report.fields[0];
    assert_eq!(f.missing, 1);
    assert_eq!(f.non_numeric, 3);
    let s = f.stats.as_ref().unwrap();
    assert_eq!(s.count, 2);
    assert_close(s.mean, 2.0);
}

#[test]
fn field_absent_everywhere_reports_no_stats() {
    let report = run("{\"y\": 1}\n{\"y\": 2}\n", &fields_config(&["x"]));
    let f = &report.fields[0];
    assert_eq!(f.missing, 2);
    assert!(f.stats.is_none());
    let v = to_json(&report);
    assert_eq!(v["fields"][0]["count"], 0);
    assert!(v["fields"][0]["mean"].is_null());
}

#[test]
fn nested_field_paths_and_array_indices() {
    let input = "\
{\"a\": {\"b\": {\"c\": 10}}, \"items\": [{\"price\": 5}]}
{\"a\": {\"b\": {\"c\": 20}}, \"items\": [{\"price\": 15}]}
{\"a\": {\"b\": {}}}
";
    let report = run(input, &fields_config(&["a.b.c", "items.0.price"]));
    let abc = report.fields[0].stats.as_ref().unwrap();
    assert_eq!(abc.count, 2);
    assert_close(abc.mean, 15.0);
    assert_eq!(report.fields[0].missing, 1);
    let price = report.fields[1].stats.as_ref().unwrap();
    assert_eq!(price.count, 2);
    assert_close(price.sum, 20.0);
}

#[test]
fn where_filter_string_numeric_and_nested() {
    let input = "\
{\"service\": \"api\", \"status\": 200, \"x\": 1, \"user\": {\"tier\": \"pro\"}}
{\"service\": \"web\", \"status\": 200, \"x\": 2, \"user\": {\"tier\": \"pro\"}}
{\"service\": \"api\", \"status\": 500, \"x\": 4, \"user\": {\"tier\": \"free\"}}
{\"service\": \"api\", \"status\": 200, \"x\": 8, \"user\": {\"tier\": \"pro\"}}
";
    let mut config = fields_config(&["x"]);
    config.filters = vec![
        WhereFilter::parse("service=api").unwrap(),
        WhereFilter::parse("status=200").unwrap(),
        WhereFilter::parse("user.tier=pro").unwrap(),
    ];
    let report = run(input, &config);
    assert_eq!(report.records, 4);
    assert_eq!(report.matched, 2);
    assert_eq!(report.filtered_out, 2);
    let s = report.fields[0].stats.as_ref().unwrap();
    assert_eq!(s.count, 2);
    assert_close(s.sum, 9.0);
}

#[test]
fn where_filter_rejects_bad_specs_and_never_matches_missing_keys() {
    assert!(WhereFilter::parse("noequals").is_err());
    assert!(WhereFilter::parse("=value").is_err());
    let mut config = fields_config(&["x"]);
    config.filters = vec![WhereFilter::parse("ghost=1").unwrap()];
    let report = run("{\"x\": 1}\n", &config);
    assert_eq!(report.matched, 0);
    assert_eq!(report.filtered_out, 1);
}

#[test]
fn empty_and_blank_only_files() {
    let report = run("", &fields_config(&["x"]));
    assert_eq!(report.total_lines, 0);
    assert_eq!(report.records, 0);
    assert!(report.fields[0].stats.is_none());

    let report = run("\n\n  \n", &fields_config(&["x"]));
    assert_eq!(report.total_lines, 3);
    assert_eq!(report.blank_lines, 3);
    assert_eq!(report.records, 0);
}

#[test]
fn non_object_lines_are_records_with_missing_fields() {
    let input = "[1, 2]\n42\n\"text\"\ntrue\n{\"x\": 5}\n";
    let report = run(input, &fields_config(&["x"]));
    assert_eq!(report.records, 5);
    assert_eq!(report.malformed_lines, 0);
    assert_eq!(report.fields[0].missing, 4);
    let s = report.fields[0].stats.as_ref().unwrap();
    assert_eq!(s.count, 1);
    assert_close(s.mean, 5.0);
}

#[test]
fn top_orders_by_count_then_value_and_limits_to_ten() {
    let mut config = Config::default();
    config.top_fields = vec!["svc".to_string()];
    let input = "\
{\"svc\": \"b\"}
{\"svc\": \"a\"}
{\"svc\": \"b\"}
{\"svc\": \"a\"}
{\"svc\": \"c\"}
{\"svc\": \"a\"}
{\"svc\": \"b\"}
{\"other\": 1}
{\"svc\": 42}
";
    let report = run(input, &config);
    let t = &report.tops[0];
    assert_eq!(t.missing, 1);
    assert_eq!(t.non_string, 1);
    assert_eq!(t.distinct, 3);
    // a and b tie at 3; alphabetical order breaks the tie.
    assert_eq!(
        t.top,
        vec![
            ("a".to_string(), 3),
            ("b".to_string(), 3),
            ("c".to_string(), 1),
        ]
    );

    // 12 distinct values once each: only 10 come back, alphabetical.
    let input: String = (0..12)
        .map(|i| format!("{{\"svc\": \"v{i:02}\"}}\n"))
        .collect();
    let report = run(&input, &config);
    let t = &report.tops[0];
    assert_eq!(t.distinct, 12);
    assert_eq!(t.top.len(), 10);
    assert_eq!(t.top[0].0, "v00");
    assert_eq!(t.top[9].0, "v09");
}

#[test]
fn json_output_shape() {
    let mut config = fields_config(&["x"]);
    config.top_fields = vec!["svc".to_string()];
    let report = run("{\"x\": 2, \"svc\": \"api\"}\nbad\n", &config);
    let v = to_json(&report);
    assert_eq!(v["total_lines"], 2);
    assert_eq!(v["malformed_lines"], 1);
    assert_eq!(v["records"], 1);
    assert_eq!(v["fields"][0]["field"], "x");
    assert_eq!(v["fields"][0]["count"], 1);
    assert_eq!(v["fields"][0]["mean"], 2.0);
    assert_eq!(v["tops"][0]["top"][0]["value"], "api");
    assert_eq!(v["tops"][0]["top"][0]["count"], 1);
}

#[test]
fn cli_json_output_and_error_codes() {
    let path = std::env::temp_dir().join(format!(
        "jsonl-stats-test-{}.jsonl",
        std::process::id()
    ));
    std::fs::write(&path, "{\"x\": 1}\n{\"x\": 3}\n").unwrap();
    let bin = env!("CARGO_BIN_EXE_jsonl-stats");

    let out = std::process::Command::new(bin)
        .arg(&path)
        .arg("--field")
        .arg("x")
        .arg("--json")
        .output()
        .unwrap();
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["fields"][0]["count"], 2);
    assert_eq!(v["fields"][0]["mean"], 2.0);

    // No --field/--top is a usage error (exit 2).
    let out = std::process::Command::new(bin).arg(&path).output().unwrap();
    assert_eq!(out.status.code(), Some(2));

    // A missing file is an I/O error (exit 1).
    let out = std::process::Command::new(bin)
        .arg("/nonexistent/nope.jsonl")
        .arg("--field")
        .arg("x")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));

    std::fs::remove_file(&path).ok();
}
