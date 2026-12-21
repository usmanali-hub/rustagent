use std::env;
use std::fs::File;
use std::io::{self, BufReader};
use std::process::ExitCode;

use jsonl_stats::{analyze, format_human, to_json, Config, WhereFilter};

const USAGE: &str = "\
jsonl-stats — streaming JSONL analyzer

usage: jsonl-stats <file.jsonl> --field <numeric.field> [--field ...]
                   [--top <string.field>] [--where key=value] [--json]

  <file.jsonl>        input file, or - for stdin
  --field <path>      numeric field to summarize (repeatable); dotted paths
                      like user.id walk nested objects
  --top <path>        string field to rank by frequency, top 10 (repeatable)
  --where key=value   keep only records whose key equals value (repeatable;
                      all filters must match)
  --json              machine-readable JSON output instead of the table
  -h, --help          show this help

Malformed lines are skipped and counted, never fatal. Percentiles are
exact (linear interpolation between closest ranks).";

fn parse_args() -> Result<(String, Config, bool), String> {
    let mut file: Option<String> = None;
    let mut config = Config::default();
    let mut json_out = false;
    let mut args = env::args().skip(1).peekable();
    while let Some(arg) = args.next() {
        let (flag, inline_value) = match arg.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f.to_string(), Some(v.to_string())),
            _ => (arg.clone(), None),
        };
        let mut take_value = |name: &str| -> Result<String, String> {
            match &inline_value {
                Some(v) => Ok(v.clone()),
                None => args
                    .next()
                    .ok_or_else(|| format!("{name} expects a value")),
            }
        };
        match flag.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            "--json" => json_out = true,
            "--field" => config.numeric_fields.push(take_value("--field")?),
            "--top" => config.top_fields.push(take_value("--top")?),
            "--where" => config
                .filters
                .push(WhereFilter::parse(&take_value("--where")?)?),
            _ if flag.starts_with('-') && flag != "-" => {
                return Err(format!("unknown option `{flag}`"));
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
    if config.numeric_fields.is_empty() && config.top_fields.is_empty() {
        return Err("nothing to compute: pass at least one --field or --top".to_string());
    }
    Ok((file, config, json_out))
}

fn run() -> Result<(), (String, u8)> {
    let (file, config, json_out) = parse_args().map_err(|e| (e, 2))?;
    let report = if file == "-" {
        let stdin = io::stdin();
        analyze(BufReader::new(stdin.lock()), &config)
    } else {
        let f = File::open(&file).map_err(|e| (format!("cannot open {file}: {e}"), 1))?;
        analyze(BufReader::with_capacity(64 * 1024, f), &config)
    }
    .map_err(|e| (format!("read error: {e}"), 1))?;
    if json_out {
        println!(
            "{}",
            serde_json::to_string_pretty(&to_json(&report)).expect("report serializes")
        );
    } else {
        print!("{}", format_human(&report));
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err((msg, code)) => {
            eprintln!("error: {msg}");
            if code == 2 {
                eprintln!("\n{USAGE}");
            }
            ExitCode::from(code)
        }
    }
}
