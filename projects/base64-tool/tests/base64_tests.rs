//! Correctness tests: RFC 4648 test vectors, roundtrip property tests
//! on seeded random data at every length class, streaming across chunk
//! boundaries (short-read readers), strict-decode rejection cases with
//! pinned error positions, wrapping, URL-safe alphabet, and the CLI.
//!
//! Expected encodings beyond the RFC vectors were cross-checked
//! against Python's `base64` module (bench/oracle_check.py and
//! bench/run_bench.py do the same comparison live).

use std::io::{self, Cursor, Read, Write};
use std::process::{Command, Stdio};

use base64_tool::{
    decode, decode_stream, encode, encode_stream, encode_with_options, Alphabet, DecodeError,
    DecodeOptions, EncodeOptions,
};

/// Deterministic pseudo-random bytes (xorshift64*), so tests need no files.
fn sample_bytes(n: usize) -> Vec<u8> {
    let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
    (0..n)
        .map(|_| {
            state ^= state >> 12;
            state ^= state << 25;
            state ^= state >> 27;
            (state.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 56) as u8
        })
        .collect()
}

fn std_opts() -> DecodeOptions {
    DecodeOptions::default()
}

fn url_opts() -> DecodeOptions {
    DecodeOptions {
        alphabet: Alphabet::UrlSafe,
        ignore_whitespace: false,
    }
}

/// A reader that never returns more than `max` bytes per call, to
/// force groups and padding to split across chunk boundaries.
struct ShortReader {
    data: Cursor<Vec<u8>>,
    max: usize,
}

impl Read for ShortReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let limit = buf.len().min(self.max);
        self.data.read(&mut buf[..limit])
    }
}

fn streamed_encode(data: &[u8], chunk: usize, options: EncodeOptions) -> Vec<u8> {
    let reader = ShortReader {
        data: Cursor::new(data.to_vec()),
        max: chunk.max(1),
    };
    let mut out = Vec::new();
    let read = encode_stream(reader, &mut out, options).unwrap();
    assert_eq!(read, data.len() as u64);
    out
}

fn streamed_decode(data: &[u8], chunk: usize, options: DecodeOptions) -> Vec<u8> {
    let reader = ShortReader {
        data: Cursor::new(data.to_vec()),
        max: chunk.max(1),
    };
    let mut out = Vec::new();
    decode_stream(reader, &mut out, options).unwrap();
    out
}

// ---- RFC 4648 section 10 test vectors --------------------------------------

const RFC_VECTORS: &[(&[u8], &str)] = &[
    (b"", ""),
    (b"f", "Zg=="),
    (b"fo", "Zm8="),
    (b"foo", "Zm9v"),
    (b"foob", "Zm9vYg=="),
    (b"fooba", "Zm9vYmE="),
    (b"foobar", "Zm9vYmFy"),
];

#[test]
fn rfc4648_vectors_encode() {
    for (plain, encoded) in RFC_VECTORS {
        assert_eq!(encode(plain, Alphabet::Standard), *encoded, "encode {plain:?}");
    }
}

#[test]
fn rfc4648_vectors_decode() {
    for (plain, encoded) in RFC_VECTORS {
        assert_eq!(
            decode(encoded.as_bytes(), std_opts()).unwrap(),
            *plain,
            "decode {encoded:?}"
        );
    }
}

#[test]
fn known_binary_vectors() {
    // Cross-checked against Python base64.b64encode / urlsafe_b64encode.
    assert_eq!(encode(&[0x00], Alphabet::Standard), "AA==");
    assert_eq!(encode(&[0xff], Alphabet::Standard), "/w==");
    assert_eq!(encode(&[0xff, 0xff], Alphabet::Standard), "//8=");
    assert_eq!(encode(&[0xfb, 0xff, 0xfe], Alphabet::Standard), "+//+");
    assert_eq!(encode(&[0xfb, 0xff, 0xfe], Alphabet::UrlSafe), "-__-");
    assert_eq!(encode(b"hello world", Alphabet::Standard), "aGVsbG8gd29ybGQ=");
    assert_eq!(
        decode(b"aGVsbG8gd29ybGQ=", std_opts()).unwrap(),
        b"hello world"
    );
}

