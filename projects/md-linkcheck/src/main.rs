use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use md_linkcheck::{check_paths, render};

const USAGE: &str = "\
md-linkcheck — check Markdown links and anchors

usage: md-linkcheck [path ...]

  [path ...]   files or directories to scan recursively for .md files
               (default: current directory)

Verifies relative file targets exist and #anchors match GitHub-style
heading slugs. Inline links, images and reference links are checked;
links in code fences, indented code and inline code are ignored.
External URLs are counted, never fetched. Broken links print as
file:line: target (reason), then a summary line. Exit codes:
0 no broken links, 1 broken links found, 2 usage or I/O error.";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{}", USAGE);
        return ExitCode::from(0);
    }
    if args.iter().any(|a| a.starts_with('-')) {
        eprintln!("{}\n\nunknown option", USAGE);
        return ExitCode::from(2);
    }
    let paths: Vec<PathBuf> = if args.is_empty() {
        vec![PathBuf::from(".")]
    } else {
        args.iter().map(PathBuf::from).collect()
    };
    match check_paths(&paths) {
        Ok(report) => {
            print!("{}", render(&report));
            if report.broken.is_empty() {
                ExitCode::from(0)
            } else {
                ExitCode::from(1)
            }
        }
        Err(e) => {
            eprintln!("md-linkcheck: {}", e);
            ExitCode::from(2)
        }
    }
}
