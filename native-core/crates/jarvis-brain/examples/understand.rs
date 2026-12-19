//! Понять фразы из аргументов или stdin и показать решение (JSON) и время.
//!   cargo run --release -p jarvis-brain --example understand -- "поставь таймер на 5 минут"
use std::io::BufRead;
use std::time::Instant;

use jarvis_brain::{Brain, Voice};

fn main() {
    let t = Instant::now();
    let mut b = Brain::builtin();
    eprintln!("каталог: {} команд за {:.1} мс", b.catalog.commands.len(), t.elapsed().as_secs_f64() * 1000.0);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let lines: Vec<String> = if args.is_empty() { std::io::stdin().lock().lines().map_while(Result::ok).collect() } else { args };
    for l in lines {
        let t = Instant::now();
        let d = b.understand(&l, Voice::Owner);
        let us = t.elapsed().as_micros();
        println!("{l}  →  {}  ({us} мкс)", serde_json::to_string(&d).unwrap());
    }
}
