use std::collections::HashSet;
use std::io::Write;
use std::process::{Command, Stdio};

use uuid_tool::{format_iso8601_utc, Generator, ParseErrorKind, Uuid, V7State, Variant};

fn parse_err(input: &str) -> uuid_tool::ParseError {
    Uuid::parse(input).expect_err(&format!("{input:?} should be rejected"))
}

/// Deterministic xorshift64* so property tests need no crates and are
/// reproducible.
struct Rng(u64);
impl Rng {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn bytes16(&mut self) -> [u8; 16] {
        let mut b = [0u8; 16];
        b[..8].copy_from_slice(&self.next_u64().to_be_bytes());
        b[8..].copy_from_slice(&self.next_u64().to_be_bytes());
        b
    }
}

// ---- known vectors -------------------------------------------------

#[test]
fn rfc9562_v7_example() {
    // RFC 9562 section 5.7 example.
    let u = Uuid::parse("017f22e2-79b0-7cc3-98c4-dc0c0c07398f").unwrap();
    assert_eq!(u.version(), Some(7));
    assert_eq!(u.variant(), Variant::Rfc9562);
    assert_eq!(u.unix_ts_ms(), Some(1_645_557_742_000));
    assert_eq!(u.timestamp_unix_ms(), Some(1_645_557_742_000));
    assert_eq!(
        format_iso8601_utc(u.timestamp_unix_ms().unwrap()),
        "2022-02-22T19:22:22.000Z"
    );
    // Rebuilding from the RFC's fields reproduces it exactly:
    // rand_a = 0xcc3, rand_b = 0x18c4dc0c0c07398f.
    assert_eq!(
        Uuid::new_v7_from_parts(1_645_557_742_000, 0xcc3, 0x18c4_dc0c_0c07_398f),
        u
    );
}

#[test]
fn v1_dns_namespace_vector() {
    // The DNS namespace UUID (RFC 9562 Appendix C), a v1 UUID.
    let u = Uuid::parse("6ba7b810-9dad-11d1-80b4-00c04fd430c8").unwrap();
    assert_eq!(u.version(), Some(1));
    assert_eq!(u.gregorian_100ns(), Some(131_059_232_331_511_824));
    assert_eq!(u.timestamp_unix_ms(), Some(886_630_433_151));
    assert_eq!(
        format_iso8601_utc(u.timestamp_unix_ms().unwrap()),
        "1998-02-04T22:13:53.151Z"
    );
    assert_eq!(u.clock_seq(), Some(180));
    assert_eq!(u.node(), Some(0x00c0_4fd4_30c8));
    assert_eq!(u.unix_ts_ms(), None);
}

#[test]
fn v6_same_instant_as_v1_vector() {
    // The same Gregorian instant/clock_seq/node as the v1 vector,
    // laid out v6-style (most-significant-first). Cross-checked
    // against Python's uuid field extraction in bench/oracle_check.py.
    let u = Uuid::parse("1d19dad6-ba7b-6810-80b4-00c04fd430c8").unwrap();
    assert_eq!(u.version(), Some(6));
    assert_eq!(u.gregorian_100ns(), Some(131_059_232_331_511_824));
    assert_eq!(u.timestamp_unix_ms(), Some(886_630_433_151));
    assert_eq!(u.clock_seq(), Some(180));
    assert_eq!(u.node(), Some(0x00c0_4fd4_30c8));
}

#[test]
fn nil_and_max_are_accepted() {
    let nil = Uuid::parse("00000000-0000-0000-0000-000000000000").unwrap();
    assert!(nil.is_nil());
    assert_eq!(nil.version(), None);
    assert_eq!(nil.variant(), Variant::Ncs);
    assert_eq!(nil.timestamp_unix_ms(), None);

    let max = Uuid::parse("ffffffff-ffff-ffff-ffff-ffffffffffff").unwrap();
    assert!(max.is_max());
    assert_eq!(max.version(), None);
    assert_eq!(max.variant(), Variant::Future);
    // Uppercase max is the same UUID.
    assert_eq!(
        Uuid::parse("FFFFFFFF-FFFF-FFFF-FFFF-FFFFFFFFFFFF").unwrap(),
        max
    );
}

#[test]
fn uppercase_accepted_and_normalized_to_lowercase() {
    let u = Uuid::parse("550E8400-E29B-41D4-A716-446655440000").unwrap();
    assert_eq!(u.to_string(), "550e8400-e29b-41d4-a716-446655440000");
    assert_eq!(u.version(), Some(4));
}

