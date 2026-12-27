use std::env;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::process::ExitCode;

use sha256_tool::{hash_reader, to_hex};

const USAGE: &str = "\
sha256-tool — SHA-256 from scratch, streaming, sha256sum-compatible output

usage: sha256-tool [FILE...]

  FILE          file to hash, or - for stdin; no FILE also reads stdin
  --            treat every following argument as a file name
  -h, --help    show this help

Output is \"<hex digest>  <name>\" per line (two spaces, like coreutils
sha256sum in binary mode; stdin is named -). Files are hashed in 256 KB
streaming chunks and never loaded whole. A file that cannot be read is
reported on stderr and hashing continues with the rest. Exit codes:
0 success, 1 a file could not be read, 2 usage error.";

fn main() -> ExitCode {
    let mut files: Vec<String> = Vec::new();
    let mut literal = false;
    for arg in env::args().skip(1) {
        if literal {
            files.push(arg);
        } else if arg == "--" {
            literal = true;
        } else if arg == "-h" || arg == "--help" {
            println!("{USAGE}");
            return ExitCode::from(0);
        } else if arg.starts_with('-') && arg != "-" {
            eprintln!("sha256-tool: unknown option {arg:?}\n\n{USAGE}");
            return ExitCode::from(2);
        } else {
            files.push(arg);
        }
    }
    if files.is_empty() {
        files.push("-".to_string());
    }

    let stdout = io::stdout();
    let mut out = BufWriter::new(stdout.lock());
    let mut any_failed = false;

    for name in &files {
        let result = if name == "-" {
            hash_reader(io::stdin().lock())
        } else {
            match File::open(name) {
                Ok(file) => hash_reader(file),
                Err(err) => Err(err),
            }
        };
        match result {
            Ok((digest, _bytes)) => {
                if writeln!(out, "{}  {}", to_hex(&digest), name).is_err() {
                    // Downstream pipe closed early (e.g. `| head`): stop
                    // quietly, that is not a hashing failure.
                    return ExitCode::from(0);
                }
            }
            Err(err) => {
                eprintln!("sha256-tool: {name}: {err}");
                any_failed = true;
            }
        }
    }
    let _ = out.flush();
    ExitCode::from(if any_failed { 1 } else { 0 })
}
