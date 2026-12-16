// Copy into fluido-regularization/examples/reproduce_split.rs of the revision under test.
use fluido_regularization::{expected_split_errors_dot, split_errors_dot, MEASURED_SPLIT_BIAS};
use std::{io::Read, time::Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mode = std::env::args().nth(1).ok_or("use samples or corners")?;
    let mut dot = String::new();
    std::io::stdin().read_to_string(&mut dot)?;
    let start = Instant::now();
    match mode.as_str() {
        "samples" => {
            let report =
                expected_split_errors_dot(&dot, &MEASURED_SPLIT_BIAS, 300_000, 0.005, 12345)?;
            eprintln!("engine_seconds {:.9}", start.elapsed().as_secs_f64());
            for row in report {
                println!(
                    "{:016x} {:016x} {:016x}",
                    row.concentration.to_bits(),
                    row.mean.to_bits(),
                    row.within.to_bits()
                );
            }
        }
        "corners" => {
            let report = split_errors_dot(&dot, 0.05)?;
            eprintln!("engine_seconds {:.9}", start.elapsed().as_secs_f64());
            for row in report {
                println!(
                    "{:016x} {:016x} {:016x} {:016x} {} {}",
                    row.concentration.to_bits(),
                    row.worst.to_bits(),
                    row.l1.to_bits(),
                    row.l2.to_bits(),
                    row.splits,
                    row.exact
                );
            }
        }
        _ => return Err("use samples or corners".into()),
    }
    Ok(())
}
