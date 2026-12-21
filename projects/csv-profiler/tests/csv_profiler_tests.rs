use std::io::Cursor;
use std::process::Command;

use csv_profiler::{classify, profile, to_json, ColumnType, CsvReader, ProfileError, ValueKind};

fn records(input: &str) -> Vec<Vec<String>> {
    records_bytes(input.as_bytes())
}

fn records_bytes(input: &[u8]) -> Vec<Vec<String>> {
    let mut reader = CsvReader::new(Cursor::new(input.to_vec()));
    let mut out = Vec::new();
    while let Some(rec) = reader.next_record().expect("read should succeed") {
        out.push(rec);
    }
    out
}

fn prof(input: &str) -> csv_profiler::Profile {
    profile(Cursor::new(input.as_bytes().to_vec())).expect("profile should succeed")
}

// --- parser edge cases -----------------------------------------------------

#[test]
fn quoted_field_with_comma_and_escaped_quote() {
    let recs = records("name,note\n\"Doe, John\",\"said \"\"hi\"\" twice\"\n");
    assert_eq!(recs[1], vec!["Doe, John", "said \"hi\" twice"]);
}

#[test]
fn quoted_field_with_embedded_newline() {
    let recs = records("a,b\n\"line one\nline two\",2\n3,4\n");
    assert_eq!(recs.len(), 3);
    assert_eq!(recs[1][0], "line one\nline two");
    assert_eq!(recs[2], vec!["3", "4"]);
}

#[test]
fn crlf_and_cr_record_endings() {
    let recs = records("a,b\r\n1,2\r3,4\n");
    assert_eq!(
        recs,
        vec![vec!["a", "b"], vec!["1", "2"], vec!["3", "4"]]
    );
}

#[test]
fn crlf_inside_quotes_is_literal() {
    let recs = records("a\n\"x\r\ny\"\n");
    assert_eq!(recs[1][0], "x\r\ny");
}

#[test]
fn bom_is_stripped_from_first_header() {
    let mut input = vec![0xEF, 0xBB, 0xBF];
    input.extend_from_slice(b"id,name\n1,x\n");
    let p = profile(Cursor::new(input)).expect("profile should succeed");
    assert_eq!(p.columns[0].name, "id");
}

#[test]
fn lenient_post_quote_and_mid_field_quote() {
    // Junk after a closing quote joins the field; a quote mid-field is literal.
    let recs = records("a,b\n\"ab\"cd,e\"f\n");
    assert_eq!(recs[1], vec!["abcd", "e\"f"]);
}

#[test]
fn unterminated_quote_closes_at_eof() {
    let recs = records("a,b\n\"never closed,2");
    assert_eq!(recs[1], vec!["never closed,2"]);
}

#[test]
fn no_trailing_newline_and_empty_fields() {
    let recs = records("a,b,c\n1,,3");
    assert_eq!(recs[1], vec!["1", "", "3"]);
    assert_eq!(records("a\n1\n").len(), 2, "trailing newline adds no record");
}

// --- type inference --------------------------------------------------------

#[test]
fn classify_covers_each_kind() {
    assert_eq!(classify("42"), ValueKind::Integer);
    assert_eq!(classify("-7"), ValueKind::Integer);
    assert_eq!(classify("+3"), ValueKind::Integer);
    assert_eq!(classify("2.5"), ValueKind::Float);
    assert_eq!(classify(".5"), ValueKind::Float);
    assert_eq!(classify("1e3"), ValueKind::Float);
    assert_eq!(classify("-1.2E-4"), ValueKind::Float);
    assert_eq!(classify("TRUE"), ValueKind::Boolean);
    assert_eq!(classify("false"), ValueKind::Boolean);
    assert_eq!(classify("NaN"), ValueKind::Str);
    assert_eq!(classify("inf"), ValueKind::Str);
    assert_eq!(classify(" 42"), ValueKind::Str, "no trimming");
    assert_eq!(classify("12a"), ValueKind::Str);
    assert_eq!(classify("1.2.3"), ValueKind::Str);
}

#[test]
fn column_types_widen_and_mix() {
    let p = prof("i,f,b,s,m,e\n1,1.5,true,x,1,\n2,2,false,y,hello,\n");
    assert_eq!(p.columns[0].col_type, ColumnType::Integer);
    // 1.5 and 2: integers widen into a float column.
    assert_eq!(p.columns[1].col_type, ColumnType::Float);
    assert_eq!(p.columns[2].col_type, ColumnType::Boolean);
    assert_eq!(p.columns[3].col_type, ColumnType::Str);
    assert_eq!(p.columns[4].col_type, ColumnType::Mixed);
    // All-empty column reports string, with every row counted empty.
    assert_eq!(p.columns[5].col_type, ColumnType::Str);
    assert_eq!(p.columns[5].empty, 2);
    assert_eq!(p.columns[5].empty_rate, 1.0);
}

// --- stats math ------------------------------------------------------------

