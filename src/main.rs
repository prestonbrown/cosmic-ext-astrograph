//! cosmic-ext-astrograph
//!
//!   serve                       the resident service (started on demand or at login)
//!   region | window             open the selection; the same command again closes it
//!   screen [NAME]               capture a whole screen
//!   cancel | status
//!   keys install [--replace] [--mac] | remove | status

use std::process::ExitCode;

use cosmic_ext_astrograph::service::protocol::Request;
use cosmic_ext_astrograph::{client, keys, serve};

const USAGE: &str = "usage: cosmic-ext-astrograph serve | region | window | screen [NAME] | cancel | status | keys install [--replace] [--mac] | keys remove | keys status";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let code = match args.as_slice() {
        ["serve"] => serve::run(),
        ["region"] => client::run(Request::Region),
        ["window"] => client::run(Request::Window),
        ["screen"] => client::run(Request::Screen(None)),
        ["screen", name] => client::run(Request::Screen(Some((*name).to_owned()))),
        ["cancel"] => client::run(Request::Cancel),
        ["status"] => client::run(Request::Status),
        ["keys", rest @ ..] => keys::run(rest),
        _ => {
            eprintln!("{USAGE}");
            2
        }
    };
    ExitCode::from(code as u8)
}
