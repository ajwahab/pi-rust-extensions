use std::process::ExitCode;

pub type Extension = (&'static str, fn() -> ExitCode);

pub fn run(extensions: &[Extension]) -> ExitCode {
    let name = std::env::args().nth(1).unwrap_or_default();
    match extensions.iter().find(|(id, _)| *id == name) {
        Some((_, run)) => run(),
        None => {
            let names: Vec<&str> = extensions.iter().map(|(id, _)| *id).collect();
            eprintln!(
                "usage: {} <extension>\nextensions: {}",
                env!("CARGO_BIN_NAME"),
                names.join(", ")
            );
            ExitCode::from(2)
        }
    }
}

#[test]
fn dispatch_matches_marketplace() {
    let catalog: pi_ext_e2e::Value = include_str!("../../../marketplace.json").parse().unwrap();
    let mut expected: Vec<&str> = catalog["extensions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["binary"].as_str().unwrap_or("pi-rust-ext") == env!("CARGO_BIN_NAME"))
        .map(|entry| entry["name"].as_str().unwrap())
        .collect();
    let mut actual: Vec<&str> = super::EXTENSIONS.iter().map(|(id, _)| *id).collect();
    expected.sort_unstable();
    actual.sort_unstable();
    assert_eq!(actual, expected);
}
