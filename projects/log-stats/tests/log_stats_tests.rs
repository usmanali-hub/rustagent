use std::io::Cursor;

use log_stats::{analyze, format_human, parse_line, to_json, Report};

fn line(status: u16, path: &str, bytes: &str, rt: &str) -> String {
    format!(
        "203.0.113.7 - - [22/Dec/2026:10:15:30 +0000] \"GET {path} HTTP/1.1\" {status} {bytes} {rt}"
    )
}

#[test]
fn parses_a_valid_line() {
    let text = line(200, "/api/users", "1234", "12.5");
    let p = parse_line(&text).unwrap();
    assert_eq!(p.ip, "203.0.113.7");
    assert_eq!(p.method, "GET");
    assert_eq!(p.path, "/api/users");
    assert_eq!(p.status, 200);
    assert_eq!(p.bytes, 1234);
    assert_eq!(p.response_ms, 12.5);
}

#[test]
fn parses_ipv6_and_dash_bytes() {
    let p = parse_line(
        "2001:db8::1 - alice [22/Dec/2026:10:15:30 +0000] \"POST /login HTTP/2\" 302 - 3",
    )
    .unwrap();
    assert_eq!(p.ip, "2001:db8::1");
    assert_eq!(p.method, "POST");
    assert_eq!(p.bytes, 0);
    assert_eq!(p.response_ms, 3.0);
}

#[test]
fn malformed_lines_are_rejected_not_fatal() {
    let bad = [
        "",
        "   ",
        "not a log line at all",
        // status out of range / not three digits
        "203.0.113.7 - - [22/Dec/2026:10:15:30 +0000] \"GET / HTTP/1.1\" 999 10 1.0",
        "203.0.113.7 - - [22/Dec/2026:10:15:30 +0000] \"GET / HTTP/1.1\" 20 10 1.0",
        // missing response time
        "203.0.113.7 - - [22/Dec/2026:10:15:30 +0000] \"GET / HTTP/1.1\" 200 10",
        // negative / non-finite response time
        "203.0.113.7 - - [22/Dec/2026:10:15:30 +0000] \"GET / HTTP/1.1\" 200 10 -1.0",
        "203.0.113.7 - - [22/Dec/2026:10:15:30 +0000] \"GET / HTTP/1.1\" 200 10 NaN",
        "203.0.113.7 - - [22/Dec/2026:10:15:30 +0000] \"GET / HTTP/1.1\" 200 10 inf",
        // extra trailing field
        "203.0.113.7 - - [22/Dec/2026:10:15:30 +0000] \"GET / HTTP/1.1\" 200 10 1.0 extra",
        // lowercase method, path without slash, bad protocol
        "203.0.113.7 - - [22/Dec/2026:10:15:30 +0000] \"get / HTTP/1.1\" 200 10 1.0",
        "203.0.113.7 - - [22/Dec/2026:10:15:30 +0000] \"GET index HTTP/1.1\" 200 10 1.0",
        "203.0.113.7 - - [22/Dec/2026:10:15:30 +0000] \"GET / FTP/1.1\" 200 10 1.0",
        // non-numeric bytes
        "203.0.113.7 - - [22/Dec/2026:10:15:30 +0000] \"GET / HTTP/1.1\" 200 abc 1.0",
        // missing brackets / quotes
        "203.0.113.7 - - 22/Dec/2026 \"GET / HTTP/1.1\" 200 10 1.0",
        "203.0.113.7 - - [22/Dec/2026:10:15:30 +0000] GET / HTTP/1.1 200 10 1.0",
    ];
    for b in bad {
        assert!(parse_line(b).is_none(), "should be malformed: {b:?}");
    }
}

#[test]
fn status_classes_error_rate_and_bytes() {
    let mut r = Report::new();
    for (status, bytes) in [(200, "100"), (204, "0"), (301, "50"), (404, "10"), (500, "20"), (503, "-")] {
        r.add_line(&line(status, "/", bytes, "10"));
    }
    r.add_line("garbage");
    assert_eq!(r.total_lines, 7);
    assert_eq!(r.requests, 6);
    assert_eq!(r.malformed, 1);
    assert_eq!(r.status_classes, [0, 2, 1, 1, 2]);
    assert_eq!(r.bytes_total, 180);
    assert!((r.error_rate().unwrap() - 2.0 / 6.0).abs() < 1e-12);
    assert!((r.client_error_rate().unwrap() - 1.0 / 6.0).abs() < 1e-12);
}

#[test]
fn percentiles_on_known_data() {
    // Latencies 1..=100 ms: nearest-rank p50 = 50th value = 50,
    // p95 = 95, p99 = 99; 1 ms buckets make these exact here.
    let mut r = Report::new();
    for i in 1..=100 {
        r.add_line(&line(200, "/", "1", &i.to_string()));
    }
    assert_eq!(r.latency_percentile_ms(50.0), Some(50.0));
    assert_eq!(r.latency_percentile_ms(95.0), Some(95.0));
    assert_eq!(r.latency_percentile_ms(99.0), Some(99.0));
    assert_eq!(r.latency_percentile_ms(100.0), Some(100.0));
    assert_eq!(r.latency_mean_ms(), Some(50.5));
    assert_eq!(r.latency_min_ms, Some(1.0));
    assert_eq!(r.latency_max_ms, Some(100.0));
}

