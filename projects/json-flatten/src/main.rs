use std::env;
use std::fs::File;
use std::io::{self, BufWriter, Read, Write};
use std::process::ExitCode;

use json_flatten::{flatten, Error};

const USAGE: &str = "\
json-flatten — flatten nested JSON to dotted-path key=value lines

usage: json-flatten [INPUT] [-o OUTPUT] [--stats] [--quiet]

  INPUT       input file, or - / omitted for stdin
  -o OUTPUT   output file (default: stdout)
  --stats     print counts to stderr (the default)
  --quiet     suppress the stats line on stderr
  -h, --help  show this help

Objects join keys with '.', arrays use dotted indices (a.0, a.1).
String values are JSON-quoted, numbers keep their literal text,
empty containers are leaves (a={}, a=[]). Keys escape \\\\, '.', '='
and control characters with a backslash. Stats (bytes in, leaves,
max depth, objects/arrays/strings/numbers/bools/nulls) go to stderr
unless --quiet; --stats and --quiet are last-one-wins. Exit codes:
0 success, 1 parse or I/O error, 2 usage error.";

struct Args {
    input: Option<String>,
    output: Option<String>,
    quiet: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args { input: None, output: None, quiet: false };
    let mut it = env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            "--stats" => args.quiet = false,
            "--quiet" => args.quiet = true,
            "-o" => {
                let value = it.next().ok_or("-o needs an output path")?;
                if args.output.is_some() {
                    return Err("output given twice".to_string());
                }
                args.output = Some(value);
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

    // One JSON document: the input is read whole. Leaves are then written
    // as they are parsed, with no DOM built (see src/lib.rs).
    let mut input = Vec::new();
    match &args.input {
        None => {
            io::stdin().lock().read_to_end(&mut input)
        }
        Some(path) if path == "-" => io::stdin().lock().read_to_end(&mut input),
        Some(path) => File::open(path)
            .map_err(|e| (1u8, format!("cannot open {path:?}: {e}")))?
            .read_to_end(&mut input),
    }
    .map_err(|e| (1u8, format!("read error: {e}")))?;

    let mut out: BufWriter<Box<dyn Write>> = match &args.output {
        None => BufWriter::with_capacity(256 * 1024, Box::new(io::stdout().lock())),
        Some(path) => BufWriter::with_capacity(
            256 * 1024,
            Box::new(
                File::create(path).map_err(|e| (1u8, format!("cannot create {path:?}: {e}")))?,
            ),
        ),
    };

    let stats = match flatten(&input, &mut out) {
        Ok(stats) => stats,
        Err(Error::Io(e)) if e.kind() == io::ErrorKind::BrokenPipe => {
            // A downstream pipe closing early (e.g. `| head`) is success.
            return Ok(());
        }
        Err(e) => {
            // Leaves already emitted stay emitted; flush them before
            // reporting the parse error.
            let _ = out.flush();
            return Err((1u8, e.to_string()));
        }
    };
    match out.flush() {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => return Ok(()),
        Err(e) => return Err((1u8, format!("write error: {e}"))),
    }

    if !args.quiet {
        eprintln!(
            "bytes in: {}  leaves: {}  max depth: {}  objects: {}  arrays: {}  \
             strings: {}  numbers: {}  bools: {}  nulls: {}",
            stats.bytes_in,
            stats.leaves,
            stats.max_depth,
            stats.objects,
            stats.arrays,
            stats.strings,
            stats.numbers,
            stats.bools,
            stats.nulls
        );
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::from(0),
        Err((code, msg)) => {
            eprintln!("json-flatten: {msg}");
            if code == 2 {
                eprintln!("\n{USAGE}");
            }
            ExitCode::from(code)
        }
    }
}
