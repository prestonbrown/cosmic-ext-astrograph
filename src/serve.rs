//! `serve`: sets up the resident service and runs it until it is told to stop.

use std::sync::Arc;
use std::time::Duration;

use crate::clipboard::{Clipboard, Protocol};
use crate::naming::Dirs;
use crate::notify::DBusNotifier;
use crate::overlay::{Config as OverlayConfig, OverlaySelector, Timing};
use crate::service::live::LiveScreens;
use crate::service::server::{self, ClaimError};
use crate::service::{Deps, Service};
use crate::thumb::{self, Thumbs};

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
    // `ASTROGRAPH_COMPOSITOR_WAIT_MS` shortens how long a missing compositor is waited for, for tests.
    let mut timing = Timing::default();
    if let Some(ms) = std::env::var("ASTROGRAPH_COMPOSITOR_WAIT_MS")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        timing.gone_after = Duration::from_millis(ms);
    }
    let overlay = Arc::new(OverlaySelector::start_with(
        OverlayConfig::default(),
        Deps::default_settings_path(&dirs),
        notifier.clone(),
        Box::new(server::request_stop),
        timing,
        OverlaySelector::folder_chooser(),
    ));
    let clipboard = Arc::new(Clipboard {
        only: std::env::var("ASTROGRAPH_DATA_CONTROL")
            .ok()
            .and_then(|w| Protocol::parse(&w)),
    });
    let thumbs = Arc::new(Thumbs::new({
        let (clipboard, dirs, notifier) = (clipboard.clone(), dirs.clone(), notifier.clone());
        move || thumb::Config {
            clipboard: clipboard.clone(),
            config_home: dirs.config_home.clone(),
            data_home: dirs.data_home(),
            notifier: notifier.clone(),
        }
    }));
    crate::keys_offer::offer_in_background(Deps::default_settings_path(&dirs));
    let service = Service::new(Deps {
        selector: Some(overlay.clone()),
        screens: Box::new(LiveScreens::new(overlay)),
        clipboard,
        thumbs,
        notifier,
        shutter: Arc::new(crate::sound::SystemShutter::default()),
        settings_path: Deps::default_settings_path(&dirs),
        dirs,
        clock: || chrono::Local::now().naive_local(),
    });
    server::run(&listener, &service, &stop);
    service.abort();
    // A card of the keys offer must not outlive the service: its buttons would have nobody to answer.
    let _ = crate::keys_offer::Offer::service()
        .close_card()
        .recv_timeout(Duration::from_secs(1));
    crate::log!("service stopping");
    drop(claim);
    0
}
