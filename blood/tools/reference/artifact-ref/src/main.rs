//! The Rust reference for blood/cli/artifact.blood: same arguments, same output lines.
use std::io::Write;
use telos_ir::artifact::{Limits, decode, encode};

fn verdict(bytes: &[u8], times: u64) -> String {
    let mut last = "ok".to_owned();
    for _ in 0..times {
        last = match decode(bytes, &Limits::default()) {
            Err(e) => format!("refused: {e}"),
            Ok(program) => match encode(&program) {
                Err(e) => format!("refused: {e}"),
                Ok(again) => if again == bytes { "ok" } else { "differs" }.to_owned(),
            },
        };
    }
    last
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (mut paths, mut times, mut i) = (Vec::new(), 1, 0);
    while i < args.len() {
        match args[i].as_str() {
            "--list" => {
                let text = std::fs::read_to_string(&args[i + 1]).expect("list");
                paths.extend(text.lines().filter(|l| !l.is_empty()).map(str::to_owned));
                i += 2;
            }
            "--repeat" => {
                times = args[i + 1].parse().expect("count");
                i += 2;
            }
            path => {
                paths.push(path.to_owned());
                i += 1;
            }
        }
    }
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    for path in paths {
        let bytes = std::fs::read(&path).expect("reads");
        writeln!(out, "{}\t{path}", verdict(&bytes, times)).expect("writes");
    }
}
