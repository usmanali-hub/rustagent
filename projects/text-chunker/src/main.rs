use std::env;
use std::fs;
use std::io::{self, BufWriter, Read, Write};
use std::path::Path;
use std::process::ExitCode;

use text_chunker::{chunk_text, format_jsonl, Config, Strategy};

const USAGE: &str = "\
text-chunker — split a document into overlapping chunks for RAG indexing

usage: text-chunker [document.txt] [--strategy fixed|sentence|paragraph]
                    [--chunk-size N] [--overlap N] [--doc-id ID]

  [document.txt]     input file, or - / omitted for stdin
  --strategy         fixed | sentence | paragraph (default sentence)
  --chunk-size N     max chunk length in chars (default 1000)
  --overlap N        overlap in chars, must be < chunk size (default 100)
  --doc-id ID        doc_id written to every chunk (default: file stem,
                     or \"stdin\")
  -h, --help         show this help

Output is JSONL, one chunk per line: doc_id, chunk_index, start_char,
end_char, char_len, approx_tokens (ceil(chars/4), a sizing hint, not a
tokenizer count), strategy, text. Offsets are char offsets into the
source document: source[start_char:end_char] is exactly the chunk text.
An empty or whitespace-only document produces no output. Exit codes:
0 success, 1 I/O error (including invalid UTF-8), 2 usage error.";

struct Args {
    file: Option<String>,
    config: Config,
    doc_id: Option<String>,
}

fn parse_args() -> Result<Args, String> {
    let mut file: Option<String> = None;
    let mut strategy = Strategy::Sentence;
    let mut chunk_size: usize = 1000;
    let mut overlap: usize = 100;
    let mut doc_id: Option<String> = None;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            "--strategy" => {
                let value = args.next().ok_or("--strategy needs a value")?;
                strategy = Strategy::parse(&value)
                    .ok_or_else(|| format!("unknown strategy `{value}`"))?;
            }
            "--chunk-size" => {
                let value = args.next().ok_or("--chunk-size needs a number")?;
                chunk_size = value
                    .parse()
                    .map_err(|_| format!("--chunk-size value `{value}` is not a non-negative integer"))?;
            }
            "--overlap" => {
                let value = args.next().ok_or("--overlap needs a number")?;
                overlap = value
                    .parse()
                    .map_err(|_| format!("--overlap value `{value}` is not a non-negative integer"))?;
            }
            "--doc-id" => {
                doc_id = Some(args.next().ok_or("--doc-id needs a value")?);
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
    let config = Config {
        strategy,
        chunk_size,
        overlap,
    };
    config.validate()?;
    Ok(Args {
        file,
        config,
        doc_id,
    })
}

fn run() -> Result<(), (String, u8)> {
    let args = parse_args().map_err(|e| (e, 2u8))?;
    let (text, default_doc_id) = match args.file.as_deref() {
        None | Some("-") => {
            let mut buf = String::new();
            io::stdin()
                .read_to_string(&mut buf)
                .map_err(|e| (format!("reading stdin: {e}"), 1u8))?;
            (buf, "stdin".to_string())
        }
        Some(path) => {
            let text = fs::read_to_string(path)
                .map_err(|e| (format!("reading {path}: {e}"), 1u8))?;
            let stem = Path::new(path)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| path.to_string());
            (text, stem)
        }
    };
    let doc_id = args.doc_id.unwrap_or(default_doc_id);
    let chunks = chunk_text(&text, &args.config).map_err(|e| (e, 2u8))?;
    let stdout = io::stdout();
    let mut out = BufWriter::new(stdout.lock());
    for chunk in &chunks {
        writeln!(out, "{}", format_jsonl(&doc_id, args.config.strategy, chunk))
            .map_err(|e| (format!("writing stdout: {e}"), 1u8))?;
    }
    out.flush()
        .map_err(|e| (format!("writing stdout: {e}"), 1u8))?;
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::from(0),
        Err((message, code)) => {
            eprintln!("text-chunker: {message}");
            if code == 2 {
                eprintln!("\n{USAGE}");
            }
            ExitCode::from(code)
        }
    }
}