#[test]
fn all_versions_1_to_8_and_variant_nibbles_accepted() {
    for version in 1..=8u8 {
        for variant in [8u8, 9, 0xa, 0xb] {
            let s = format!(
                "550e8400-e29b-{version:x}1d4-{variant:x}716-446655440000"
            );
            let u = Uuid::parse(&s).unwrap_or_else(|e| panic!("{s}: {e}"));
            assert_eq!(u.version(), Some(version), "{s}");
            assert_eq!(u.variant(), Variant::Rfc9562, "{s}");
            assert_eq!(u.to_string(), s);
        }
    }
}

// ---- strict rejection, exact offsets -------------------------------

#[test]
fn rejects_wrong_length_with_offset() {
    let e = parse_err("");
    assert_eq!(e.offset, 0);
    assert_eq!(e.kind, ParseErrorKind::InvalidLength { actual: 0 });

    let e = parse_err("550e8400-e29b-41d4-a716-44665544000"); // 35
    assert_eq!(e.offset, 35);
    assert_eq!(e.kind, ParseErrorKind::InvalidLength { actual: 35 });

    let e = parse_err("550e8400-e29b-41d4-a716-4466554400000"); // 37
    assert_eq!(e.offset, 36);
    assert_eq!(e.kind, ParseErrorKind::InvalidLength { actual: 37 });

    // Length is checked first, even when the content is also wrong.
    let e = parse_err("zzzz");
    assert_eq!(e.kind, ParseErrorKind::InvalidLength { actual: 4 });
}

#[test]
fn rejects_noncanonical_forms_python_accepts() {
    // Each of these is accepted by Python's uuid.UUID; strict parsing
    // rejects them all (pinned as deliberate divergences in the
    // oracle check).
    for input in [
        "550e8400e29b41d4a716446655440000",     // no hyphens (32)
        "{550e8400-e29b-41d4-a716-446655440000}", // braces (38)
        "urn:uuid:550e8400-e29b-41d4-a716-446655440000",
    ] {
        assert_eq!(
            parse_err(input).kind,
            ParseErrorKind::InvalidLength {
                actual: input.len()
            },
            "{input}"
        );
    }
    // Misplaced hyphen at the right total length: the hyphen sitting
    // at offset 7, where a hex digit belongs, is the first error.
    let e = parse_err("550e840-0e29b-41d4-a716-446655440000");
    assert_eq!((e.offset, e.kind), (7, ParseErrorKind::InvalidHex));
}

#[test]
fn rejects_missing_hyphen_at_each_position() {
    let good = "550e8400-e29b-41d4-a716-446655440000";
    for offset in [8usize, 13, 18, 23] {
        let mut bad: Vec<u8> = good.bytes().collect();
        bad[offset] = b'0';
        let e = Uuid::parse_bytes(&bad).unwrap_err();
        assert_eq!((e.offset, e.kind), (offset, ParseErrorKind::ExpectedHyphen));
    }
    // A hyphen where a hex digit belongs is an invalid hex digit.
    let e = parse_err("-50e8400-e29b-41d4-a716-446655440000");
    assert_eq!((e.offset, e.kind), (0, ParseErrorKind::InvalidHex));
}

#[test]
fn rejects_non_hex_at_exact_offset() {
    for (input, offset) in [
        ("g50e8400-e29b-41d4-a716-446655440000", 0),
        ("550e8400-e29b-41d4-a716-44665544000z", 35),
        ("550e8400-e29b-41d4-a716-44665544 000", 32),
        ("550e8400-e29b-41d4-a716-44665544000+", 35),
    ] {
        let e = parse_err(input);
        assert_eq!((e.offset, e.kind), (offset, ParseErrorKind::InvalidHex), "{input}");
    }
    // Non-ASCII bytes are invalid hex at their byte offset.
    let mut bad = *b"550e8400-e29b-41d4-a716-446655440000";
    bad[10] = 0xff;
    let e = Uuid::parse_bytes(&bad).unwrap_err();
    assert_eq!((e.offset, e.kind), (10, ParseErrorKind::InvalidHex));
}

#[test]
fn rejects_bad_version_at_offset_14() {
    for version in [0u8, 9, 0xa, 0xf] {
        let s = format!("550e8400-e29b-{version:x}1d4-a716-446655440000");
        let e = parse_err(&s);
        assert_eq!(
            (e.offset, e.kind),
            (14, ParseErrorKind::InvalidVersion(version)),
            "{s}"
        );
    }
}