#[test]
fn padding_shape_by_length_mod_3() {
    // Padding only at the end, and only as much as the remainder needs.
    assert_eq!(encode(b"a", Alphabet::Standard), "YQ==");
    assert_eq!(encode(b"ab", Alphabet::Standard), "YWI=");
    assert_eq!(encode(b"abc", Alphabet::Standard), "YWJj");
    assert_eq!(encode(b"abcd", Alphabet::Standard), "YWJjZA==");
    assert_eq!(encode(b"abcde", Alphabet::Standard), "YWJjZGU=");
    assert_eq!(encode(b"abcdef", Alphabet::Standard), "YWJjZGVm");
}

// ---- roundtrip properties ----------------------------------------------------

#[test]
fn roundtrip_every_length_0_to_300() {
    for len in 0..=300usize {
        let data = sample_bytes(len);
        for alphabet in [Alphabet::Standard, Alphabet::UrlSafe] {
            let encoded = encode(&data, alphabet);
            assert_eq!(encoded.len(), len.div_ceil(3) * 4, "len {len}");
            let opts = DecodeOptions {
                alphabet,
                ignore_whitespace: false,
            };
            assert_eq!(decode(encoded.as_bytes(), opts).unwrap(), data, "len {len}");
        }
    }
}

#[test]
fn roundtrip_large_lengths_all_mod_3() {
    for len in [999, 1000, 1001, 4095, 4096, 4097, 9998, 9999, 10000, 65537] {
        let data = sample_bytes(len);
        let encoded = encode(&data, Alphabet::Standard);
        assert_eq!(decode(encoded.as_bytes(), std_opts()).unwrap(), data, "len {len}");
    }
}

#[test]
fn roundtrip_all_byte_values() {
    let data: Vec<u8> = (0..=255u8).collect();
    for alphabet in [Alphabet::Standard, Alphabet::UrlSafe] {
        let encoded = encode(&data, alphabet);
        let opts = DecodeOptions {
            alphabet,
            ignore_whitespace: false,
        };
        assert_eq!(decode(encoded.as_bytes(), opts).unwrap(), data);
    }
    // Repeated all-bytes, length not a multiple of 3.
    let data: Vec<u8> = (0..1024).map(|i| (i % 256) as u8).collect();
    let encoded = encode(&data, Alphabet::Standard);
    assert_eq!(decode(encoded.as_bytes(), std_opts()).unwrap(), data);
}

// ---- wrapping ------------------------------------------------------------------

#[test]
fn wrap_default_76_columns() {
    // 57 input bytes encode to exactly one 76-column line.
    let one_line = encode_with_options(&sample_bytes(57), EncodeOptions::default());
    assert_eq!(one_line.len(), 77);
    assert!(one_line.ends_with('\n'));
    assert_eq!(one_line.matches('\n').count(), 1);

    // 58 bytes spill onto a second, short line; every line ends in \n.
    let two_lines = encode_with_options(&sample_bytes(58), EncodeOptions::default());
    let lines: Vec<&str> = two_lines.split_inclusive('\n').collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].len(), 77);
    assert_eq!(lines[1].len(), 5); // 2 chars + "==" + "\n"
    assert!(lines[1].ends_with("==\n"));

    // 114 bytes: two full lines, no extra blank line at the end.
    let full = encode_with_options(&sample_bytes(114), EncodeOptions::default());
    assert_eq!(full.len(), 2 * 77);
    assert!(!full.ends_with("\n\n"));
}

#[test]
fn wrap_empty_input_is_empty() {
    assert_eq!(encode_with_options(b"", EncodeOptions::default()), "");
    assert_eq!(
        encode_with_options(
            b"",
            EncodeOptions {
                alphabet: Alphabet::Standard,
                wrap: None
            }
        ),
        ""
    );
}

#[test]
fn no_wrap_has_no_newline() {
    let options = EncodeOptions {
        alphabet: Alphabet::Standard,
        wrap: None,
    };
    let encoded = encode_with_options(&sample_bytes(500), options);
    assert!(!encoded.contains('\n'));
    // wrap: Some(0) is the same as None (coreutils -w 0).
    let zero = EncodeOptions {
        alphabet: Alphabet::Standard,
        wrap: Some(0),
    };
    assert_eq!(encode_with_options(&sample_bytes(500), zero), encoded);
}

