use json_flatten::{flatten, Error, Stats, MAX_DEPTH};

fn flat(input: &str) -> String {
    flat_bytes(input.as_bytes()).0
}

fn flat_bytes(input: &[u8]) -> (String, Stats) {
    let mut out = Vec::new();
    let stats = flatten(input, &mut out).expect("input should flatten");
    (String::from_utf8(out).expect("output is UTF-8"), stats)
}

fn flat_err(input: &str) -> (String, Error) {
    let mut out = Vec::new();
    let err = flatten(input.as_bytes(), &mut out).expect_err("input should fail");
    (String::from_utf8(out).expect("partial output is UTF-8"), err)
}

#[test]
fn nested_objects_use_dotted_paths() {
    assert_eq!(
        flat(r#"{"a":{"b":{"c":1}},"d":2}"#),
        "a.b.c=1\nd=2\n"
    );
}

#[test]
fn arrays_use_dotted_indices() {
    assert_eq!(
        flat(r#"{"a":[10,20,30]}"#),
        "a.0=10\na.1=20\na.2=30\n"
    );
}

#[test]
fn mixed_arrays_of_objects() {
    assert_eq!(
        flat(r#"{"users":[{"name":"ada","tags":["x","y"]},{"name":"bo","tags":[]}]}"#),
        "users.0.name=\"ada\"\nusers.0.tags.0=\"x\"\nusers.0.tags.1=\"y\"\n\
         users.1.name=\"bo\"\nusers.1.tags=[]\n"
    );
}

#[test]
fn root_scalars_have_no_path_prefix() {
    assert_eq!(flat("42"), "42\n");
    assert_eq!(flat(r#""hi""#), "\"hi\"\n");
    assert_eq!(flat("true"), "true\n");
    assert_eq!(flat("false"), "false\n");
    assert_eq!(flat("null"), "null\n");
}

#[test]
fn root_array_indices_are_the_path() {
    assert_eq!(flat(r#"[1,"two",[3]]"#), "0=1\n1=\"two\"\n2.0=3\n");
}

#[test]
fn empty_containers_are_leaves() {
    assert_eq!(flat("{}"), "{}\n");
    assert_eq!(flat("[]"), "[]\n");
    assert_eq!(
        flat(r#"{"a":{},"b":[],"c":[{},[]]}"#),
        "a={}\nb=[]\nc.0={}\nc.1=[]\n"
    );
}

#[test]
fn strings_are_quoted_so_types_stay_distinct() {
    assert_eq!(
        flat(r#"{"s":"123","n":123,"t":"null","u":null,"v":"true","w":true}"#),
        "s=\"123\"\nn=123\nt=\"null\"\nu=null\nv=\"true\"\nw=true\n"
    );
}

#[test]
fn string_escapes_are_canonicalized() {
    // \u0041 -> A, \/ -> /, \" and \\ stay escaped, \n stays \n.
    assert_eq!(
        flat(r#"{"a":"\u0041\/b\"c\\d\ne"}"#),
        "a=\"A/b\\\"c\\\\d\\ne\"\n"
    );
    // A control character written as \u0001 round-trips as \u0001.
    assert_eq!(flat(r#"{"a":"\u0001"}"#), "a=\"\\u0001\"\n");
}

#[test]
fn unicode_escapes_and_surrogate_pairs_decode() {
    // é via \u00e9, and U+1F600 via a surrogate pair: both emitted as
    // literal UTF-8, not re-escaped.
    assert_eq!(
        flat(r#"{"a":"caf\u00e9","b":"\ud83d\ude00"}"#),
        "a=\"café\"\nb=\"\u{1f600}\"\n"
    );
}

#[test]
fn lone_surrogates_are_errors() {
    for input in [
        r#"{"a":"\ud83d"}"#,        // high surrogate, then end of string
        r#"{"a":"\ud83dx"}"#,       // high surrogate, then a plain char
        r#"{"a":"\ud83d\u0041"}"#,  // high surrogate, then a BMP escape
        r#"{"a":"\ude00"}"#,        // bare low surrogate
    ] {
        let (_, err) = flat_err(input);
        assert!(
            matches!(err, Error::Parse { .. }),
            "{input} should be a parse error, got {err:?}"
        );
        assert!(err.to_string().contains("surrogate"), "{input}: {err}");
    }
}

#[test]
fn numbers_keep_their_literal_text() {
    assert_eq!(
        flat(r#"{"a":1.0,"b":1e2,"c":-0,"d":1.50E-3,"e":123456789012345678901234567890,"f":-42}"#),
        "a=1.0\nb=1e2\nc=-0\nd=1.50E-3\ne=123456789012345678901234567890\nf=-42\n"
    );
}

#[test]
fn duplicate_keys_are_all_emitted_in_order() {
    assert_eq!(
        flat(r#"{"a":1,"b":2,"a":3}"#),
        "a=1\nb=2\na=3\n"
    );
}

#[test]
fn dotted_and_special_keys_are_escaped() {
    assert_eq!(
        flat(r#"{"a.b":1,"c=d":2,"e\\f":3,"g\nh":4}"#),
        "a\\.b=1\nc\\=d=2\ne\\\\f=3\ng\\nh=4\n"
    );
    // A nested key "b" under "a" and a flat key "a.b" must not collide.
    assert_eq!(
        flat(r#"{"a":{"b":1},"a.b":2}"#),
        "a.b=1\na\\.b=2\n"
    );
}

#[test]
fn empty_and_unicode_keys() {
    assert_eq!(flat(r#"{"":1,"a":{"":2}}"#), "=1\na.=2\n");
    assert_eq!(flat(r#"{"café":1}"#), "café=1\n");
}

#[test]
fn key_escapes_decode_before_path_escaping() {
    // The key is a.b written with a \u escape for the dot; it is still
    // escaped in the path.
    assert_eq!(flat(r#"{"a\u002eb":1}"#), "a\\.b=1\n");
}

#[test]
fn depth_at_the_limit_is_accepted() {
    // MAX_DEPTH nested arrays, innermost empty: deepest value is the
    // innermost array itself, at depth MAX_DEPTH.
    let input = "[".repeat(MAX_DEPTH) + &"]".repeat(MAX_DEPTH);
    let (out, stats) = flat_bytes(input.as_bytes());
    assert_eq!(stats.max_depth, MAX_DEPTH as u64);
    assert!(out.ends_with("=[]\n"), "out tail: {:?}", &out[out.len() - 20..]);
}

#[test]
fn depth_over_the_limit_is_a_clean_error() {
    for extra in [1usize, 100, 10_000] {
        let n = MAX_DEPTH + extra;
        let input = "[".repeat(n) + &"]".repeat(n);
        let mut out = Vec::new();
        let err = flatten(input.as_bytes(), &mut out).expect_err("too deep should fail");
        assert!(
            err.to_string().contains("maximum nesting depth"),
            "depth {n}: {err}"
        );
    }
    // Objects count toward depth the same way.
    let mut input = String::new();
    for _ in 0..=MAX_DEPTH {
        input.push_str(r#"{"a":"#);
    }
    input.push('1');
    for _ in 0..=MAX_DEPTH {
        input.push('}');
    }
    let (_, err) = flat_err(&input);
    assert!(err.to_string().contains("maximum nesting depth"), "{err}");
}

#[test]
fn stats_count_everything() {
    let input = r#"{"a":[1,"x",true,null,2.5],"b":{},"c":"y"}"#;
    let (out, stats) = flat_bytes(input.as_bytes());
    assert_eq!(out.lines().count() as u64, stats.leaves);
    assert_eq!(
        stats,
        Stats {
            bytes_in: input.len() as u64,
            leaves: 7, // 5 in a, plus b={} and c="y"
            max_depth: 3,
            objects: 2,
            arrays: 1,
            strings: 2,
            numbers: 2,
            bools: 1,
            nulls: 1,
        }
    );
}

#[test]
fn whitespace_is_insignificant() {
    assert_eq!(
        flat(" \t\r\n { \"a\" : [ 1 ,\n2 ] } \n"),
        "a.0=1\na.1=2\n"
    );
}

#[test]
fn insertion_order_is_preserved() {
    assert_eq!(
        flat(r#"{"z":1,"m":2,"a":3}"#),
        "z=1\nm=2\na=3\n"
    );
}

#[test]
fn invalid_json_reports_byte_offset() {
    // Trailing comma: the '}' at byte 7 is where a key was expected.
    let (_, err) = flat_err(r#"{"a":1,}"#);
    match err {
        Error::Parse { offset, .. } => assert_eq!(offset, 7),
        other => panic!("expected parse error, got {other:?}"),
    }
    // Trailing characters after a complete value.
    let (_, err) = flat_err("{} {}");
    match err {
        Error::Parse { offset, .. } => assert_eq!(offset, 3),
        other => panic!("expected parse error, got {other:?}"),
    }
}

#[test]
fn malformed_inputs_are_errors() {
    for input in [
        "",                 // empty input
        "   ",              // whitespace only
        "{'a':1}",          // single quotes
        "{a:1}",            // unquoted key
        r#"{"a" 1}"#,       // missing colon
        r#"{"a":1 "b":2}"#, // missing comma
        "[1,]",             // trailing comma in array
        "[1 2]",            // missing comma in array
        r#"{"a":}"#,        // missing value
        "tru",              // truncated literal
        "truex",            // literal plus trailing junk
        "nulL",             // wrong-case literal
        "[}",               // mismatched bracket
        r#"{"a":1]"#,       // mismatched bracket
        "\u{feff}{}",       // BOM is not JSON whitespace
    ] {
        let (_, err) = flat_err(input);
        assert!(
            matches!(err, Error::Parse { .. }),
            "{input:?} should be a parse error, got {err:?}"
        );
    }
}

#[test]
fn malformed_numbers_are_errors() {
    for input in ["01", "+1", ".5", "1.", "1e", "1e+", "-", "-x", "[01]", "[1.e3]"] {
        let (_, err) = flat_err(input);
        assert!(
            matches!(err, Error::Parse { .. }),
            "{input:?} should be a parse error, got {err:?}"
        );
    }
}

#[test]
fn malformed_strings_are_errors() {
    for input in [
        r#""unterminated"#,
        r#"{"a":"unterminated}"#,
        r#"{"a":"bad \x escape"}"#,
        r#"{"a":"bad \u12g4"}"#,
        r#"{"a":"bad \u123"}"#,
    ] {
        let (_, err) = flat_err(input);
        assert!(
            matches!(err, Error::Parse { .. }),
            "{input:?} should be a parse error, got {err:?}"
        );
    }
    // A raw control character inside a string.
    let (_, err) = flat_err("{\"a\":\"line1\nline2\"}");
    assert!(err.to_string().contains("control character"), "{err}");
}

#[test]
fn invalid_utf8_in_string_is_an_error() {
    let mut input = b"{\"a\":\"".to_vec();
    input.push(0xff);
    input.extend_from_slice(b"\"}");
    let mut out = Vec::new();
    let err = flatten(&input, &mut out).expect_err("invalid UTF-8 should fail");
    assert!(err.to_string().contains("UTF-8"), "{err}");
}

#[test]
fn leaves_before_an_error_are_already_emitted() {
    // Streaming: the first leaf is written before the parser reaches the
    // invalid second value, so partial output exists on error.
    let (partial, err) = flat_err(r#"{"a":1,"b":oops}"#);
    assert_eq!(partial, "a=1\n");
    assert!(matches!(err, Error::Parse { .. }));
}

#[test]
fn large_flat_array() {
    let n = 100_000;
    let input = format!("[{}]", (0..n).map(|i| i.to_string()).collect::<Vec<_>>().join(","));
    let (out, stats) = flat_bytes(input.as_bytes());
    assert_eq!(stats.leaves, n as u64);
    assert_eq!(stats.numbers, n as u64);
    assert!(out.starts_with("0=0\n1=1\n"));
    assert!(out.ends_with(&format!("{}={}\n", n - 1, n - 1)));
}

#[test]
fn deeply_mixed_document() {
    let input = r#"{
      "id": 7,
      "name": "ada",
      "active": true,
      "score": 9.50,
      "note": null,
      "tags": ["math", "code"],
      "address": {"city": "London", "zip": "SW1"},
      "history": [{"year": 1843, "what": "notes"}, {"year": 1852, "what": null}],
      "extra": {}
    }"#;
    assert_eq!(
        flat(input),
        "id=7\nname=\"ada\"\nactive=true\nscore=9.50\nnote=null\n\
         tags.0=\"math\"\ntags.1=\"code\"\n\
         address.city=\"London\"\naddress.zip=\"SW1\"\n\
         history.0.year=1843\nhistory.0.what=\"notes\"\n\
         history.1.year=1852\nhistory.1.what=null\n\
         extra={}\n"
    );
}