#[test]
fn rejects_bad_variant_at_offset_19() {
    for variant in [0u8, 1, 7, 0xc, 0xd, 0xe, 0xf] {
        let s = format!("550e8400-e29b-41d4-{variant:x}716-446655440000");
        let e = parse_err(&s);
        assert_eq!(
            (e.offset, e.kind),
            (19, ParseErrorKind::InvalidVariant(variant)),
            "{s}"
        );
    }
}

#[test]
fn version_checked_before_variant() {
    // Both wrong: the earlier offset (version, 14) is reported.
    let e = parse_err("550e8400-e29b-01d4-c716-446655440000");
    assert_eq!(
        (e.offset, e.kind),
        (14, ParseErrorKind::InvalidVersion(0))
    );
}

#[test]
fn error_display_names_offset() {
    let e = parse_err("550e8400-e29b-01d4-a716-446655440000");
    assert_eq!(e.to_string(), "invalid version 0 at offset 14 (expected 1-8)");
}

// ---- roundtrip / formatting ----------------------------------------

#[test]
fn roundtrip_seeded_random_all_versions() {
    let mut rng = Rng(0x1234_5678_9abc_def0);
    for _ in 0..20_000 {
        let mut bytes = rng.bytes16();
        // Force a valid version/variant so strict parse accepts it.
        bytes[6] = (bytes[6] & 0x0f) | (((rng.next_u64() % 8) as u8 + 1) << 4);
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        let u = Uuid::from_bytes(bytes);
        let text = u.to_string();
        assert_eq!(text.len(), 36);
        assert_eq!(Uuid::parse(&text).unwrap(), u);
        // Canonical text order equals byte order.
        assert_eq!(text.as_bytes()[8], b'-');
    }
}

#[test]
fn ordering_matches_canonical_text_order() {
    let mut rng = Rng(42);
    let mut uuids: Vec<Uuid> = (0..1_000)
        .map(|_| Uuid::new_v4_from_random(rng.bytes16()))
        .collect();
    let mut texts: Vec<String> = uuids.iter().map(|u| u.to_string()).collect();
    uuids.sort();
    texts.sort();
    assert_eq!(
        uuids.iter().map(|u| u.to_string()).collect::<Vec<_>>(),
        texts
    );
}

#[test]
fn v4_from_random_sets_version_and_variant_bits() {
    // All-ones and all-zero random input: only the fixed bits change.
    assert_eq!(
        Uuid::new_v4_from_random([0xff; 16]).to_string(),
        "ffffffff-ffff-4fff-bfff-ffffffffffff"
    );
    assert_eq!(
        Uuid::new_v4_from_random([0; 16]).to_string(),
        "00000000-0000-4000-8000-000000000000"
    );
}

#[test]
fn v7_from_parts_masks_excess_bits() {
    let u = Uuid::new_v7_from_parts(u64::MAX, 0xffff, u64::MAX);
    assert_eq!(u.to_string(), "ffffffff-ffff-7fff-bfff-ffffffffffff");
    assert_eq!(u.unix_ts_ms(), Some(0xffff_ffff_ffff));
}

#[test]
fn variant_classification_from_bytes() {
    let cases = [
        (0x00u8, Variant::Ncs),
        (0x7f, Variant::Ncs),
        (0x80, Variant::Rfc9562),
        (0xbf, Variant::Rfc9562),
        (0xc0, Variant::Microsoft),
        (0xdf, Variant::Microsoft),
        (0xe0, Variant::Future),
        (0xff, Variant::Future),
    ];
    for (byte8, expected) in cases {
        let mut bytes = [0u8; 16];
        bytes[8] = byte8;
        assert_eq!(Uuid::from_bytes(bytes).variant(), expected, "{byte8:02x}");
    }
    // Non-RFC variant: version is None even with a version-like nibble.
    let mut bytes = [0u8; 16];
    bytes[6] = 0x40;
    bytes[8] = 0xc0;
    assert_eq!(Uuid::from_bytes(bytes).version(), None);
}

