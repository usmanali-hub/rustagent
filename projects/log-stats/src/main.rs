use std::env;
use std::fs::File;
use std::io::{self, BufReader};
use std::process::ExitCode;

use log_stats::{analyze, format_human, to_json};

const USAGE: &str = "\
log-stats — streaming HTTP access-log analyzer

usage: log-stats <access.log> [--json] [--top N]

  <access.log>  input file, or - for stdin
  --json        machine-readable JSON output instead of the report
  --top N       number of top paths to show (default 10)
  -h, --help    show this help

Expected line format (combined-log style plus response time in ms):
  203.0.113.7 - - [22/Dec/2026:10:15:30 +0000] \"GET /api/users HTTP/1.1\" 200 1234 12.5

Reports total requests, status-class counts (1xx-5xx), error rate
(5xx share), bytes total, latency mean/min/max and p50/p95/p99 from a
bounded 1 ms histogram, method counts, and top paths. Malformed lines
are counted and skipped, never fatal. Exit codes: 0 success (empty
input reports zeros), 1 I/O error, 2 usage error.";

fn parse_args() -> Result<(String, bool, usize), String> {
    let mut file: Option<String> = None;
    let mut json_out = false;
    let mut top: usize = 10;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            "--json" => json_out = true,
            "--top" => {
                let value = args.next().ok_or("--top needs a number")?;
                top = value
                    .parse()
                    .map_err(|_| format!("--top value `{value}` is not a non-negative integer"))?;
            }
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
    Ok((file, json_out, top))
}

fn run() -> Result<(), (String, u8)> {
    let (file, json_out, top) = parse_args().map_err(|e| (e, 2))?;
    let report = if file == "-" {
        let stdin = io::stdin();
        analyze(BufReader::new(stdin.lock()))
    } else {
        let f = File::open(&file).map_err(|e| (format!("cannot open {file}: {e}"), 1))?;
        analyze(BufReader::with_capacity(64 * 1024, f))
    }
    .map_err(|e| (format!("{file}: {e}"), 1))?;

    if json_out {
        print!("{}", to_json(&report, top));
    } else {
        print!("{}", format_human(&report, top));
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::from(0),
        Err((msg, code)) => {
            eprintln!("log-stats: {msg}");
            ExitCode::from(code)
        }
    }
}
