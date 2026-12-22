//! `bench-ref tree|vm FILE.telosc RUNS`: milliseconds of each run of `main`, load excluded.
use std::time::Instant;
use telos_embed::Program;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let t = Instant::now();
    let mut p = Program::load(&std::fs::read(&a[2]).unwrap()).unwrap();
    if a[1] == "tree" { p = p.reference(); }
    let load = t.elapsed().as_secs_f64() * 1e3;
    let mut out = String::new();
    let mut last = String::new();
    for _ in 0..a[3].parse::<u32>().unwrap() {
        let t = Instant::now();
        let v = p.call("main", &[]);
        out += &format!("{:.3} ", t.elapsed().as_secs_f64() * 1e3);
        last = match v { Ok(v) => v.to_string(), Err(e) => format!("{e:?}") };
    }
    last.truncate(60);
    let hwm = std::fs::read_to_string("/proc/self/status").unwrap().lines().find(|l| l.starts_with("VmHWM")).unwrap().split_whitespace().nth(1).unwrap().to_owned();
    println!("{out}| {hwm} | {load:.2} | {last}");
}