#[test]
fn wrap_custom_widths() {
    for width in [1usize, 4, 5, 8, 76, 100] {
        let options = EncodeOptions {
            alphabet: Alphabet::Standard,
            wrap: Some(width),
        };
        let data = sample_bytes(200);
        let encoded = encode_with_options(&data, options);
        for line in encoded.split_inclusive('\n') {
            assert!(line.ends_with('\n'), "width {width}: line {line:?}");
            assert!(line.len() - 1 <= width, "width {width}: line {line:?}");
        }
        // Stripping the line breaks gives the unwrapped encoding, and
        // the wrapped form decodes straight back.
        assert_eq!(encoded.replace('\n', ""), encode(&data, Alphabet::Standard));
        assert_eq!(decode(encoded.as_bytes(), std_opts()).unwrap(), data);
    }
}

// ---- strict decode ---------------------------------------------------------------

#[test]
fn decode_accepts_line_breaks_as_framing() {
    assert_eq!(decode(b"Zm9v\nYmFy\n", std_opts()).unwrap(), b"foobar");
    assert_eq!(decode(b"Zm9v\r\nYmFy\r\n", std_opts()).unwrap(), b"foobar");
    assert_eq!(decode(b"Zg==\n", std_opts()).unwrap(), b"f");
    assert_eq!(decode(b"Zg\n==\n", std_opts()).unwrap(), b"f");
    assert_eq!(decode(b"\n\n", std_opts()).unwrap(), b"");
    assert_eq!(decode(b"", std_opts()).unwrap(), b"");
}

#[test]
fn decode_strict_rejects_spaces_and_tabs() {
    assert_eq!(
        decode(b"Zm9v YmFy", std_opts()),
        Err(DecodeError::InvalidByte {
            byte: b' ',
            position: 4
        })
    );
    assert_eq!(
        decode(b"\tZg==", std_opts()),
        Err(DecodeError::InvalidByte {
            byte: b'\t',
            position: 0
        })
    );
}

#[test]
fn decode_ignore_whitespace_is_explicit_opt_in() {
    let opts = DecodeOptions {
        alphabet: Alphabet::Standard,
        ignore_whitespace: true,
    };
    assert_eq!(decode(b" Zm9v\t YmFy \n", opts).unwrap(), b"foobar");
    assert_eq!(decode(b"Z g = =", opts).unwrap(), b"f");
    // Other invalid characters are still rejected in this mode.
    assert!(matches!(
        decode(b"Zm9v!mFy", opts),
        Err(DecodeError::InvalidByte { byte: b'!', .. })
    ));
}

#[test]
fn decode_rejects_invalid_characters_with_position() {
    assert_eq!(
        decode(b"Zm9!", std_opts()),
        Err(DecodeError::InvalidByte {
            byte: b'!',
            position: 3
        })
    );
    // Position counts every input byte, line breaks included.
    assert_eq!(
        decode(b"Zm9v\nYm!y", std_opts()),
        Err(DecodeError::InvalidByte {
            byte: b'!',
            position: 7
        })
    );
    // Non-ASCII bytes are invalid too.
    assert!(matches!(
        decode(&[b'Z', b'm', 0x80, b'v'], std_opts()),
        Err(DecodeError::InvalidByte {
            byte: 0x80,
            position: 2
        })
    ));
}

#[test]
fn alphabets_reject_each_others_characters() {
    // '+' and '/' are not URL-safe; '-' and '_' are not standard.
    assert!(matches!(
        decode(b"+//+", url_opts()),
        Err(DecodeError::InvalidByte { byte: b'+', .. })
    ));
    assert!(matches!(
        decode(b"-__-", std_opts()),
        Err(DecodeError::InvalidByte { byte: b'-', .. })
    ));
    assert_eq!(decode(b"-__-", url_opts()).unwrap(), [0xfb, 0xff, 0xfe]);
    assert_eq!(decode(b"+//+", std_opts()).unwrap(), [0xfb, 0xff, 0xfe]);
}

#[test]
fn decode_rejects_bad_padding() {
    for (input, position) in [
        (&b"="[..], 0),
        (b"====", 0),
        (b"Z===", 1),
        (b"Zm=v", 3), // single pad, then data
        (b"Zm9v====", 4),
    ] {
        assert_eq!(
            decode(input, std_opts()),
            Err(DecodeError::InvalidPadding { position }),
            "input {input:?}"
        );
    }
}

#[test]
fn decode_rejects_data_after_padding() {
    assert_eq!(
        decode(b"Zg==Zg==", std_opts()),
        Err(DecodeError::DataAfterPadding { position: 4 })
    );
    assert_eq!(
        decode(b"Zm8=Zm8=", std_opts()),
        Err(DecodeError::DataAfterPadding { position: 4 })
    );
    // Even padding after padding is data after padding.
    assert_eq!(
        decode(b"Zg===", std_opts()),
        Err(DecodeError::DataAfterPadding { position: 4 })
    );
}