#[test]
fn percentile_is_bucket_lower_bound() {
    // 12.9 ms lands in bucket 12, so the reported percentile is 12:
    // within 1 ms below the true value, as documented.
    let mut r = Report::new();
    r.add_line(&line(200, "/", "1", "12.9"));
    assert_eq!(r.latency_percentile_ms(50.0), Some(12.0));
    assert_eq!(r.latency_mean_ms(), Some(12.9));
}

#[test]
fn percentile_overflow_bucket_is_a_floor() {
    let mut r = Report::new();
    for _ in 0..99 {
        r.add_line(&line(200, "/", "1", "5"));
    }
    r.add_line(&line(200, "/", "1", "25000")); // >= 10 s cap
    assert_eq!(r.latency_percentile_ms(99.0), Some(5.0));
    // The 100th observation is in the overflow bucket: floor of 10000.
    assert_eq!(r.latency_percentile_ms(100.0), Some(10_000.0));
    assert_eq!(r.latency_max_ms, Some(25_000.0));
}

#[test]
fn top_paths_ordering_and_tie_break() {
    let mut r = Report::new();
    for path in ["/b", "/a", "/b", "/c", "/a", "/b", "/d"] {
        r.add_line(&line(200, path, "1", "1"));
    }
    // /b:3, /a:2, /c:1, /d:1 — ties break by path ascending.
    assert_eq!(
        r.top_paths(10),
        vec![("/b", 3), ("/a", 2), ("/c", 1), ("/d", 1)]
    );
    assert_eq!(r.top_paths(2), vec![("/b", 3), ("/a", 2)]);
    assert_eq!(r.top_paths(0), Vec::<(&str, u64)>::new());
}

#[test]
fn empty_input_reports_zeros() {
    let r = analyze(Cursor::new("")).unwrap();
    assert_eq!(r.total_lines, 0);
    assert_eq!(r.requests, 0);
    assert_eq!(r.malformed, 0);
    assert_eq!(r.error_rate(), None);
    assert_eq!(r.latency_mean_ms(), None);
    assert_eq!(r.latency_percentile_ms(50.0), None);
    assert!(r.top_paths(10).is_empty());
    let json = to_json(&r, 10);
    assert!(json.contains("\"requests\": 0"));
    assert!(json.contains("\"error_rate\": null"));
    assert!(format_human(&r, 10).contains("n/a"));
}

#[test]
fn all_malformed_input() {
    let r = analyze(Cursor::new("junk\nmore junk\n\n")).unwrap();
    assert_eq!(r.total_lines, 3);
    assert_eq!(r.requests, 0);
    assert_eq!(r.malformed, 3);
    assert_eq!(r.bytes_total, 0);
}

#[test]
fn streaming_analyze_counts_and_methods() {
    let input = format!(
        "{}\n{}\n{}\nbad line\n",
        line(200, "/a", "10", "5"),
        "198.51.100.2 - - [22/Dec/2026:10:15:31 +0000] \"POST /a HTTP/1.1\" 201 20 7",
        line(500, "/b", "30", "9"),
    );
    let r = analyze(Cursor::new(input)).unwrap();
    assert_eq!(r.requests, 3);
    assert_eq!(r.malformed, 1);
    assert_eq!(r.methods_sorted(), vec![("GET", 2), ("POST", 1)]);
    assert_eq!(r.top_paths(1), vec![("/a", 2)]);
}

#[test]
fn crlf_lines_parse() {
    let input = format!("{}\r\n{}\r\n", line(200, "/a", "1", "1"), line(404, "/b", "1", "2"));
    let r = analyze(Cursor::new(input)).unwrap();
    assert_eq!(r.requests, 2);
    assert_eq!(r.malformed, 0);
}

#[test]
fn json_output_shape_and_escaping() {
    let mut r = Report::new();
    r.add_line(&line(200, "/search?q=a\"b\\c", "10", "5"));
    // The path above contains a quote, so the line is malformed by
    // design (the request field ends at the quote). Use a backslash
    // path instead, which parses and must be escaped in JSON.
    assert_eq!(r.malformed, 1);
    r.add_line(&line(200, "/a\\b", "10", "5"));
    let json = to_json(&r, 10);
    assert!(json.contains("\"total_lines\": 2"));
    assert!(json.contains("\"malformed\": 1"));
    assert!(json.contains("\"2xx\": 1"));
    assert!(json.contains("\"path\": \"/a\\\\b\""));
    assert!(json.contains("\"p50\": 5"));
}

#[test]
fn human_output_contains_headline_fields() {
    let mut r = Report::new();
    r.add_line(&line(200, "/api/users", "1234", "12.5"));
    r.add_line(&line(500, "/api/users", "100", "250"));
    let human = format_human(&r, 10);
    assert!(human.contains("requests 2"));
    assert!(human.contains("2xx 1"));
    assert!(human.contains("5xx 1"));
    assert!(human.contains("error rate (5xx): 50.00%"));
    assert!(human.contains("bytes total: 1334"));
    assert!(human.contains("/api/users"));
}
