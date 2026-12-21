//! Sign a curated model list with an offline device seed supplied on stdin.
use anyhow::Result;
use kithrail_identity::Identity;
use std::io::{self, Read};
fn main() -> Result<()> {
    let catalog: Vec<kithrail_inference::Model> = serde_json::from_slice(&std::fs::read(
        std::env::args_os().nth(1).expect("path to JSON catalog"),
    )?)?;
    let mut key = String::new();
    io::stdin().read_to_string(&mut key)?;
    let id = if key.trim().is_empty() {
        Identity::generate()
    } else {
        Identity::from_recovery(&key)?
    };
    eprintln!("Catalog verifying key {}", id.id());
    let signed = id.sign("models", &catalog);
    println!("{}", serde_json::to_string_pretty(&signed)?);
    Ok(())
}
