use std::env;
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::process::ExitCode;

use uuid_tool::{format_iso8601_utc, Generator, Uuid};

const USAGE: &str = "\
uuid-tool — generate and inspect UUIDs (RFC 9562), strict canonical form

usage: uuid-tool gen [v4|v7] [-n|--count N]
       uuid-tool parse UUID [UUID...]
       uuid-tool inspect UUID [UUID...]
       uuid-tool validate [-q|--quiet] [UUID...]

  gen        print N UUIDs (default v4, N=1), one per line. v7 UUIDs
             from one run are strictly increasing.
  parse      strict-parse each UUID and print its fields (same as
             inspect). Canonical form only: 36 chars, hyphens at
             8/13/18/23, version 1-8, RFC variant; nil and max UUIDs
             accepted. Braces, urn: prefixes and hyphen-less forms
             are rejected with the error offset.
  validate   check UUIDs from arguments, or one per line from stdin
             when no arguments are given (empty lines skipped).
             Prints OK/INVALID per UUID unless -q; summary on stderr.

Exit codes: 0 = success / all valid, 1 = invalid UUID or I/O error,
2 = usage error.";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match run(&args) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("uuid-tool: {message}");
            ExitCode::from(2)
        }
    }
}

fn run(args: &[String]) -> Result<ExitCode, String> {
    let Some((cmd, rest)) = args.split_first() else {
        println!("{USAGE}");
        return Ok(ExitCode::from(2));
    };
    match cmd.as_str() {
        "-h" | "--help" | "help" => {
            println!("{USAGE}");
            Ok(ExitCode::SUCCESS)
        }
        "gen" => gen(rest),
        "parse" | "inspect" => inspect(rest),
        "validate" => validate(rest),
        other => Err(format!("unknown command {other:?}\n\n{USAGE}")),
    }
}

/// Write helper that treats a closed downstream pipe as quiet success,
/// like the rest of the collection.
fn write_out(out: &mut impl Write, bytes: &[u8]) -> Result<bool, String> {
    match out.write_all(bytes) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(false),
        Err(e) => Err(format!("write failed: {e}")),
    }
}

fn flush_out(out: &mut impl Write) -> Result<(), String> {
    match out.flush() {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        Err(e) => Err(format!("write failed: {e}")),
    }
}

fn gen(args: &[String]) -> Result<ExitCode, String> {
    let mut version = 4u8;
    let mut count: u64 = 1;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "v4" | "4" => version = 4,
            "v7" | "7" => version = 7,
            "-n" | "--count" => {
                i += 1;
                let value = args
                    .get(i)
                    .ok_or_else(|| "missing value for --count".to_string())?;
                count = parse_count(value)?;
            }
            other if other.starts_with("--count=") => {
                count = parse_count(&other["--count=".len()..])?;
            }
            other => return Err(format!("unexpected argument {other:?} for gen")),
        }
        i += 1;
    }

    let mut generator = match Generator::new() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("uuid-tool: cannot open /dev/urandom: {e}");
            return Ok(ExitCode::from(1));
        }
    };
    let stdout = io::stdout();
    let mut out = BufWriter::with_capacity(256 * 1024, stdout.lock());
    let mut line = [0u8; 37];
    line[36] = b'\n';
    for _ in 0..count {
        let uuid = match if version == 7 {
            generator.next_v7()
        } else {
            generator.next_v4()
        } {
            Ok(u) => u,
            Err(e) => {
                eprintln!("uuid-tool: generation failed: {e}");
                return Ok(ExitCode::from(1));
            }
        };
        let mut canonical = [0u8; 36];
        uuid.write_canonical(&mut canonical);
        line[..36].copy_from_slice(&canonical);
        if !write_out(&mut out, &line)? {
            return Ok(ExitCode::SUCCESS);
        }
    }
    flush_out(&mut out)?;
    Ok(ExitCode::SUCCESS)
}

fn parse_count(value: &str) -> Result<u64, String> {
    value
        .parse::<u64>()
        .map_err(|_| format!("invalid count {value:?} (expected a non-negative integer)"))
}