#[test]
fn numeric_stats_on_known_data() {
    // 10, 20, 30, 40 -> min 10, max 40, mean 25.
    let p = prof("v\n10\n20\n30\n40\n");
    let n = p.columns[0].numeric.expect("numeric stats");
    assert_eq!(n.count, 4);
    assert_eq!(n.min, 10.0);
    assert_eq!(n.max, 40.0);
    assert_eq!(n.mean, 25.0);
}

#[test]
fn mixed_column_numeric_stats_cover_numeric_values_only() {
    let p = prof("v\n5\ntext\n15\n");
    assert_eq!(p.columns[0].col_type, ColumnType::Mixed);
    let n = p.columns[0].numeric.expect("numeric stats");
    assert_eq!(n.count, 2);
    assert_eq!(n.mean, 10.0);
}

#[test]
fn empty_rate_distinct_and_lengths() {
    // Two columns so the empty value is a real field, not a blank line.
    let p = prof("v,w\naa,1\n,2\nbbbb,3\naa,4\n");
    let c = &p.columns[0];
    assert_eq!(c.rows, 4);
    assert_eq!(c.empty, 1);
    assert_eq!(c.empty_rate, 0.25);
    assert_eq!(c.distinct, 2);
    assert_eq!(c.min_len, Some(2));
    assert_eq!(c.max_len, Some(4));
}

#[test]
fn top5_orders_by_count_then_value_and_truncates() {
    // counts: b=3, a=2, c=2, d=1, e=1, f=1, g=1 -> top5: b, a, c, d, e
    let p = prof("v\nb\nb\nb\na\na\nc\nc\nd\ne\nf\ng\n");
    let top: Vec<(&str, usize)> = p.columns[0]
        .top
        .iter()
        .map(|(v, n)| (v.as_str(), *n))
        .collect();
    assert_eq!(top, vec![("b", 3), ("a", 2), ("c", 2), ("d", 1), ("e", 1)]);
    assert_eq!(p.columns[0].distinct, 7);
}

// --- ragged rows, blank lines, degenerate files ----------------------------

#[test]
fn ragged_rows_are_counted_padded_and_truncated() {
    let p = prof("a,b,c\n1,2\n3,4,5,6\n7,8,9\n");
    assert_eq!(p.rows, 3);
    assert_eq!(p.ragged_short, 1);
    assert_eq!(p.ragged_long, 1);
    // Short row pads column c with an empty; the long row's 4th field is dropped.
    assert_eq!(p.columns[2].empty, 1);
    assert_eq!(p.columns[2].distinct, 2);
}

#[test]
fn blank_lines_are_skipped_and_counted() {
    let p = prof("a,b\n\n1,2\n\n3,4\n");
    assert_eq!(p.rows, 2);
    assert_eq!(p.blank_lines, 2);
}

#[test]
fn empty_file_is_an_error_header_only_is_zeroed() {
    assert!(matches!(
        profile(Cursor::new(Vec::<u8>::new())),
        Err(ProfileError::Empty)
    ));
    assert!(matches!(
        profile(Cursor::new(b"\n\n".to_vec())),
        Err(ProfileError::Empty)
    ));
    let p = prof("a,b\n");
    assert_eq!(p.rows, 0);
    assert_eq!(p.columns.len(), 2);
    assert_eq!(p.columns[0].empty_rate, 0.0);
    assert!(p.columns[0].numeric.is_none());
    assert_eq!(p.columns[0].distinct, 0);
}

#[test]
fn duplicate_headers_stay_separate_columns() {
    let p = prof("x,x\n1,hello\n");
    assert_eq!(p.columns.len(), 2);
    assert_eq!(p.columns[0].col_type, ColumnType::Integer);
    assert_eq!(p.columns[1].col_type, ColumnType::Str);
}

// --- JSON output and CLI ---------------------------------------------------

#[test]
fn json_output_shape_and_escaping() {
    let p = prof("name,score\n\"a\"\"b\",1.5\nplain,2.5\n");
    let json = to_json(&p);
    assert!(json.contains("\"rows\": 2"), "{json}");
    assert!(json.contains("\"type\": \"float\""), "{json}");
    assert!(json.contains("\"mean\": 2"), "{json}");
    assert!(json.contains("\"value\": \"a\\\"b\""), "{json}");
    assert!(json.contains("\"distinct\": 2"), "{json}");
}

#[test]
fn cli_exit_codes() {
    let bin = env!("CARGO_BIN_EXE_csv-profiler");
    let usage = Command::new(bin).output().expect("run bin");
    assert_eq!(usage.status.code(), Some(2), "no args is a usage error");
    let missing = Command::new(bin)
        .arg("/nonexistent/definitely-not-here.csv")
        .output()
        .expect("run bin");
    assert_eq!(missing.status.code(), Some(1), "missing file is an I/O error");
    let help = Command::new(bin).arg("--help").output().expect("run bin");
    assert_eq!(help.status.code(), Some(0));
}
