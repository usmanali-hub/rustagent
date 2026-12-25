use std::env;
use std::fs::File;
use std::io::{self, BufReader, BufWriter};
use std::process::ExitCode;

use dedup_lines::{dedup, Options};

const USAGE: &str = "\
dedup-lines — streaming line deduplication, first occurrence wins

usage: dedup-lines [INPUT] [-o OUTPUT] [--count] [--ignore-case] [--trim] [--quiet]

  INPUT          input file, or - / omitted for stdin
  -o OUTPUT      output file (default: stdout)
  --count        prefix each unique line with \"<count>\\t\" (emitted at EOF,
                 in first-occurrence order; buffers unique lines)
  --ignore-case  ASCII case-insensitive comparison
  --trim         whitespace-normalized comparison: trim ends, collapse
                 internal space/tab runs to one space
  --quiet        suppress the stats line on stderr
  -h, --help     show this help

Byte-oriented: lines split on \\n (CRLF accepted), invalid UTF-8 passes
through, a final line without newline still counts. Output lines are the
original first occurrences, each terminated by \\n. Stats (lines in,
unique, duplicates removed, bytes in/out) go to stderr unless --quiet.
Exit codes: 0 success, 1 I/O error, 2 usage error.";

struct Args {
    input: Option<String>,
    output: Option<String>,
    opts: Options,
    quiet: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        input: None,
        output: None,
        opts: Options::default(),
        quiet: false,
    };
    let mut it = env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            "--count" => args.opts.count = true,
            "--ignore-case" => args.opts.ignore_case = true,
            "--trim" => args.opts.trim = true,
            "--quiet" => args.quiet = true,
            "-o" => {
                let value = it.next().ok_or("-o needs an output path")?;
                if args.output.is_some() {
                    return Err("output given twice".to_string());
                }
                args.output = Some(value);
            }
            _ if arg.starts_with('-') && arg != "-" => {
                return Err(format!("unknown option `{arg}`"));
            }
            _ => {
                if args.input.is_some() {
                    return Err(format!("unexpected extra argument `{arg}`"));
                }
                args.input = Some(arg);
            }
        }
    }
    Ok(args)
}

fn run() -> Result<(), (String, u8)> {
    let args = parse_args().map_err(|e| (e, 2))?;

    let reader: Box<dyn io::Read> = match args.input.as_deref() {
        None | Some("-") => Box::new(io::stdin()),
        Some(path) => Box::new(
            File::open(path).map_err(|e| (format!("cannot open {path}: {e}"), 1))?,
        ),
    };
    let writer: Box<dyn io::Write> = match args.output.as_deref() {
        None => Box::new(io::stdout()),
        Some(path) => Box::new(
            File::create(path).map_err(|e| (format!("cannot create {path}: {e}"), 1))?,
        ),
    };

    let stats = dedup(
        BufReader::with_capacity(256 * 1024, reader),
        BufWriter::with_capacity(256 * 1024, writer),
        &args.opts,
    )
    .map_err(|e| {
        // A downstream pipe closing early (e.g. `| head`) is not an error.
        if e.kind() == io::ErrorKind::BrokenPipe {
            (String::new(), 0)
        } else {
            (e.to_string(), 1)
        }
    })?;

    if !args.quiet {
        eprintln!(
            "lines in: {}  unique: {}  duplicates removed: {}  bytes in: {}  bytes out: {}",
            stats.lines_in,
            stats.unique,
            stats.duplicates_removed,
            stats.bytes_in,
            stats.bytes_out
        );
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::from(0),
        Err((msg, code)) => {
            if !msg.is_empty() {
                eprintln!("dedup-lines: {msg}");
            }
            ExitCode::from(code)
        }
    }
}
