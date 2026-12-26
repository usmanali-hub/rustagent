use std::env;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::process::ExitCode;

use wordfreq::{count_reader, Options};

const USAGE: &str = "\
wordfreq — streaming word-frequency counter, top-N out

usage: wordfreq [INPUT] [-o OUTPUT] [--top N] [--min-len N] [--stopwords] [--quiet]

  INPUT         input file, or - / omitted for stdin
  -o OUTPUT     output file (default: stdout)
  --top N       print the N most frequent words (default 20; 0 = all)
  --min-len N   ignore tokens shorter than N bytes (default 1)
  --stopwords   drop the built-in English stopword list
  --quiet       suppress the stats line on stderr
  -h, --help    show this help

A token is a maximal run of ASCII letters/digits, folded to lowercase;
everything else (punctuation, whitespace, non-ASCII bytes) separates.
Output is \"<count>\\t<word>\" per line, count descending, word ascending
on ties. Stats (bytes in, tokens seen/counted, unique) go to stderr
unless --quiet. Exit codes: 0 success, 1 I/O error, 2 usage error.";

struct Args {
    input: Option<String>,
    output: Option<String>,
    top: usize,
    opts: Options,
    quiet: bool,
}

fn parse_usize(flag: &str, value: Option<String>) -> Result<usize, String> {
    let value = value.ok_or_else(|| format!("{flag} needs a value"))?;
    value
        .parse::<usize>()
        .map_err(|_| format!("{flag} needs a non-negative integer, got {value:?}"))
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        input: None,
        output: None,
        top: 20,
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
            "--stopwords" => args.opts.stopwords = true,
            "--quiet" => args.quiet = true,
            "--top" => args.top = parse_usize("--top", it.next())?,
            "--min-len" => args.opts.min_len = parse_usize("--min-len", it.next())?,
            "-o" => {
                let value = it.next().ok_or("-o needs an output path")?;
                if args.output.is_some() {
                    return Err("output given twice".to_string());
                }
                args.output = Some(value);
            }
            _ if arg.starts_with("--top=") => {
                args.top = parse_usize("--top", Some(arg["--top=".len()..].to_string()))?
            }
            _ if arg.starts_with("--min-len=") => {
                args.opts.min_len =
                    parse_usize("--min-len", Some(arg["--min-len=".len()..].to_string()))?
            }
            "-" => {
                if args.input.is_some() {
                    return Err("input given twice".to_string());
                }
                args.input = Some(arg);
            }
            _ if arg.starts_with('-') && arg.len() > 1 => {
                return Err(format!("unknown flag {arg:?}"));
            }
            _ => {
                if args.input.is_some() {
                    return Err("input given twice".to_string());
                }
                args.input = Some(arg);
            }
        }
    }
    Ok(args)
}

fn run() -> Result<(), (u8, String)> {
    let args = parse_args().map_err(|e| (2u8, e))?;

    let counter = match &args.input {
        None => count_reader(io::stdin().lock(), args.opts),
        Some(path) if path == "-" => count_reader(io::stdin().lock(), args.opts),
        Some(path) => {
            let file = File::open(path)
                .map_err(|e| (1u8, format!("cannot open {path:?}: {e}")))?;
            count_reader(file, args.opts)
        }
    }
    .map_err(|e| (1u8, format!("read error: {e}")))?;

    let mut out: BufWriter<Box<dyn Write>> = match &args.output {
        None => BufWriter::new(Box::new(io::stdout().lock())),
        Some(path) => BufWriter::new(Box::new(
            File::create(path).map_err(|e| (1u8, format!("cannot create {path:?}: {e}")))?,
        )),
    };
    for (word, count) in counter.top(args.top) {
        // Words are ASCII by construction.
        writeln!(out, "{count}\t{}", std::str::from_utf8(word).unwrap())
            .map_err(|e| (1u8, format!("write error: {e}")))?;
    }
    out.flush().map_err(|e| (1u8, format!("write error: {e}")))?;

    if !args.quiet {
        let s = counter.stats();
        eprintln!(
            "bytes in: {}  tokens seen: {}  tokens counted: {}  unique: {}",
            s.bytes_in, s.tokens_seen, s.tokens_counted, s.unique
        );
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::from(0),
        Err((code, msg)) => {
            // A downstream pipe closing early (e.g. `| head`) is success.
            if msg.contains("Broken pipe") {
                return ExitCode::from(0);
            }
            eprintln!("wordfreq: {msg}");
            if code == 2 {
                eprintln!("\n{USAGE}");
            }
            ExitCode::from(code)
        }
    }
}
