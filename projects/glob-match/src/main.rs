use std::env;
use std::fs;
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use glob_match::{Options, Pattern, Scratch};

const USAGE: &str = "\
glob-match — match lines (or directory entries) against a glob pattern

usage: glob-match [OPTIONS] PATTERN [FILE...]
       glob-match [OPTIONS] --dir DIR PATTERN

  PATTERN       glob pattern: * ? [abc] [!abc] [a-z] ** (path segments) \\x
  FILE          input file, or - for stdin; omitted means stdin
  --dir DIR     match directory entry names instead of file lines
  -r, --recursive
                with --dir, walk subdirectories and match relative
                paths (symlinked directories are not followed)
  -c, --count   print only the number of matching lines per input
  -q, --quiet   print nothing; exit 0 on the first match
  -v, --invert-match
                select lines that do NOT match
  --path        * ? and [...] do not match / (** still crosses it);
                by default they match / like Python fnmatch
  -h, --help    show this help
  --            stop option parsing (for patterns starting with -)

Matching lines are printed as-is; with more than one FILE each line is
prefixed with \"FILE:\". With --dir, entry names (or relative paths with
-r) are printed, sorted. Input must be UTF-8; a trailing \\r\\n is
treated as the line ending. Exit codes, like grep: 0 = at least one
match, 1 = no match, 2 = error (invalid pattern, unreadable input,
usage error). An error exit takes precedence over matches.";

struct Args {
    pattern: String,
    files: Vec<String>,
    dir: Option<String>,
    recursive: bool,
    count: bool,
    quiet: bool,
    invert: bool,
    path_mode: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut positional: Vec<String> = Vec::new();
    let mut dir: Option<String> = None;
    let mut recursive = false;
    let mut count = false;
    let mut quiet = false;
    let mut invert = false;
    let mut path_mode = false;
    let mut options_done = false;

    let mut it = env::args().skip(1);
    while let Some(arg) = it.next() {
        if options_done {
            positional.push(arg);
            continue;
        }
        match arg.as_str() {
            "--" => options_done = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            "--dir" => {
                if dir.is_some() {
                    return Err("--dir given twice".to_string());
                }
                dir = Some(it.next().ok_or("--dir needs a directory path")?);
            }
            _ if arg.starts_with("--dir=") => {
                if dir.is_some() {
                    return Err("--dir given twice".to_string());
                }
                dir = Some(arg["--dir=".len()..].to_string());
            }
            "-r" | "--recursive" => recursive = true,
            "-c" | "--count" => count = true,
            "-q" | "--quiet" => quiet = true,
            "-v" | "--invert-match" => invert = true,
            "--path" => path_mode = true,
            _ if arg.len() > 1 && arg.starts_with('-') && !arg.starts_with("--") => {
                // Combined short flags, e.g. -cv.
                for flag in arg[1..].chars() {
                    match flag {
                        'r' => recursive = true,
                        'c' => count = true,
                        'q' => quiet = true,
                        'v' => invert = true,
                        'h' => {
                            println!("{USAGE}");
                            std::process::exit(0);
                        }
                        _ => return Err(format!("unknown option -{flag}")),
                    }
                }
            }
            _ if arg.starts_with("--") => {
                return Err(format!("unknown option {arg}"));
            }
            _ => positional.push(arg),
        }
    }

    if positional.is_empty() {
        return Err("missing PATTERN".to_string());
    }
    let pattern = positional.remove(0);
    if dir.is_some() && !positional.is_empty() {
        return Err("FILE arguments cannot be combined with --dir".to_string());
    }
    if recursive && dir.is_none() {
        return Err("-r/--recursive needs --dir".to_string());
    }
    Ok(Args {
        pattern,
        files: positional,
        dir,
        recursive,
        count,
        quiet,
        invert,
        path_mode,
    })
}

struct Runner<'a> {
    pattern: &'a Pattern,
    scratch: Scratch,
    invert: bool,
    count_only: bool,
    quiet: bool,
    any_match: bool,
    had_error: bool,
    broken_pipe: bool,
}

impl Runner<'_> {
    /// Offer one candidate line. Returns false when the caller should
    /// stop entirely (quiet-mode match with no prior error, or the
    /// output pipe closed).
    fn offer(
        &mut self,
        line: &str,
        prefix: Option<&str>,
        out: &mut impl Write,
        count: &mut u64,
    ) -> bool {
        let matched = self.pattern.matches_with_scratch(line, &mut self.scratch);
        if matched == self.invert {
            return true;
        }
        self.any_match = true;
        *count += 1;
        if self.quiet {
            return self.had_error;
        }
        if !self.count_only {
            let result = match prefix {
                Some(name) => writeln!(out, "{name}:{line}"),
                None => writeln!(out, "{line}"),
            };
            if let Err(e) = result {
                if e.kind() == io::ErrorKind::BrokenPipe {
                    self.broken_pipe = true;
                } else {
                    eprintln!("glob-match: write error: {e}");
                    self.had_error = true;
                }
                return false;
            }
        }
        true
    }
}

