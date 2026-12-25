//! Behaviors of the corner thumbnail and the pin found by review: stable card places, long and slow drags, keyboard
//! ownership, failures, pins during captures. Run by `tools/thumb-check.sh`.

use super::*;

impl Rig {
    fn trashed(&self) -> usize {
        fs::read_dir(self.s.p("home/data/Trash/files"))
            .map(|d| d.count())
            .unwrap_or(0)
    }

    fn two_cards(&mut self) {
        self.capture();
        std::thread::sleep(Duration::from_millis(1100));
        self.capture();
        std::thread::sleep(Duration::from_millis(500));
    }

    fn drag_out(&mut self) {
        let from = card_picture_point(0);
        self.hover(from);
        self.input.send("down");
        self.input.send("wait 0.1");
        for (x, y) in [
            (from.0 - 20.0, from.1 - 20.0),
            (from.0 - 200.0, from.1 - 200.0),
            (800.0, 500.0),
        ] {
            self.input.send(&format!("move {x} {y}"));
            self.input.send("wait 0.1");
        }
    }
}

#[test]
#[ignore]
fn double_click_on_delete_trashes_one_picture() {
    let mut rig = Rig::start();
    rig.two_cards();
    rig.hover(button(0, DELETE));
    for _ in 0..2 {
        rig.input.send("down");
        rig.input.send("wait 0.05");
        rig.input.send("up");
        rig.input.send("wait 0.28");
    }
    rig.input.send("wait 0.5");
    let n = rig.trashed();
    assert_eq!(n, 1, "{}", rig.s.log());
    rig.finish();
}

#[test]
#[ignore]
fn the_card_under_the_pointer_stays_the_same_when_an_older_one_expires() {
    let mut rig = Rig::start();
    rig.capture();
    std::thread::sleep(Duration::from_millis(1100));
    rig.capture();
    std::thread::sleep(Duration::from_millis(1100));
    rig.capture();
    // Pointer on the delete button of the middle card; the oldest expires meanwhile.
    rig.hover(button(1, DELETE));
    let middle = rig.s.shots()[1].clone();
    std::thread::sleep(Duration::from_millis(4500));
    rig.input.send("down");
    rig.input.send("wait 0.05");
    rig.input.send("up");
    rig.input.send("wait 0.5");
    let left = rig.s.shots();
    assert!(
        !left.contains(&middle),
        "the middle card was pointed at, another picture was deleted"
    );
    rig.finish();
}

#[test]
#[ignore]
fn a_drag_held_for_seven_seconds_still_drops() {
    let mut rig = Rig::start();
    rig.capture();
    rig.wait_changed("the thumbnail", |c| c.is_some());
    rig.drag_out();
    rig.input.send("wait 7");
    rig.input.send("move 820 510");
    rig.input.send("wait 0.2");
    rig.input.send("up");
    rig.input.send("wait 1");
    let drops = rig.probe.seen(|s| s.drops.clone());
    assert!(
        drops.len() == 1 && drops[0].starts_with("file://"),
        "{drops:?}\n{}",
        rig.s.log()
    );
    rig.finish();
}

#[test]
#[ignore]
fn an_app_that_asks_for_the_drop_after_a_second_gets_it() {
    let mut rig = Rig::start();
    rig.capture();
    rig.wait_changed("the thumbnail", |c| c.is_some());
    probe::DROP_DELAY.store(1000, std::sync::atomic::Ordering::SeqCst);
    rig.drag_out();
    rig.input.send("wait 0.3");
    rig.input.send("up");
    rig.probe.wait(|s| !s.drops.is_empty(), "the drop");
    probe::DROP_DELAY.store(0, std::sync::atomic::Ordering::SeqCst);
    let drops = rig.probe.seen(|s| s.drops.clone());
    assert!(
        drops[0].starts_with("file://"),
        "{drops:?}\n{}",
        rig.s.log()
    );
    rig.finish();
}

#[test]
#[ignore]
fn a_pin_is_in_a_later_capture_and_stays_undisturbed_on_screen() {
    let mut rig = Rig::start();
    rig.capture();
    rig.wait_changed("the thumbnail", |c| c.is_some());
    rig.click(button(0, PIN));
    rig.park();
    rig.wait_changed("the pin alone", |c| c == Some((480, 270, 1440, 810)));
    std::thread::sleep(Duration::from_millis(1100));
    rig.run("screen");
    let shots = rig.s.shots();
    let (_, _, _, data) = decode(&fs::read(rig.s.shots_dir().join(shots.last().unwrap())).unwrap());
    let bad = mismatches(&data, W);
    assert!(
        (500_000..=960 * 540).contains(&bad),
        "{bad} pixels differ from the bare screen; the pin covers 518400"
    );
    rig.wait_changed("the new card to leave", |c| {
        c == Some((480, 270, 1440, 810))
    });
    rig.finish();
}

