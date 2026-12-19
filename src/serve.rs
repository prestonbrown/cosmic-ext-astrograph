//! `serve`: sets up the resident service and runs it until it is told to stop.

use std::sync::Arc;

use crate::clipboard::Clipboard;
use crate::naming::Dirs;
use crate::notify::DBusNotifier;
use crate::service::live::LiveScreens;
use crate::service::server::{self, ClaimError};
use crate::service::{Deps, Service};

/// Returns the exit code.
pub fn run() -> i32 {
    let socket = server::socket_path();
    let (claim, listener) = match server::claim(&socket) {
        Ok(c) => c,
        Err(ClaimError::AlreadyRunning) => {
            eprintln!("cosmic-ext-astrograph: a service is already running; this one is exiting");
            return 1;
        }
        Err(e) => {
            eprintln!("cosmic-ext-astrograph: {e}");
            return 1;
        }
    };
    if let Err(e) = crate::log::init() {
        eprintln!("cosmic-ext-astrograph: no log file ({e}); logging to standard error");
    }
    let Some(dirs) = Dirs::from_env() else {
        eprintln!("cosmic-ext-astrograph: no HOME");
        return 1;
    };
    let stop = match server::install_signals() {
        Ok(fd) => fd,
        Err(e) => {
            eprintln!("cosmic-ext-astrograph: cannot handle signals: {e}");
            return 1;
        }
    };
    crate::log!("service starting, pid {}", std::process::id());
    let service = Service::new(Deps {
        selector: None,
        screens: Box::new(LiveScreens::default()),
        clipboard: Arc::new(Clipboard),
        notifier: Arc::new(DBusNotifier::session()),
        settings_path: Deps::default_settings_path(&dirs),
        dirs,
        clock: || chrono::Local::now().naive_local(),
    });
    server::run(&listener, &service, &stop);
    service.abort();
    crate::log!("service stopping");
    drop(claim);
    0
}
