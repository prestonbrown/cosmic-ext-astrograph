//! cosmic-ext-astrograph-editor FILE: the markup editor window. `cosmic-ext-astrograph edit FILE` starts it.

mod app;
mod exit;
mod help;
mod holders;
mod icons;
mod menus;
mod panel;
mod surface;
mod text;

use std::path::PathBuf;

const USAGE: &str = "usage: cosmic-ext-astrograph-editor FILE | --version | --help";

fn main() {
    let args: Vec<String> = match std::env::args_os()
        .skip(1)
        .map(|a| a.into_string())
        .collect()
    {
        Ok(a) => a,
        Err(_) => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    };
    let file = match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["--version" | "-V"] => {
            println!("cosmic-ext-astrograph-editor {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        ["--help" | "-h"] => {
            println!("{USAGE}");
            return;
        }
        [file] => PathBuf::from(file),
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    };
    std::process::exit(app::run(file));
}
