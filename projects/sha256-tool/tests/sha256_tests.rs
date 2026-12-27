//! Correctness tests: NIST/FIPS 180-4 example vectors, padding-boundary
//! lengths (expected values cross-checked against Python hashlib),
//! streaming-vs-one-shot equality across chunk boundaries, short-read
//! readers, and the CLI's sha256sum-compatible output format.

use std::io::{self, Cursor, Read, Write};
use std::process::{Command, Stdio};

use sha256_tool::{hash_reader, sha256, sha256_hex, to_hex, Sha256};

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

fn streamed(data: &[u8], chunk: usize) -> String {
    let mut hasher = Sha256::new();
    for part in data.chunks(chunk.max(1)) {
        hasher.update(part);
    }
    hasher.finalize_hex()
}

// ---- NIST / FIPS 180-4 example vectors ------------------------------------

#[test]
fn nist_empty() {
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
}

#[test]
fn nist_abc() {
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn nist_448_bit_message() {
    // 56 bytes: the shortest message whose padding spills into a second block.
    assert_eq!(
        sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
}

#[test]
fn nist_896_bit_message() {
    assert_eq!(
        sha256_hex(
            b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmno\
              ijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu"
        ),
        "cf5b16a778af8380036ce59e7b0492370b249b11e8f07a51afac45037afee9d1"
    );
}

#[test]
fn nist_million_a() {
    // One million 'a' bytes, fed in odd-sized chunks on purpose.
    let mut hasher = Sha256::new();
    let chunk = [b'a'; 997];
    let mut fed = 0usize;
    while fed < 1_000_000 {
        let n = chunk.len().min(1_000_000 - fed);
        hasher.update(&chunk[..n]);
        fed += n;
    }
    assert_eq!(
        hasher.finalize_hex(),
        "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
    );
}

// ---- Padding boundaries -----------------------------------------------------
// Expected values for 'a' * n, cross-checked against Python hashlib.
// 55 is the longest message that pads inside one block; 56 forces a second
// padding block; 64 is exactly one full block; 119/120 repeat the edge in
// the second block.

#[test]
fn padding_boundary_lengths() {
    let cases: &[(usize, &str)] = &[
        (55, "9f4390f8d30c2dd92ec9f095b65e2b9ae9b0a925a5258e241c9f1e910f734318"),
        (56, "b35439a4ac6f0948b6d6f9e3c6af0f5f590ce20f1bde7090ef7970686ec6738a"),
        (57, "f13b2d724659eb3bf47f2dd6af1accc87b81f09f59f2b75e5c0bed6589dfe8c6"),
        (63, "7d3e74a05d7db15bce4ad9ec0658ea98e3f06eeecf16b4c6fff2da457ddc2f34"),
        (64, "ffe054fe7ae0cb6dc65c3af9b61d5209f439851db43d0ba5997337df154668eb"),
        (65, "635361c48bb9eab14198e76ea8ab7f1a41685d6ad62aa9146d301d4f17eb0ae0"),
        (119, "31eba51c313a5c08226adf18d4a359cfdfd8d2e816b13f4af952f7ea6584dcfb"),
        (120, "2f3d335432c70b580af0e8e1b3674a7c020d683aa5f73aaaedfdc55af904c21c"),
        (127, "c57e9278af78fa3cab38667bef4ce29d783787a2f731d4e12200270f0c32320a"),
        (128, "6836cf13bac400e9105071cd6af47084dfacad4e5e302c94bfed24e013afb73e"),
        (129, "c12cb024a2e5551cca0e08fce8f1c5e314555cc3fef6329ee994a3db752166ae"),
    ];
    for (n, expected) in cases {
        assert_eq!(&sha256_hex(&vec![b'a'; *n]), expected, "length {n}");
    }
}

// ---- Streaming vs one-shot --------------------------------------------------

#[test]
fn streaming_matches_one_shot_all_chunk_sizes() {
    let data = sample_bytes(10_000);
    let expected = sha256_hex(&data);
    for chunk in [1usize, 2, 3, 7, 31, 55, 56, 63, 64, 65, 100, 127, 128, 1000, 4096] {
        assert_eq!(streamed(&data, chunk), expected, "chunk size {chunk}");
    }
}

#[test]
fn streaming_every_split_point() {
    // Two updates split at every possible position of a 200-byte message.
    let data = sample_bytes(200);
    let expected = sha256_hex(&data);
    for split in 0..=data.len() {
        let mut hasher = Sha256::new();
        hasher.update(&data[..split]);
        hasher.update(&data[split..]);
        assert_eq!(hasher.finalize_hex(), expected, "split at {split}");
    }
}

#[test]
fn empty_updates_are_noops() {
    let mut hasher = Sha256::new();
    hasher.update(b"");
    hasher.update(b"ab");
    hasher.update(b"");
    hasher.update(b"c");
    hasher.update(b"");
    assert_eq!(hasher.finalize_hex(), sha256_hex(b"abc"));
}

#[test]
fn cloned_hasher_forks_state() {
    let mut hasher = Sha256::new();
    hasher.update(b"common prefix ");
    let mut fork = hasher.clone();
    hasher.update(b"one");
    fork.update(b"two");
    assert_eq!(hasher.finalize_hex(), sha256_hex(b"common prefix one"));
    assert_eq!(fork.finalize_hex(), sha256_hex(b"common prefix two"));
}

#[test]
fn distinct_inputs_distinct_digests() {
    // Every single-byte input hashes differently (no truncation bug).
    let mut seen = std::collections::HashSet::new();
    for b in 0u8..=255 {
        assert!(seen.insert(sha256(&[b])));
    }
    assert_eq!(seen.len(), 256);
}

#[test]
fn hex_is_64_lowercase_chars() {
    let hex = to_hex(&sha256(&sample_bytes(1234)));
    assert_eq!(hex.len(), 64);
    assert!(hex.chars().all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)));
}