fn run_files(args: &Args, runner: &mut Runner, out: &mut impl Write) {
    let files: Vec<String> = if args.files.is_empty() {
        vec!["-".to_string()]
    } else {
        args.files.clone()
    };
    let multiple = files.len() > 1;
    for name in &files {
        if runner.broken_pipe {
            break;
        }
        let mut reader: Box<dyn BufRead> = if name == "-" {
            Box::new(BufReader::with_capacity(256 * 1024, io::stdin()))
        } else {
            match fs::File::open(name) {
                Ok(file) => Box::new(BufReader::with_capacity(256 * 1024, file)),
                Err(e) => {
                    eprintln!("glob-match: {name}: {e}");
                    runner.had_error = true;
                    continue;
                }
            }
        };
        let prefix = if multiple { Some(name.as_str()) } else { None };
        let mut count: u64 = 0;
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    let keep_going = {
                        let text = line
                            .strip_suffix('\n')
                            .map(|s| s.strip_suffix('\r').unwrap_or(s))
                            .unwrap_or(&line);
                        runner.offer(text, prefix, out, &mut count)
                    };
                    if !keep_going {
                        break;
                    }
                }
                Err(e) => {
                    eprintln!("glob-match: {name}: {e}");
                    runner.had_error = true;
                    break;
                }
            }
        }
        if args.count && !args.quiet {
            let result = if multiple {
                writeln!(out, "{name}:{count}")
            } else {
                writeln!(out, "{count}")
            };
            if let Err(e) = result {
                if e.kind() == io::ErrorKind::BrokenPipe {
                    runner.broken_pipe = true;
                } else {
                    eprintln!("glob-match: write error: {e}");
                    runner.had_error = true;
                }
            }
        }
        if args.quiet && runner.any_match && !runner.had_error {
            break;
        }
    }
}

/// Collect candidate names under `dir`: entry names, or relative paths
/// with `/` separators when recursive. Sorted for deterministic output.
/// Unreadable directories are reported and set `had_error`.
fn collect_dir(dir: &Path, recursive: bool, had_error: &mut bool) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    // Stack of (directory to read, relative prefix). Entries are sorted
    // per directory; the final list is sorted as a whole.
    let mut stack: Vec<(PathBuf, String)> = vec![(dir.to_path_buf(), String::new())];
    while let Some((current, prefix)) = stack.pop() {
        let entries = match fs::read_dir(&current) {
            Ok(entries) => entries,
            Err(e) => {
                eprintln!("glob-match: {}: {e}", current.display());
                *had_error = true;
                continue;
            }
        };
        let mut level: Vec<(String, PathBuf, bool)> = Vec::new();
        for entry in entries {
            match entry {
                Ok(entry) => {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    // file_type does not follow symlinks, so symlinked
                    // directories are listed but never descended into.
                    let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
                    level.push((name, entry.path(), is_dir));
                }
                Err(e) => {
                    eprintln!("glob-match: {}: {e}", current.display());
                    *had_error = true;
                }
            }
        }
        level.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, path, is_dir) in level {
            let relative = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            names.push(relative.clone());
            if recursive && is_dir {
                stack.push((path, relative));
            }
        }
    }
    names.sort();
    names
}

fn run_dir(args: &Args, runner: &mut Runner, out: &mut impl Write) {
    let dir = args.dir.as_deref().expect("run_dir called with --dir");
    let names = collect_dir(Path::new(dir), args.recursive, &mut runner.had_error);
    let mut count: u64 = 0;
    for name in &names {
        if !runner.offer(name, None, out, &mut count) {
            break;
        }
    }
    if args.count && !args.quiet && !runner.broken_pipe {
        if let Err(e) = writeln!(out, "{count}") {
            if e.kind() == io::ErrorKind::BrokenPipe {
                runner.broken_pipe = true;
            } else {
                eprintln!("glob-match: write error: {e}");
                runner.had_error = true;
            }
        }
    }
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("glob-match: {message}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let pattern = match Pattern::compile_with_options(
        &args.pattern,
        Options {
            literal_separator: args.path_mode,
        },
    ) {
        Ok(pattern) => pattern,
        Err(e) => {
            eprintln!("glob-match: invalid pattern {:?}: {e}", args.pattern);
            return ExitCode::from(2);
        }
    };

    let stdout = io::stdout();
    let mut out = BufWriter::with_capacity(256 * 1024, stdout.lock());
    let mut runner = Runner {
        pattern: &pattern,
        scratch: Scratch::new(),
        invert: args.invert,
        count_only: args.count,
        quiet: args.quiet,
        any_match: false,
        had_error: false,
        broken_pipe: false,
    };
    if args.dir.is_some() {
        run_dir(&args, &mut runner, &mut out);
    } else {
        run_files(&args, &mut runner, &mut out);
    }
    if let Err(e) = out.flush() {
        if e.kind() != io::ErrorKind::BrokenPipe {
            eprintln!("glob-match: write error: {e}");
            runner.had_error = true;
        }
    }

    if runner.had_error {
        ExitCode::from(2)
    } else if runner.any_match {
        ExitCode::from(0)
    } else {
        ExitCode::from(1)
    }
}
