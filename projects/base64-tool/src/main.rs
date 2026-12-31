use std::env;
use std::fs::File;
use std::io::{self, BufWriter};
use std::process::ExitCode;

use base64_tool::{
    decode_stream, encode_stream, Alphabet, DecodeOptions, EncodeOptions, StreamError,
};

const USAGE: &str = "\
base64-tool — Base64 (RFC 4648) from scratch, streaming, strict decode

usage: base64-tool [OPTIONS] [FILE]

  FILE                  file to encode or decode, or - for stdin;
                        no FILE also reads stdin
  -d, --decode          decode instead of encode
  -w, --wrap COLS       wrap encoded lines at COLS columns (default 76,
                        like coreutils base64; 0 disables wrapping)
      --no-wrap         do not wrap encoded lines (same as -w 0)
      --url-safe        use the URL-safe alphabet (-_ instead of +/);
                        padding is still emitted and required
      --ignore-whitespace
                        on decode, also ignore spaces and tabs
                        (line breaks are always accepted as framing;
                        strict decode rejects everything else invalid)
  --                    treat the next argument as a file name
  -h, --help            show this help

Input is streamed in 256 KiB chunks and never loaded whole. Decode is
strict: invalid characters, misplaced or missing padding, data after
padding, and non-canonical trailing bits are errors naming the input
offset. Exit codes: 0 success, 1 file or decode error, 2 usage error.";

struct Args {
    decode: bool,
    wrap: Option<usize>,
    wrap_set: bool,
    url_safe: bool,
    ignore_whitespace: bool,
    file: Option<String>,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        decode: false,
        wrap: Some(76),
        wrap_set: false,
        url_safe: false,
        ignore_whitespace: false,
        file: None,
    };
    let mut literal = false;
    let mut iter = env::args().skip(1);
    while let Some(arg) = iter.next() {
        if literal {
            set_file(&mut args, arg)?;
        } else if arg == "--" {
            literal = true;
        } else if arg == "-h" || arg == "--help" {
            println!("{USAGE}");
            std::process::exit(0);
        } else if arg == "-d" || arg == "--decode" {
            args.decode = true;
        } else if arg == "--no-wrap" {
            args.wrap = None;
            args.wrap_set = true;
        } else if arg == "--url-safe" {
            args.url_safe = true;
        } else if arg == "--ignore-whitespace" {
            args.ignore_whitespace = true;
        } else if arg == "-w" || arg == "--wrap" {
            let value = iter
                .next()
                .ok_or_else(|| format!("{arg} needs a column count"))?;
            args.wrap = Some(parse_wrap(&value)?);
            args.wrap_set = true;
        } else if let Some(value) = arg.strip_prefix("--wrap=") {
            args.wrap = Some(parse_wrap(value)?);
            args.wrap_set = true;
        } else if let Some(value) = arg.strip_prefix("-w") {
            if value.is_empty() {
                return Err(format!("unknown option {arg:?}"));
            }
            args.wrap = Some(parse_wrap(value)?);
            args.wrap_set = true;
        } else if arg.starts_with('-') && arg != "-" {
            return Err(format!("unknown option {arg:?}"));
        } else {
            set_file(&mut args, arg)?;
        }
    }
    if args.decode && args.wrap_set {
        return Err("--wrap applies to encoding only".to_string());
    }
    if !args.decode && args.ignore_whitespace {
        return Err("--ignore-whitespace applies to decoding only".to_string());
    }
    Ok(args)
}

fn set_file(args: &mut Args, name: String) -> Result<(), String> {
    if args.file.is_some() {
        return Err("only one FILE may be given".to_string());
    }
    args.file = Some(name);
    Ok(())
}

fn parse_wrap(value: &str) -> Result<usize, String> {
    value
        .parse::<usize>()
        .map_err(|_| format!("invalid wrap column count {value:?}"))
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("base64-tool: {message}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let name = args.file.as_deref().unwrap_or("-");
    let alphabet = if args.url_safe {
        Alphabet::UrlSafe
    } else {
        Alphabet::Standard
    };

    // Open the input before touching stdout, so a missing file
    // produces no partial output.
    let file = if name == "-" {
        None
    } else {
        match File::open(name) {
            Ok(file) => Some(file),
            Err(err) => {
                eprintln!("base64-tool: {name}: {err}");
                return ExitCode::from(1);
            }
        }
    };

    let stdout = io::stdout();
    let out = BufWriter::with_capacity(256 * 1024, stdout.lock());

    let result: Result<u64, StreamError> = match (args.decode, file) {
        (false, Some(file)) => encode_stream(
            file,
            out,
            EncodeOptions {
                alphabet,
                wrap: args.wrap,
            },
        )
        .map_err(StreamError::from),
        (false, None) => encode_stream(
            io::stdin().lock(),
            out,
            EncodeOptions {
                alphabet,
                wrap: args.wrap,
            },
        )
        .map_err(StreamError::from),
        (true, Some(file)) => decode_stream(
            file,
            out,
            DecodeOptions {
                alphabet,
                ignore_whitespace: args.ignore_whitespace,
            },
        ),
        (true, None) => decode_stream(
            io::stdin().lock(),
            out,
            DecodeOptions {
                alphabet,
                ignore_whitespace: args.ignore_whitespace,
            },
        ),
    };

    match result {
        Ok(_) => ExitCode::from(0),
        Err(StreamError::Io(err)) if err.kind() == io::ErrorKind::BrokenPipe => {
            // Downstream pipe closed early (e.g. `| head`): stop
            // quietly, that is not an encoding failure.
            ExitCode::from(0)
        }
        Err(err) => {
            eprintln!("base64-tool: {name}: {err}");
            ExitCode::from(1)
        }
    }
}