#[test]
#[ignore]
fn a_card_hovered_when_a_selection_opens_goes_away_later() {
    let mut rig = Rig::start();
    rig.capture();
    rig.wait_changed("the thumbnail", |c| c.is_some());
    rig.hover(card_picture_point(0));
    rig.run("region");
    rig.wait_log(1, "selection shown");
    rig.input.send("move 300 300");
    rig.input.send("wait 0.3");
    rig.input.send("key esc");
    rig.input.send("wait 1");
    rig.shot("stuck-hover");
    std::thread::sleep(Duration::from_secs(9));
    let c = rig.changed();
    assert!(c.is_none(), "{}", rig.s.log());
    rig.finish();
}

#[test]
#[ignore]
fn a_card_that_appears_under_a_resting_pointer_goes_and_takes_no_keys() {
    let mut rig = Rig::start();
    rig.click((300.0, 300.0));
    rig.probe.wait(|s| s.focused, "focus");
    let p = card_picture_point(0);
    rig.hover(p);
    rig.capture();
    std::thread::sleep(Duration::from_secs(8));
    let c = rig.changed();
    rig.input.send("text ab");
    rig.input.send("wait 0.3");
    let keys = rig.probe.seen(|s| s.keys.clone());
    assert!(c.is_none() && keys == vec![30, 48]);
    rig.finish();
}

#[test]
#[ignore]
fn pinning_leaves_the_keyboard_with_the_app() {
    let mut rig = Rig::start();
    rig.click((300.0, 300.0));
    rig.probe.wait(|s| s.focused, "focus");
    rig.capture();
    rig.wait_changed("the thumbnail", |c| c.is_some());
    rig.click(button(0, PIN));
    rig.park();
    rig.input.send("wait 1");
    rig.input.send("text ab");
    rig.input.send("wait 0.3");
    let keys = rig.probe.seen(|s| s.keys.clone());
    assert_eq!(keys, vec![30, 48]);
    rig.finish();
}

#[test]
#[ignore]
fn a_click_on_copy_gives_the_keyboard_back() {
    let mut rig = Rig::start();
    rig.click((300.0, 300.0));
    rig.probe.wait(|s| s.focused, "focus");
    rig.capture();
    rig.wait_changed("the thumbnail", |c| c.is_some());
    rig.click(button(0, COPY));
    rig.wait_changed("the card to go", |c| c.is_none());
    rig.park();
    rig.input.send("text ab");
    rig.input.send("wait 0.3");
    let keys = rig.probe.seen(|s| s.keys.clone());
    assert_eq!(keys, vec![30, 48]);
    rig.finish();
}

#[test]
#[ignore]
fn a_press_held_into_a_capture_is_forgotten() {
    let mut rig = Rig::start();
    rig.capture();
    rig.wait_changed("the thumbnail", |c| c.is_some());
    let p = card_picture_point(0);
    rig.hover(p);
    rig.input.send("down");
    rig.input.send("wait 0.1");
    rig.run("region");
    rig.wait_log(1, "selection shown");
    rig.input.send("up");
    rig.input.send("wait 0.2");
    rig.input.send("key esc");
    rig.input.send("wait 0.5");
    rig.input.send("move 300 300");
    rig.input.send("wait 0.3");
    rig.hover((p.0 - 60.0, p.1 + 30.0));
    let dragged = rig.s.log().contains("drag started");
    rig.park();
    std::thread::sleep(Duration::from_secs(7));
    let c = rig.changed();
    assert!(!dragged && c.is_none(), "{}", rig.s.log());
    rig.finish();
}

#[test]
#[ignore]
fn a_failed_delete_is_not_shown_as_done() {
    let mut rig = Rig::start();
    fs::write(rig.s.p("home/data"), b"in the way").unwrap();
    rig.capture();
    rig.wait_changed("the thumbnail", |c| c.is_some());
    rig.click(button(0, DELETE));
    rig.input.send("wait 1");
    let (there, c) = (rig.file().exists(), rig.changed());
    assert!(there, "the file is still in its folder");
    assert!(c.is_some(), "the card went although the file stayed");
    rig.finish();
}

#[test]
#[ignore]
fn the_hovered_card_does_not_move_when_the_others_expire() {
    let mut rig = Rig::start();
    rig.two_cards();
    rig.hover(card_picture_point(1));
    std::thread::sleep(Duration::from_millis(5500));
    let c = rig.changed();
    assert!(
        c.is_some_and(|c| c.1 <= card(1).1 + 2),
        "the card moved away from the pointer"
    );
    rig.finish();
}