#[test]
fn decode_rejects_truncated_unpadded_input() {
    for (input, pending) in [
        (&b"Z"[..], 1),
        (b"Zg", 2),
        (b"Zm9", 3),
        (b"Zm9vYg", 2),
        (b"Zg=", 2), // one pad short of a complete final group
    ] {
        assert_eq!(
            decode(input, std_opts()),
            Err(DecodeError::Truncated { pending }),
            "input {input:?}"
        );
    }
}

#[test]
fn decode_rejects_non_canonical_trailing_bits() {
    // 'f' is Zg==; Zh== has non-zero unused bits in 'h'. Python's
    // b64decode and coreutils accept Zh==; strict decode does not.
    assert_eq!(
        decode(b"Zh==", std_opts()),
        Err(DecodeError::NonCanonical { position: 1 })
    );
    // 'fo' is Zm8=; Zm9= has non-zero unused bits in '9'.
    assert_eq!(
        decode(b"Zm9=", std_opts()),
        Err(DecodeError::NonCanonical { position: 2 })
    );
    assert_eq!(decode(b"Zg==", std_opts()).unwrap(), b"f");
    assert_eq!(decode(b"Zm8=", std_opts()).unwrap(), b"fo");
}

// ---- streaming -------------------------------------------------------------------

#[test]
fn streaming_encode_chunk_boundaries_invisible() {
    for len in [0usize, 1, 2, 3, 56, 57, 58, 114, 115, 1000] {
        let data = sample_bytes(len);
        for chunk in [1usize, 2, 3, 5, 7, 64, 4096] {
            for options in [
                EncodeOptions::default(),
                EncodeOptions {
                    alphabet: Alphabet::Standard,
                    wrap: None,
                },
                EncodeOptions {
                    alphabet: Alphabet::UrlSafe,
                    wrap: Some(8),
                },
            ] {
                assert_eq!(
                    streamed_encode(&data, chunk, options),
                    encode_with_options(&data, options).into_bytes(),
                    "len {len} chunk {chunk} options {options:?}"
                );
            }
        }
    }
}

#[test]
fn streaming_decode_chunk_boundaries_invisible() {
    for len in [0usize, 1, 2, 3, 56, 57, 58, 114, 115, 1000] {
        let data = sample_bytes(len);
        // Wrapped encoding, so line breaks and padding also split
        // across reads at small chunk sizes.
        let encoded = encode_with_options(&data, EncodeOptions::default());
        for chunk in [1usize, 2, 3, 4, 5, 7, 64, 4096] {
            assert_eq!(
                streamed_decode(encoded.as_bytes(), chunk, std_opts()),
                data,
                "len {len} chunk {chunk}"
            );
        }
    }
}

#[test]
fn streaming_decode_error_position_across_chunks() {
    // The invalid byte sits in a later chunk; its offset is global.
    let mut encoded = encode(&sample_bytes(300), Alphabet::Standard).into_bytes();
    encoded[250] = b'!';
    let reader = ShortReader {
        data: Cursor::new(encoded),
        max: 7,
    };
    let mut out = Vec::new();
    let err = decode_stream(reader, &mut out, std_opts()).unwrap_err();
    assert_eq!(
        err.to_string(),
        "invalid character '!' at input offset 250"
    );
}

#[test]
fn streaming_roundtrip_large() {
    let data = sample_bytes(1_000_003); // not a multiple of 3
    let encoded = streamed_encode(&data, 65_537, EncodeOptions::default());
    let decoded = streamed_decode(&encoded, 65_537, std_opts());
    assert_eq!(decoded, data);
}

// ---- CLI ---------------------------------------------------------------------------