// ---- hash_reader ------------------------------------------------------------

/// A reader that never returns more than `max` bytes per read call,
/// simulating pipes and other short-read sources.
struct ShortReader {
    data: Cursor<Vec<u8>>,
    max: usize,
}

impl Read for ShortReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let cap = buf.len().min(self.max);
        self.data.read(&mut buf[..cap])
    }
}

#[test]
fn hash_reader_counts_bytes_and_matches() {
    let data = sample_bytes(300_000);
    let (digest, bytes) = hash_reader(Cursor::new(data.clone())).unwrap();
    assert_eq!(bytes, 300_000);
    assert_eq!(to_hex(&digest), sha256_hex(&data));
}

#[test]
fn hash_reader_short_reads() {
    let data = sample_bytes(50_000);
    for max in [1usize, 13, 64, 65, 8192] {
        let reader = ShortReader {
            data: Cursor::new(data.clone()),
            max,
        };
        let (digest, bytes) = hash_reader(reader).unwrap();
        assert_eq!(bytes, 50_000, "max read {max}");
        assert_eq!(to_hex(&digest), sha256_hex(&data), "max read {max}");
    }
}

#[test]
fn hash_reader_empty() {
    let (digest, bytes) = hash_reader(Cursor::new(Vec::new())).unwrap();
    assert_eq!(bytes, 0);
    assert_eq!(
        to_hex(&digest),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
}

// ---- CLI --------------------------------------------------------------------

fn run_cli(args: &[&str], stdin_data: &[u8]) -> (i32, String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_sha256-tool"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn sha256-tool");
    child.stdin.take().unwrap().write_all(stdin_data).unwrap();
    let out = child.wait_with_output().unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

#[test]
fn cli_stdin_format() {
    let (code, stdout, _) = run_cli(&[], b"abc");
    assert_eq!(code, 0);
    assert_eq!(
        stdout,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  -\n"
    );
    // Explicit "-" behaves the same.
    let (code, stdout, _) = run_cli(&["-"], b"abc");
    assert_eq!(code, 0);
    assert!(stdout.ends_with("  -\n"));
}

#[test]
fn cli_files_and_missing_file() {
    let dir = std::env::temp_dir().join(format!("sha256-tool-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f1 = dir.join("one.bin");
    let f2 = dir.join("two.bin");
    std::fs::write(&f1, sample_bytes(5000)).unwrap();
    std::fs::write(&f2, b"").unwrap();

    let (code, stdout, _) = run_cli(
        &[f1.to_str().unwrap(), f2.to_str().unwrap()],
        b"",
    );
    assert_eq!(code, 0);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(
        lines[0],
        format!("{}  {}", sha256_hex(&sample_bytes(5000)), f1.display())
    );
    assert_eq!(
        lines[1],
        format!(
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  {}",
            f2.display()
        )
    );

    // Missing file: reported on stderr, exit 1, other files still hashed.
    let missing = dir.join("nope.bin");
    let (code, stdout, stderr) = run_cli(
        &[missing.to_str().unwrap(), f2.to_str().unwrap()],
        b"",
    );
    assert_eq!(code, 1);
    assert_eq!(stdout.lines().count(), 1);
    assert!(stderr.contains("nope.bin"), "stderr was: {stderr}");

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn cli_unknown_option_is_usage_error() {
    let (code, _, stderr) = run_cli(&["--bogus"], b"");
    assert_eq!(code, 2);
    assert!(stderr.contains("unknown option"));
}

#[test]
fn cli_help() {
    let (code, stdout, _) = run_cli(&["--help"], b"");
    assert_eq!(code, 0);
    assert!(stdout.contains("usage: sha256-tool"));
}