#[test]
#[ignore]
fn a_thin_picture_can_be_pinned_and_shrunk() {
    let mut rig = Rig::start();
    rig.run("region");
    rig.wait_log(1, "selection shown");
    rig.input.send("move 300 50");
    rig.input.send("wait 0.5");
    rig.input.send("down");
    rig.input.send("wait 0.1");
    for p in ["301 400", "303 700", "304 950"] {
        rig.input.send(&format!("move {p}"));
        rig.input.send("wait 0.05");
    }
    rig.input.send("up");
    rig.wait_log(1, "card ready");
    rig.input.send("wait 0.5");
    rig.capture(); // a second card, to see whether it survives
    rig.click(button(0, PIN));
    rig.input.send("wait 0.5");
    rig.park();
    let pin = rig.changed();
    rig.input.send("move 959 540");
    rig.input.send("move 960 540");
    rig.input.send("wait 0.4");
    for _ in 0..4 {
        rig.input.send("scroll 20");
        rig.input.send("wait 0.2");
    }
    let log = rig.s.log();
    assert!(!log.contains("connection lost"), "{log}");
    assert!(pin.is_some(), "the pin and the other card are still up");
    assert!(rig.changed().is_some());
    rig.finish();
}

#[test]
#[ignore]
fn a_scale_change_with_a_card_and_a_pin_up() {
    let mut rig = Rig::start();
    rig.capture();
    rig.click(button(0, PIN));
    rig.park();
    rig.wait_changed("the pin alone", |c| c == Some((480, 270, 1440, 810)));
    rig.capture();
    set_scale(1.5);
    rig.shot("scale-1-5");
    // The card's center at scale 1.5: the logical screen is 1280 x 720, the card 274 x 152 in 16 px from the corner.
    rig.hover((1.5 * (1280.0 - 16.0 - 164.0), 1.5 * (720.0 - 16.0 - 76.0)));
    rig.shot("scale-1-5-hover");
    let log = rig.s.log();
    set_scale(1.0);
    rig.input.send("wait 0.3");
    let after = rig.changed();
    assert!(!log.contains("connection lost") && rig.svc.try_wait().unwrap().is_none());
    assert!(
        after.is_some(),
        "the pin and the card are still up at scale 1"
    );
    rig.finish();
}

fn set_scale(scale: f64) {
    cosmic_ext_astrograph::testing::require_private_compositor();
    let name = Capturer::connect()
        .unwrap()
        .screens(false)
        .unwrap()
        .remove(0)
        .0;
    let ok = std::process::Command::new("cosmic-randr")
        .args(["mode", "--scale", &scale.to_string(), &name, "1920", "1080"])
        .status()
        .unwrap();
    assert!(ok.success());
    std::thread::sleep(Duration::from_millis(900));
}

#[test]
#[ignore]
fn escape_while_hovering_a_card_reaches_the_app() {
    let mut rig = Rig::start();
    rig.click((300.0, 300.0));
    rig.probe.wait(|s| s.focused, "focus");
    rig.capture();
    rig.wait_changed("the thumbnail", |c| c.is_some());
    rig.hover(card_picture_point(0));
    rig.input.send("key esc");
    rig.input.send("wait 0.5");
    assert_eq!(
        rig.probe.seen(|s| s.keys.clone()),
        vec![1],
        "{}",
        rig.s.log()
    );
    rig.finish();
}

#[test]
#[ignore]
fn a_card_whose_file_was_replaced_goes_at_once_and_a_card_beside_it_stays() {
    let mut rig = Rig::start();
    rig.two_cards();
    rig.park();
    // The newer card sits above the older one (slot 1). Its file is replaced the way the editor saves: a new file
    // renamed over it.
    let names = rig.s.shots();
    let newest = rig.s.shots_dir().join(names.last().unwrap());
    let staged = rig.s.shots_dir().join("staged.tmp");
    fs::write(&staged, b"not the picture any more").unwrap();
    fs::rename(&staged, &newest).unwrap();
    let began = Instant::now();
    // The card of the replaced file goes; the older card stays, and would not expire on its own for seconds yet.
    let deadline = Instant::now() + Duration::from_millis(2500);
    loop {
        let shot = rig.snap();
        let changed =
            |b: Box4| (b.1..b.3).any(|y| (b.0..b.2).any(|x| shot.px(x, y) != rig.base.px(x, y)));
        if !changed(card(1)) && changed(card(0)) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the stale card did not go, or the other one went too\n{}",
            rig.s.log()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    println!(
        "MEASURE stale card went in {} ms",
        began.elapsed().as_millis()
    );
    assert!(rig.s.log().contains("a card's file changed"));
    rig.finish();
}
