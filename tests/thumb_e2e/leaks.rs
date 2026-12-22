//! What the service and the compositor hold after many captures and after pins are closed. Run by
//! `tools/thumb-check.sh`.

use super::*;

/// One picture of the nested output, four bytes a pixel, in kB.
const PICTURE_KB: u64 = 1920 * 1080 * 4 / 1024;

#[derive(Clone, Copy, Debug)]
struct Held {
    kb: u64,
    fds: usize,
    threads: usize,
}

fn held(pid: u32) -> Held {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    let kb = status
        .lines()
        .find_map(|l| l.strip_prefix("VmRSS:"))
        .and_then(|v| v.trim().trim_end_matches(" kB").parse().ok())
        .expect("VmRSS");
    let count = |what: &str| fs::read_dir(format!("/proc/{pid}/{what}")).unwrap().count();
    Held {
        kb,
        fds: count("fd"),
        threads: count("task"),
    }
}

impl Held {
    fn within(&self, was: &Held, fds: usize, threads: usize, kb: u64) -> bool {
        self.fds <= was.fds + fds && self.threads <= was.threads + threads && self.kb < was.kb + kb
    }
}

/// What `pid` holds once that is within the limits over `was`. A busy machine frees late; what is still held after
/// 20 s is a leak.
fn freed(who: &str, pid: u32, was: Held, fds: usize, threads: usize, kb: u64) -> Held {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let is = held(pid);
        if is.within(&was, fds, threads, kb) {
            return is;
        }
        assert!(Instant::now() < deadline, "{who}: {was:?} then {is:?}");
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn compositor() -> u32 {
    std::env::var("ASTROGRAPH_COMP_PID")
        .expect("tools/thumb-check.sh sets ASTROGRAPH_COMP_PID")
        .parse()
        .unwrap()
}

impl Rig {
    /// Waits until no card is on screen and what is freed afterwards has been freed.
    fn settle(&mut self) {
        self.wait_changed("the cards to go", |c| c.is_none());
        std::thread::sleep(Duration::from_secs(2));
    }

    fn captures(&self, count: usize) {
        for n in 0..count {
            let out = self.s.cli(&["screen"]);
            assert!(out.status.success(), "{n}: {}", text(&out.stderr));
        }
    }
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/thumb-check.sh"]
fn two_hundred_captures_leak_nothing() {
    let mut rig = Rig::start();
    let (service, comp) = (rig.svc.id(), compositor());
    // The first captures fill caches and start the threads that stay.
    rig.captures(20);
    rig.settle();
    let before = (held(service), held(comp));
    rig.captures(200);
    rig.settle();
    // One picture in ten kept would be twenty of them.
    let kb = 10 * PICTURE_KB;
    let after = (
        freed("service", service, before.0, 2, 2, kb),
        freed("compositor", comp, before.1, 2, 2, kb),
    );
    println!("MEASURE 200 captures: service and compositor {before:?} then {after:?}");
    rig.finish();
}

#[test]
#[ignore = "needs a nested cosmic-comp: tools/thumb-check.sh"]
fn closed_pins_free_what_they_held() {
    let mut rig = Rig::start();
    let service = rig.svc.id();
    let mut round = |rig: &mut Rig| {
        for _ in 0..4 {
            rig.capture();
            rig.input.send("wait 0.3");
            rig.click(button(0, PIN));
            rig.park();
            rig.input.send("wait 0.8");
        }
        let up = held(service);
        for _ in 0..4 {
            rig.hover((900.0, 500.0));
            for _ in 0..2 {
                rig.input.send("down");
                rig.input.send("wait 0.03");
                rig.input.send("up");
                rig.input.send("wait 0.08");
            }
            rig.input.send("wait 0.6");
        }
        rig.settle();
        (up, held(service))
    };
    let (up, first) = round(&mut rig);
    assert!(
        up.kb > first.kb + 2 * PICTURE_KB,
        "four pins hold pictures: {up:?}, closed {first:?}"
    );
    round(&mut rig);
    let second = freed("service", service, first, 1, 1, PICTURE_KB);
    println!("MEASURE pins: four up {up:?}, closed {first:?}, four more closed {second:?}");
    rig.finish();
}
