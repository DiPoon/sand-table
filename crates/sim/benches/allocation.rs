//! 분배 계산의 비용.

use std::hint::black_box;
use std::time::{Duration, Instant};

use sim::allocation::solve;
use sim::testkit::allocation::{Size, random_problem};

fn main() {
    let cases = [
        ("generated (37 hubs, 30 demands)", 37, 20, 0, 30),
        ("generated + loops", 37, 20, 8, 30),
        ("1k (47 hubs, 150 + 30 demands)", 47, 25, 0, 180),
        ("1k + loops", 47, 25, 12, 180),
        ("1k, 3 factions (31 hubs, 100 + 20)", 31, 17, 8, 120),
    ];
    for (name, hubs, junctions, extra_lines, demands) in cases {
        for plenty in [150, 400, 1000, 3000] {
            let size = Size {
                hubs,
                junctions,
                extra_lines,
                demands,
                scale: 1000,
                plenty,
            };
            let (mut total, mut longest) = (Duration::ZERO, Duration::ZERO);
            let problems: Vec<_> = (0..200).map(|s| random_problem(s, size)).collect();
            for problem in &problems {
                let start = Instant::now();
                black_box(solve(problem));
                let took = start.elapsed();
                total += took;
                longest = longest.max(took);
            }
            println!(
                "{name:40} plenty {plenty:4}: mean {:?}, longest {longest:?}",
                total / 200
            );
        }
    }
}
