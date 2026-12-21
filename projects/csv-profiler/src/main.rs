use std::env;
use std::fs::File;
use std::io::{self, BufReader};
use std::process::ExitCode;

use csv_profiler::{format_human, profile, to_json, ProfileError};

const USAGE: &str = "\
csv-profiler — streaming CSV profiler

usage: csv-profiler <file.csv> [--json]

  <file.csv>   input file, or - for stdin
  --json       machine-readable JSON output instead of the report
  -h, --help   show this help

The first row is the header. Per column: empty count and rate, inferred
type (integer / float / boolean / string / mixed), numeric min/max/mean,
exact distinct count, top-5 values, and min/max length. Ragged rows are
counted, padded or truncated, never fatal; blank lines are skipped and
counted. Exit codes: 0 success, 1 I/O error or empty input, 2 usage error.";

fn parse_args() -> Result<(String, bool), String> {
    let mut file: Option<String> = None;
    let mut json_out = false;
    for arg in env::args().skip(1) {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            "--json" => json_out = true,
            _ if arg.starts_with('-') && arg != "-" => {
                return Err(format!("unknown option `{arg}`"));
            }
            _ => {
                if file.is_some() {
                    return Err(format!("unexpected extra argument `{arg}`"));
                }
                file = Some(arg);
            }
        }
    }
    let file = file.ok_or("no input file given")?;
    Ok((file, json_out))
}

fn run() -> Result<(), (String, u8)> {
    let (file, json_out) = parse_args().map_err(|e| (e, 2))?;
    let result = if file == "-" {
        let stdin = io::stdin();
        profile(BufReader::new(stdin.lock()))
    } else {
        let f = File::open(&file).map_err(|e| (format!("cannot open {file}: {e}"), 1))?;
        profile(BufReader::with_capacity(64 * 1024, f))
    };
    let report = result.map_err(|e| match e {
        ProfileError::Empty => (format!("{file}: {e}"), 1),
        ProfileError::Io(e) => (format!("{file}: {e}"), 1),
    })?;
    if json_out {
        print!("{}", to_json(&report));
    } else {
        print!("{}", format_human(&report));
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::from(0),
        Err((msg, code)) => {
            eprintln!("csv-profiler: {msg}");
            if code == 2 {
                eprintln!("\n{USAGE}");
            }
            ExitCode::from(code)
        }
    }
}
