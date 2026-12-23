//! The Rust file store behind the protocol of blood/journal/store_dump.blood.
use std::io::{BufRead, Write};

use telos_journal::{FileStore, Store, StoreError};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex")).collect()
}

fn show(e: &StoreError) -> String {
    let kind = match e {
        StoreError::Conflict { .. } => "Conflict",
        StoreError::Busy(_) => "Busy",
        StoreError::Corrupt(_) => "Corrupt",
        StoreError::Io(_) => "Io",
    };
    format!("error {kind} {e}")
}

fn opened(path: &str) -> (String, Option<FileStore>) {
    match FileStore::open(path) {
        Ok(mut store) => {
            let cut = store.repaired().map_or("-".to_owned(), |n| n.to_string());
            let records = store.records().expect("records");
            let mut line = format!("open {cut} {}", records.len());
            for r in &records {
                line.push(' ');
                line.push('x');
                line.push_str(&hex(r));
            }
            (line, Some(store))
        }
        Err(e) => (show(&e), None),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut out = std::io::stdout();
    match args[1].as_str() {
        "scan" => {
            std::panic::set_hook(Box::new(|_| {}));
            for path in std::fs::read_to_string(&args[2]).expect("list").lines() {
                let line = std::panic::catch_unwind(|| opened(path).0);
                writeln!(out, "{}", line.unwrap_or("panic".to_owned())).expect("write");
            }
        }
        "append" => {
            let (line, store) = opened(&args[2]);
            writeln!(out, "{line}").expect("write");
            let Some(mut store) = store else { return };
            let mut index = store.records().expect("records").len() as u64;
            for line in std::io::stdin().lock().lines() {
                match store.append(index, &unhex(&line.expect("line"))) {
                    Ok(()) => {
                        writeln!(out, "ack {index}").expect("write");
                        index += 1;
                    }
                    Err(e) => writeln!(out, "{}", show(&e)).expect("write"),
                }
            }
        }
        other => panic!("unknown command {other}"),
    }
}