#[test]
fn iso8601_known_dates() {
    assert_eq!(format_iso8601_utc(0), "1970-01-01T00:00:00.000Z");
    assert_eq!(format_iso8601_utc(-1), "1969-12-31T23:59:59.999Z");
    assert_eq!(
        format_iso8601_utc(1_645_557_742_123),
        "2022-02-22T19:22:22.123Z"
    );
    // Leap day, and a pre-1970 v1-range date.
    assert_eq!(
        format_iso8601_utc(951_782_400_000),
        "2000-02-29T00:00:00.000Z"
    );
    assert_eq!(
        format_iso8601_utc(-12_219_292_800_000),
        "1582-10-15T00:00:00.000Z"
    );
}

// ---- v7 monotonic state (injected clock) ----------------------------

#[test]
fn v7_counter_increments_within_same_millisecond() {
    let mut state = V7State::new();
    assert_eq!(state.try_next(1_000, || 0x100).unwrap(), (1_000, 0x100));
    // Seed closure must not be consulted again in the same ms.
    assert_eq!(
        state.try_next(1_000, || panic!("seed reused")).unwrap(),
        (1_000, 0x101)
    );
    assert_eq!(state.try_next(1_000, || 0).unwrap(), (1_000, 0x102));
    // A new millisecond reseeds.
    assert_eq!(state.try_next(1_001, || 0x005).unwrap(), (1_001, 0x005));
}

#[test]
fn v7_clock_going_backwards_still_increases() {
    let mut state = V7State::new();
    let first = state.try_next(2_000, || 0xabc).unwrap();
    // Wall clock steps back 500 ms: timestamp clamps, counter grows.
    let second = state.try_next(1_500, || panic!("seed reused")).unwrap();
    assert_eq!(second, (2_000, 0xabd));
    assert!(second > first);
    // And stays clamped until the clock passes the last ms used.
    assert_eq!(state.try_next(1_999, || 0).unwrap(), (2_000, 0xabe));
    assert_eq!(state.try_next(2_001, || 0).unwrap(), (2_001, 0));
}

#[test]
fn v7_counter_exhaustion_signals_wait_not_wrap() {
    let mut state = V7State::new();
    assert_eq!(state.try_next(5_000, || 0xffe).unwrap(), (5_000, 0xffe));
    assert_eq!(state.try_next(5_000, || 0).unwrap(), (5_000, 0xfff));
    let err = state.try_next(5_000, || 0).unwrap_err();
    assert_eq!(err.last_ms, 5_000);
    // Still exhausted while the clock has not passed last_ms...
    assert!(state.try_next(4_999, || 0).is_err());
    // ...and recovers with a fresh seed in the next millisecond.
    assert_eq!(state.try_next(5_001, || 0x123).unwrap(), (5_001, 0x123));
}

#[test]
fn v7_seed_is_masked_to_12_bits() {
    let mut state = V7State::new();
    assert_eq!(state.try_next(7, || 0xffff).unwrap(), (7, 0xfff));
}

#[test]
fn v7_uuids_from_state_are_strictly_increasing() {
    // Same-ms counter increments dominate rand_b: even with rand_b
    // decreasing, the UUIDs increase.
    let mut state = V7State::new();
    let mut prev: Option<Uuid> = None;
    for i in 0..500u64 {
        let (ts, counter) = state.try_next(9_999, || 0).unwrap();
        let u = Uuid::new_v7_from_parts(ts, counter, u64::MAX - i);
        if let Some(p) = prev {
            assert!(u > p, "{u} should exceed {p}");
            assert!(u.to_string() > p.to_string());
        }
        prev = Some(u);
    }
}

// ---- generator (real /dev/urandom) ----------------------------------

#[test]
fn generated_v4_shape_and_uniqueness_large_batch() {
    let mut gen = Generator::new().unwrap();
    let mut seen = HashSet::with_capacity(200_000);
    for _ in 0..200_000 {
        let u = gen.next_v4().unwrap();
        assert_eq!(u.version(), Some(4));
        assert_eq!(u.variant(), Variant::Rfc9562);
        assert!(seen.insert(u), "duplicate v4 generated: {u}");
    }
    assert_eq!(seen.len(), 200_000);
}

#[test]
fn generated_v7_strictly_increasing_and_unique() {
    let mut gen = Generator::new().unwrap();
    let mut prev: Option<Uuid> = None;
    let mut seen = HashSet::with_capacity(100_000);
    for _ in 0..100_000 {
        let u = gen.next_v7().unwrap();
        assert_eq!(u.version(), Some(7));
        assert_eq!(u.variant(), Variant::Rfc9562);
        if let Some(p) = prev {
            assert!(u > p, "v7 not increasing: {p} then {u}");
        }
        assert!(seen.insert(u));
        prev = Some(u);
    }
}

