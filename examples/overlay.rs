//! Runs the selection overlay in a nested compositor and prints what came out. For testing: it refuses to start
//! unless `ASTROGRAPH_NESTED_DISPLAY` names the `WAYLAND_DISPLAY` it would use and that display is not in the
//! live session's runtime directory.
//!
//! ```text
//! overlay [--mode region|window] [--opens N] [--abort-ms MS] [--timings] [--no-cursor-shape]
//!         [--pointer] [--remember X,Y,W,H]
//! ```
//! Each open prints one `RESULT` line and, with `--timings`, `TIMING` lines. `--abort-ms` ends each open that
//! long after it starts. The `READY` line is printed when a surface is up, with the screens it covers.

use cosmic_ext_astrograph::geometry::Rect;
use cosmic_ext_astrograph::overlay::{Config, Ended, Overlay, Request};
use cosmic_ext_astrograph::select::{Mode, Outcome};
use std::time::{Duration, Instant};

fn refuse(why: &str) -> ! {
    eprintln!("overlay example: {why}");
    std::process::exit(2);
}

fn stamp() -> String {
    chrono::Local::now().format("%H:%M:%S%.3f").to_string()
}

fn main() {
    let display = std::env::var("WAYLAND_DISPLAY").unwrap_or_default();
    if display.is_empty()
        || std::env::var("ASTROGRAPH_NESTED_DISPLAY").ok().as_deref() != Some(display.as_str())
    {
        refuse("set ASTROGRAPH_NESTED_DISPLAY to the nested compositor's WAYLAND_DISPLAY");
    }
    let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
    let live = format!("/run/user/{}", unsafe { libc::getuid() });
    if runtime.is_empty() || std::path::Path::new(&runtime) == std::path::Path::new(&live) {
        refuse("XDG_RUNTIME_DIR is the live session's");
    }
    if std::env::var_os("DISPLAY").is_some() {
        refuse("DISPLAY is set");
    }

    let mut request = Request::default();
    let mut config = Config::default();
    let (mut opens, mut abort_ms) = (1u32, None::<u64>);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--mode" => {
                request.mode = match args.next().as_deref() {
                    Some("window") => Mode::Window,
                    Some("region") => Mode::Region,
                    _ => refuse("--mode takes region or window"),
                }
            }
            "--opens" => {
                opens = args
                    .next()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or_else(|| refuse("--opens N"))
            }
            "--abort-ms" => abort_ms = args.next().and_then(|v| v.parse().ok()),
            "--timings" => config.timings = true,
            "--no-cursor-shape" => config.cursor_shape = false,
            "--pointer" => request.pointer = true,
            "--remember" => {
                let v: Vec<f64> = args
                    .next()
                    .unwrap_or_default()
                    .split(',')
                    .filter_map(|n| n.parse().ok())
                    .collect();
                if v.len() != 4 {
                    refuse("--remember X,Y,W,H");
                }
                request.remembered = Some(cosmic_ext_astrograph::overlay::Remembered {
                    screen: String::new(),
                    rect: Rect::new(v[0], v[1], v[2], v[3]),
                    size: (0, 0),
                });
            }
            other => refuse(&format!("unknown argument {other}")),
        }
    }

    let mut overlay = Overlay::connect(config).unwrap_or_else(|e| refuse(&format!("{e}")));
    // The compositor describes its windows to a new connection a moment after it connects; the service keeps
    // one connection for hours, so only a one-off program like this one has to wait.
    std::thread::sleep(Duration::from_millis(400));
    if let Some(r) = &mut request.remembered {
        // The remembered region goes on the first screen the overlay shows.
        if let Some((name, Ok(screen))) = overlay
            .capturer()
            .screens(false)
            .ok()
            .and_then(|s| s.into_iter().next())
        {
            r.screen = name;
            r.size = (
                screen.logical.w.round() as i32,
                screen.logical.h.round() as i32,
            );
        }
    }
    for open in 0..opens {
        let abort = overlay.abort_handle();
        if let Some(ms) = abort_ms {
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(ms));
                abort.abort();
            });
        }
        let begun = Instant::now();
        let mut first = true;
        let result = overlay.select(&request, &mut |update| {
            if first {
                first = false;
                let screens: Vec<String> = update
                    .screens
                    .iter()
                    .map(|s| format!("{}:{}x{}@{}", s.name, s.logical.0, s.logical.1, s.scale))
                    .collect();
                println!(
                    "{} READY open={open} screens={}",
                    stamp(),
                    screens.join(",")
                );
            }
        });
        match result {
            Ok(done) => {
                let what = match &done.outcome {
                    Outcome::Region {
                        screen,
                        rect,
                        copy_only,
                    } => {
                        let px = done.screens.get(*screen).map(|s| {
                            let (w, h) = s.picture.upright_size();
                            rect.to_pixels(s.scale, w, h)
                        });
                        format!(
                            "region screen={screen} rect={},{},{},{} px={:?} copy_only={copy_only}",
                            rect.x,
                            rect.y,
                            rect.w,
                            rect.h,
                            px.map(|p| (p.x, p.y, p.w, p.h))
                        )
                    }
                    Outcome::Window {
                        screen,
                        rect,
                        copy_only,
                        ..
                    } => format!(
                        "window id={:?} screen={screen} rect={},{},{},{} copy_only={copy_only}",
                        done.window.as_ref().map(|w| &w.0),
                        rect.x,
                        rect.y,
                        rect.w,
                        rect.h
                    ),
                    Outcome::Screen { screen, copy_only } => {
                        format!("screen screen={screen} copy_only={copy_only}")
                    }
                    Outcome::Cancel => "cancel".to_string(),
                };
                println!(
                    "{} RESULT open={open} ended={} {what} ms={}",
                    stamp(),
                    match done.ended {
                        Ended::Chosen => "chosen",
                        Ended::Aborted => "aborted",
                        Ended::ScreensChanged => "screens-changed",
                        Ended::SurfaceClosed => "closed",
                        Ended::ChooseFolder => "choose-folder",
                    },
                    begun.elapsed().as_millis()
                );
                let ms = |v: &[Duration]| {
                    let mut v: Vec<f64> = v.iter().map(|d| d.as_secs_f64() * 1000.0).collect();
                    v.sort_by(f64::total_cmp);
                    v
                };
                for (name, v) in [
                    ("open_to_drawn", &done.timings.open_to_drawn),
                    ("motion_to_commit", &done.timings.motion_to_commit),
                    ("motion_to_drawn", &done.timings.motion_to_drawn),
                ] {
                    for d in ms(v) {
                        println!("TIMING {name} {d:.3}");
                    }
                }
            }
            Err(e) => {
                println!("{} ERROR open={open} {e}", stamp());
                std::process::exit(1);
            }
        }
    }
}