fn inspect(args: &[String]) -> Result<ExitCode, String> {
    if args.is_empty() {
        return Err("parse/inspect needs at least one UUID".to_string());
    }
    let stdout = io::stdout();
    let mut out = BufWriter::new(stdout.lock());
    let mut all_valid = true;
    for (idx, arg) in args.iter().enumerate() {
        if idx > 0 && !write_out(&mut out, b"\n")? {
            return Ok(ExitCode::SUCCESS);
        }
        match Uuid::parse(arg) {
            Ok(uuid) => {
                let mut text = String::new();
                text.push_str(&format!("uuid: {uuid}\n"));
                match uuid.version() {
                    Some(v) => text.push_str(&format!("version: {v}\n")),
                    None => {
                        let why = if uuid.is_nil() {
                            "nil UUID"
                        } else if uuid.is_max() {
                            "max UUID"
                        } else {
                            "non-RFC variant"
                        };
                        text.push_str(&format!("version: none ({why})\n"));
                    }
                }
                text.push_str(&format!("variant: {}\n", uuid.variant().describe()));
                if let Some(ms) = uuid.timestamp_unix_ms() {
                    text.push_str(&format!("timestamp_unix_ms: {ms}\n"));
                    text.push_str(&format!("timestamp: {}\n", format_iso8601_utc(ms)));
                }
                if let Some(ticks) = uuid.gregorian_100ns() {
                    text.push_str(&format!("gregorian_100ns: {ticks}\n"));
                }
                if let Some(seq) = uuid.clock_seq() {
                    text.push_str(&format!("clock_seq: {seq}\n"));
                }
                if let Some(node) = uuid.node() {
                    text.push_str(&format!("node: {node:012x}\n"));
                }
                if !write_out(&mut out, text.as_bytes())? {
                    return Ok(ExitCode::SUCCESS);
                }
            }
            Err(e) => {
                all_valid = false;
                eprintln!("uuid-tool: {arg}: {e}");
            }
        }
    }
    flush_out(&mut out)?;
    Ok(if all_valid {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}

fn validate(args: &[String]) -> Result<ExitCode, String> {
    let mut quiet = false;
    let mut values: Vec<&str> = Vec::new();
    for arg in args {
        match arg.as_str() {
            "-q" | "--quiet" => quiet = true,
            "--" => {}
            other => values.push(other),
        }
    }

    let stdout = io::stdout();
    let mut out = BufWriter::with_capacity(256 * 1024, stdout.lock());
    let mut valid: u64 = 0;
    let mut invalid: u64 = 0;

    // One checker for both input shapes; returns false when the
    // downstream pipe closed and output should stop.
    let mut check = |input: &[u8],
                     out: &mut BufWriter<io::StdoutLock<'_>>|
     -> Result<bool, String> {
        match Uuid::parse_bytes(input) {
            Ok(uuid) => {
                valid += 1;
                if !quiet {
                    let mut line = [0u8; 40];
                    line[..3].copy_from_slice(b"OK ");
                    let mut canonical = [0u8; 36];
                    uuid.write_canonical(&mut canonical);
                    line[3..39].copy_from_slice(&canonical);
                    line[39] = b'\n';
                    return write_out(out, &line);
                }
                Ok(true)
            }
            Err(e) => {
                invalid += 1;
                if !quiet {
                    let shown = String::from_utf8_lossy(input);
                    let line = format!("INVALID {shown}: {e}\n");
                    return write_out(out, line.as_bytes());
                }
                Ok(true)
            }
        }
    };

    if !values.is_empty() {
        for value in &values {
            if !check(value.as_bytes(), &mut out)? {
                break;
            }
        }
    } else {
        let stdin = io::stdin();
        let mut reader = BufReader::with_capacity(256 * 1024, stdin.lock());
        let mut line: Vec<u8> = Vec::with_capacity(64);
        loop {
            line.clear();
            // read_until keeps the newline; strip \n and a preceding \r
            // as line framing. Everything else is checked strictly,
            // including surrounding spaces.
            match reader.read_until(b'\n', &mut line) {
                Ok(0) => break,
                Ok(_) => {}
                Err(e) => {
                    eprintln!("uuid-tool: reading stdin failed: {e}");
                    return Ok(ExitCode::from(1));
                }
            }
            let mut slice: &[u8] = &line;
            if slice.last() == Some(&b'\n') {
                slice = &slice[..slice.len() - 1];
                if slice.last() == Some(&b'\r') {
                    slice = &slice[..slice.len() - 1];
                }
            }
            if slice.is_empty() {
                continue;
            }
            if !check(slice, &mut out)? {
                break;
            }
        }
    }
    flush_out(&mut out)?;
    eprintln!("{valid} valid, {invalid} invalid");
    Ok(if invalid == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}
