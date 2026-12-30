use std::env;
use std::fs;
use std::io::{self, Read, Write};
use std::process::ExitCode;

use diff_lines::{is_binary, unified_diff};

const USAGE: &str = "\
diff-lines — line diff in unified format

usage: diff-lines [OPTIONS] FILE_A FILE_B

  FILE_A, FILE_B   files to compare; - reads standard input
                   (at most one of the two may be -)
  -u, --unified    unified format (the only format; accepted for
                   diff(1) compatibility)
  -U N, --context N
                   lines of context per hunk (default 3)
  -a, --text       diff binary files as text instead of reporting
                   \"Binary files ... differ\"
      --label NAME label for the next file in the ---/+++ headers;
                   give twice to label both (default: the file names)
  -h, --help       show this help
  --               stop option parsing

Headers carry labels only, no timestamps, so output is reproducible.
Exit codes, like diff(1): 0 = files identical (no output),
1 = files differ, 2 = error (usage, unreadable input).";

struct Args {
    files: [String; 2],
    context: usize,
    text: bool,
    labels: Vec<String>,
}

fn parse_args() -> Result<Args, String> {
    let mut files: Vec<String> = Vec::new();
    let mut context: usize = 3;
    let mut text = false;
    let mut labels: Vec<String> = Vec::new();
    let mut positional_only = false;

    let argv: Vec<String> = env::args().skip(1).collect();
    let mut i = 0;
    while i < argv.len() {
        let arg = &argv[i];
        i += 1;
        if positional_only || !arg.starts_with('-') || arg == "-" {
            files.push(arg.clone());
            continue;
        }
        match arg.as_str() {
            "--" => positional_only = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            "-u" | "--unified" => {}
            "-a" | "--text" => text = true,
            "-U" | "--context" => {
                let value = argv
                    .get(i)
                    .ok_or_else(|| format!("{arg} needs a number"))?;
                i += 1;
                context = parse_context(value)?;
            }
            "--label" => {
                let value = argv
                    .get(i)
                    .ok_or_else(|| "--label needs a name".to_string())?;
                i += 1;
                labels.push(value.clone());
            }
            _ => {
                if let Some(value) = arg.strip_prefix("--context=") {
                    context = parse_context(value)?;
                } else if let Some(value) = arg.strip_prefix("--label=") {
                    labels.push(value.to_string());
                } else if let Some(value) = arg.strip_prefix("-U") {
                    context = parse_context(value)?;
                } else if arg.len() > 2
                    && arg.starts_with('-')
                    && !arg.starts_with("--")
                    && arg[1..].chars().all(|c| c == 'u' || c == 'a')
                {
                    // Combined short flags, e.g. -ua.
                    if arg.contains('a') {
                        text = true;
                    }
                } else {
                    return Err(format!("unknown option: {arg}"));
                }
            }
        }
    }
    if files.len() != 2 {
        return Err(format!(
            "expected exactly two files, got {}",
            files.len()
        ));
    }
    if files[0] == "-" && files[1] == "-" {
        return Err("at most one file may be - (standard input)".to_string());
    }
    if labels.len() > 2 {
        return Err("--label may be given at most twice".to_string());
    }
    Ok(Args {
        files: [files[0].clone(), files[1].clone()],
        context,
        text,
        labels,
    })
}

fn parse_context(value: &str) -> Result<usize, String> {
    value
        .parse::<usize>()
        .map_err(|_| format!("invalid context count: {value}"))
}

fn read_input(name: &str) -> Result<Vec<u8>, String> {
    if name == "-" {
        let mut buf = Vec::new();
        io::stdin()
            .lock()
            .read_to_end(&mut buf)
            .map_err(|e| format!("diff-lines: -: {e}"))?;
        Ok(buf)
    } else {
        fs::read(name).map_err(|e| format!("diff-lines: {name}: {e}"))
    }
}

fn run() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("diff-lines: {message}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let a_data = match read_input(&args.files[0]) {
        Ok(data) => data,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    let b_data = match read_input(&args.files[1]) {
        Ok(data) => data,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };

    if a_data == b_data {
        return ExitCode::from(0);
    }
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());
    if !args.text && (is_binary(&a_data) || is_binary(&b_data)) {
        let line = format!(
            "Binary files {} and {} differ\n",
            args.files[0], args.files[1]
        );
        if out.write_all(line.as_bytes()).is_err() || out.flush().is_err() {
            return ExitCode::from(2);
        }
        return ExitCode::from(1);
    }
    let label_a = args.labels.first().unwrap_or(&args.files[0]);
    let label_b = args.labels.get(1).unwrap_or(&args.files[1]);
    let diff = unified_diff(&a_data, &b_data, label_a, label_b, args.context);
    if diff.is_empty() {
        // Byte-different inputs always produce a diff; this is only a
        // guard so an empty output can never claim exit 1.
        return ExitCode::from(0);
    }
    if out.write_all(&diff).is_err() || out.flush().is_err() {
        eprintln!("diff-lines: error writing output");
        return ExitCode::from(2);
    }
    ExitCode::from(1)
}

fn main() -> ExitCode {
    run()
}