fn run_cli(args: &[&str], stdin_data: &[u8]) -> (i32, Vec<u8>, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_base64-tool"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(stdin_data).unwrap();
    let output = child.wait_with_output().unwrap();
    (
        output.status.code().unwrap_or(-1),
        output.stdout,
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn cli_encode_stdin_default_wrap() {
    let (code, out, _) = run_cli(&[], b"foobar");
    assert_eq!(code, 0);
    assert_eq!(out, b"Zm9vYmFy\n");
    // Empty stdin: empty output, no lone newline.
    let (code, out, _) = run_cli(&[], b"");
    assert_eq!(code, 0);
    assert_eq!(out, b"");
}

#[test]
fn cli_encode_no_wrap_and_wrap_width() {
    let (code, out, _) = run_cli(&["--no-wrap"], b"foobar");
    assert_eq!((code, out.as_slice()), (0, b"Zm9vYmFy".as_slice()));
    let (code, out, _) = run_cli(&["-w", "4"], b"foobar");
    assert_eq!((code, out.as_slice()), (0, b"Zm9v\nYmFy\n".as_slice()));
    let (code, out, _) = run_cli(&["-w0"], b"foobar");
    assert_eq!((code, out.as_slice()), (0, b"Zm9vYmFy".as_slice()));
    let (code, out, _) = run_cli(&["--wrap=8"], b"foobarfoobar");
    assert_eq!(code, 0);
    assert_eq!(out, b"Zm9vYmFy\nZm9vYmFy\n");
}

#[test]
fn cli_decode_stdin_and_whitespace_flag() {
    let (code, out, _) = run_cli(&["-d"], b"Zm9vYmFy\n");
    assert_eq!((code, out.as_slice()), (0, b"foobar".as_slice()));
    // Spaces are an error without the flag...
    let (code, _, stderr) = run_cli(&["-d"], b"Zm9v YmFy");
    assert_eq!(code, 1);
    assert!(stderr.contains("input offset 4"), "stderr: {stderr}");
    // ...and accepted with it.
    let (code, out, _) = run_cli(&["-d", "--ignore-whitespace"], b"Zm9v YmFy");
    assert_eq!((code, out.as_slice()), (0, b"foobar".as_slice()));
}

#[test]
fn cli_decode_invalid_exits_1() {
    let (code, _, stderr) = run_cli(&["--decode"], b"Zh==");
    assert_eq!(code, 1);
    assert!(stderr.contains("non-canonical"), "stderr: {stderr}");
    let (code, _, stderr) = run_cli(&["-d"], b"Zg");
    assert_eq!(code, 1);
    assert!(stderr.contains("truncated"), "stderr: {stderr}");
}

#[test]
fn cli_url_safe_roundtrip() {
    let (code, out, _) = run_cli(&["--url-safe", "--no-wrap"], &[0xfb, 0xff, 0xfe]);
    assert_eq!((code, out.as_slice()), (0, b"-__-".as_slice()));
    let (code, out, _) = run_cli(&["--url-safe", "-d"], b"-__-");
    assert_eq!((code, out.as_slice()), (0, [0xfb, 0xff, 0xfe].as_slice()));
    // Standard-alphabet characters are rejected in URL-safe mode.
    let (code, _, _) = run_cli(&["--url-safe", "-d"], b"+//+");
    assert_eq!(code, 1);
}

#[test]
fn cli_file_input() {
    let dir = std::env::temp_dir().join(format!("base64-tool-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("data.bin");
    std::fs::write(&path, sample_bytes(1000)).unwrap();
    let path_str = path.to_str().unwrap().to_string();

    let (code, out, _) = run_cli(&[&path_str], b"");
    assert_eq!(code, 0);
    assert_eq!(
        out,
        encode_with_options(&sample_bytes(1000), EncodeOptions::default()).into_bytes()
    );

    // Explicit '-' reads stdin even with other options present.
    let (code, out, _) = run_cli(&["-d", "-"], b"Zm9v\n");
    assert_eq!((code, out.as_slice()), (0, b"foo".as_slice()));

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn cli_missing_file_exits_1() {
    let (code, out, stderr) = run_cli(&["/nonexistent/base64-tool-nope.bin"], b"");
    assert_eq!(code, 1);
    assert!(out.is_empty());
    assert!(stderr.contains("base64-tool-nope.bin"), "stderr: {stderr}");
}

#[test]
fn cli_usage_errors_exit_2() {
    for args in [
        vec!["--bogus"],
        vec!["-w"],
        vec!["-w", "abc"],
        vec!["-w", "-1"],
        vec!["-d", "-w", "76"],          // wrap is encode-only
        vec!["--ignore-whitespace"],     // decode-only flag
        vec!["a.bin", "b.bin"],          // one file at most
    ] {
        let (code, _, stderr) = run_cli(&args, b"");
        assert_eq!(code, 2, "args {args:?}");
        assert!(stderr.contains("usage:"), "args {args:?} stderr: {stderr}");
    }
}

#[test]
fn cli_help() {
    let (code, out, _) = run_cli(&["--help"], b"");
    assert_eq!(code, 0);
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("usage: base64-tool"));
    assert!(text.contains("--ignore-whitespace"));
}
