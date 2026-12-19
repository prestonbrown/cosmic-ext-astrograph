//! `serve`: sets up the resident service and runs it until it is told to stop.

use std::sync::Arc;

use crate::clipboard::{Clipboard, Protocol};
use crate::naming::Dirs;
use crate::notify::DBusNotifier;
use crate::overlay::{Config as OverlayConfig, OverlaySelector};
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
    // Pictures are tens of megabytes: always map them fresh, so freeing one gives the memory back at once.
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 256 * 1024);
        libc::mallopt(libc::M_TRIM_THRESHOLD, 1024 * 1024);
    }
    crate::log!("service starting, pid {}", std::process::id());
    let notifier = Arc::new(DBusNotifier::session());
    let overlay = Arc::new(OverlaySelector::start(
        OverlayConfig::default(),
        Deps::default_settings_path(&dirs),
        notifier.clone(),
        Box::new(server::request_stop),
    ));
    let service = Service::new(Deps {
        selector: Some(overlay.clone()),
        screens: Box::new(LiveScreens::new(overlay)),
        clipboard: Arc::new(Clipboard {
            only: std::env::var("ASTROGRAPH_DATA_CONTROL")
                .ok()
                .and_then(|w| Protocol::parse(&w)),
        }),
        notifier,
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