#[test]
fn generated_v7_timestamp_is_current() {
    let mut gen = Generator::new().unwrap();
    let before = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let u = gen.next_v7().unwrap();
    let after = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let ts = u.unix_ts_ms().unwrap();
    assert!((before..=after).contains(&ts), "ts {ts} not in {before}..={after}");
}

// ---- CLI -------------------------------------------------------------

fn cli(args: &[&str], stdin_data: &[u8]) -> (i32, String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_uuid-tool"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(stdin_data).unwrap();
    let out = child.wait_with_output().unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn cli_gen_v4_and_v7_counts() {
    let (code, stdout, _) = cli(&["gen", "v4", "-n", "50"], b"");
    assert_eq!(code, 0);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 50);
    for line in &lines {
        assert_eq!(Uuid::parse(line).unwrap().version(), Some(4));
    }
    let (code, stdout, _) = cli(&["gen", "v7", "--count=50"], b"");
    assert_eq!(code, 0);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 50);
    for pair in lines.windows(2) {
        assert!(pair[1] > pair[0], "CLI v7 output not increasing");
    }
    // Default: one v4.
    let (code, stdout, _) = cli(&["gen"], b"");
    assert_eq!(code, 0);
    assert_eq!(stdout.lines().count(), 1);
    // Zero is allowed and prints nothing.
    let (code, stdout, _) = cli(&["gen", "v4", "-n", "0"], b"");
    assert_eq!((code, stdout.as_str()), (0, ""));
}

#[test]
fn cli_inspect_v7_and_invalid() {
    let (code, stdout, _) = cli(
        &["inspect", "017f22e2-79b0-7cc3-98c4-dc0c0c07398f"],
        b"",
    );
    assert_eq!(code, 0);
    assert!(stdout.contains("version: 7"), "{stdout}");
    assert!(stdout.contains("timestamp_unix_ms: 1645557742000"), "{stdout}");
    assert!(stdout.contains("timestamp: 2022-02-22T19:22:22.000Z"), "{stdout}");

    let (code, _, stderr) = cli(&["parse", "not-a-uuid"], b"");
    assert_eq!(code, 1);
    assert!(stderr.contains("offset"), "{stderr}");
}

#[test]
fn cli_validate_stdin_exit_codes_and_summary() {
    let input = b"550e8400-e29b-41d4-a716-446655440000\n\
                  017f22e2-79b0-7cc3-98c4-dc0c0c07398f\n\
                  \n\
                  550e8400-e29b-01d4-a716-446655440000\n";
    let (code, stdout, stderr) = cli(&["validate"], input);
    assert_eq!(code, 1);
    assert!(stdout.contains("OK 550e8400-e29b-41d4-a716-446655440000"), "{stdout}");
    assert!(stdout.contains("INVALID 550e8400-e29b-01d4-a716-446655440000"), "{stdout}");
    assert!(stdout.contains("offset 14"), "{stdout}");
    assert!(stderr.contains("2 valid, 1 invalid"), "{stderr}");

    let (code, stdout, stderr) = cli(
        &["validate", "-q"],
        b"550e8400-e29b-41d4-a716-446655440000\r\n",
    );
    assert_eq!(code, 0);
    assert_eq!(stdout, "");
    assert!(stderr.contains("1 valid, 0 invalid"), "{stderr}");
}

#[test]
fn cli_validate_arguments() {
    let (code, stdout, _) = cli(
        &[
            "validate",
            "550e8400-e29b-41d4-a716-446655440000",
            "00000000-0000-0000-0000-000000000000",
        ],
        b"",
    );
    assert_eq!(code, 0);
    assert_eq!(stdout.matches("OK ").count(), 2);
}

#[test]
fn cli_usage_errors_exit_2() {
    for args in [
        vec!["bogus"],
        vec!["gen", "v9"],
        vec!["gen", "-n"],
        vec!["gen", "-n", "-1"],
        vec!["gen", "-n", "abc"],
        vec!["parse"],
    ] {
        let (code, _, _) = cli(&args, b"");
        assert_eq!(code, 2, "{args:?}");
    }
    let (code, stdout, _) = cli(&["--help"], b"");
    assert_eq!(code, 0);
    assert!(stdout.contains("usage: uuid-tool"), "{stdout}");
}
