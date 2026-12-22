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
    let after = (held(service), held(comp));
    println!("MEASURE 200 captures: service and compositor {before:?} then {after:?}");
    for (who, was, is) in [
        ("service", before.0, after.0),
        ("compositor", before.1, after.1),
    ] {
        assert!(is.fds <= was.fds + 2, "{who}: {was:?} then {is:?}");
        assert!(is.threads <= was.threads + 2, "{who}: {was:?} then {is:?}");
        // One picture in ten kept would be twenty of them.
        assert!(
            is.kb < was.kb + 10 * PICTURE_KB,
            "{who}: {was:?} then {is:?}"
        );
    }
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
    let (_, second) = round(&mut rig);
    println!("MEASURE pins: four up {up:?}, closed {first:?}, four more closed {second:?}");
    assert!(
        up.kb > first.kb + 2 * PICTURE_KB,
        "four pins hold pictures: {up:?}, closed {first:?}"
    );
    assert!(second.fds <= first.fds + 1, "{first:?} then {second:?}");
    assert!(
        second.threads <= first.threads + 1,
        "{first:?} then {second:?}"
    );
    assert!(
        second.kb < first.kb + PICTURE_KB,
        "{first:?} then {second:?}"
    );
    rig.finish();
}
