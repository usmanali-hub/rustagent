use bpe_tokenizer::BpeTokenizer;
use std::path::PathBuf;
use std::process::ExitCode;

fn usage() -> &'static str {
    "bpe-tokenizer - byte-level BPE in pure std Rust\n\nUSAGE:\n  bpe-tokenizer train <corpus.txt> <vocab_size> <model_out>\n  bpe-tokenizer encode <model> <text>\n  bpe-tokenizer encode-file <model> <file>\n  bpe-tokenizer decode <model> <id> [id ...]\n  bpe-tokenizer stats <model> <file>\n"
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(|s| s.as_str()) {
        Some("train") => train_cmd(&args[1..]),
        Some("encode") => encode_cmd(&args[1..], false),
        Some("encode-file") => encode_cmd(&args[1..], true),
        Some("decode") => decode_cmd(&args[1..]),
        Some("stats") => stats_cmd(&args[1..]),
        _ => {
            eprint!("{usage}", usage = usage());
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("error: {msg}");
            ExitCode::from(1)
        }
    }
}

fn load_model(path: &str) -> Result<BpeTokenizer, String> {
    BpeTokenizer::load(&PathBuf::from(path)).map_err(|e| e.to_string())
}

fn train_cmd(args: &[String]) -> Result<(), String> {
    let (corpus_path, vocab_size, out_path) = match args {
        [c, v, o] => (c, v, o),
        _ => return Err(format!("train needs <corpus.txt> <vocab_size> <model_out>\n{}", usage())),
    };
    let corpus = std::fs::read_to_string(corpus_path).map_err(|e| e.to_string())?;
    let vocab_size: usize = vocab_size
        .parse()
        .map_err(|_| format!("vocab_size '{vocab_size}' is not a number"))?;
    let started = std::time::Instant::now();
    let tokenizer = BpeTokenizer::train(&corpus, vocab_size).map_err(|e| e.to_string())?;
    tokenizer.save(&PathBuf::from(out_path)).map_err(|e| e.to_string())?;
    println!(
        "trained on {} bytes ({} chars): {} merges, vocab {}, in {:.1} ms -> {}",
        corpus.len(),
        corpus.chars().count(),
        tokenizer.merges().len(),
        tokenizer.vocab_size(),
        started.elapsed().as_secs_f64() * 1000.0,
        out_path
    );
    Ok(())
}

fn encode_cmd(args: &[String], from_file: bool) -> Result<(), String> {
    let (model_path, input) = match args {
        [m, t] => (m, t),
        _ => return Err("encode needs <model> <text>".to_string()),
    };
    let tokenizer = load_model(model_path)?;
    let text = if from_file {
        std::fs::read_to_string(input).map_err(|e| e.to_string())?
    } else {
        input.clone()
    };
    let ids = tokenizer.encode(&text);
    let rendered: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
    println!("{}", rendered.join(" "));
    eprintln!("{} tokens for {} bytes", ids.len(), text.len());
    Ok(())
}

fn decode_cmd(args: &[String]) -> Result<(), String> {
    let (model_path, id_args) = match args.split_first() {
        Some((m, rest)) if !rest.is_empty() => (m, rest),
        _ => return Err("decode needs <model> <id> [id ...]".to_string()),
    };
    let tokenizer = load_model(model_path)?;
    let mut ids = Vec::new();
    for arg in id_args {
        for part in arg.split_whitespace() {
            ids.push(
                part.parse::<u32>()
                    .map_err(|_| format!("'{part}' is not a token id"))?,
            );
        }
    }
    let text = tokenizer.decode(&ids).map_err(|e| e.to_string())?;
    println!("{text}");
    Ok(())
}

fn stats_cmd(args: &[String]) -> Result<(), String> {
    let (model_path, file_path) = match args {
        [m, f] => (m, f),
        _ => return Err("stats needs <model> <file>".to_string()),
    };
    let tokenizer = load_model(model_path)?;
    let text = std::fs::read_to_string(file_path).map_err(|e| e.to_string())?;
    let ids = tokenizer.encode(&text);
    let bytes = text.len();
    let chars = text.chars().count();
    let words = text.split_whitespace().count();
    println!("file: {file_path}");
    println!("bytes: {bytes}  chars: {chars}  words: {words}");
    println!("vocab: {} ({} merges)", tokenizer.vocab_size(), tokenizer.merges().len());
    println!("bpe tokens: {}", ids.len());
    println!("bytes per token: {:.2}", bytes as f64 / ids.len().max(1) as f64);
    println!(
        "compression vs byte baseline: {:.2}x fewer tokens",
        bytes as f64 / ids.len().max(1) as f64
    );
    println!("tokens per word: {:.2}", ids.len() as f64 / words.max(1) as f64);
    Ok(())
}
