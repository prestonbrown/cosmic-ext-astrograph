use super::*;
use crate::overlay::bar_layout::Offer;
use crate::overlay::layout::IRect;

/// Eight pixels a character for body text and six for small text, so every size below is worked out by hand.
fn body(s: &str) -> i32 {
    8 * s.chars().count() as i32
}
fn small(s: &str) -> i32 {
    6 * s.chars().count() as i32
}

fn options() -> Options {
    Options {
        save_to: SaveTo::Screenshots,
        timer: Timer::None,
        show_pointer: false,
        remember: false,
        show_thumbnail: true,
        show_magnifier: false,
        copy_to_clipboard: true,
        shutter_sound: true,
    }
}

fn bar_on(screen: (i32, i32), offer: bool) -> Toolbar {
    let mut t = Toolbar::new(options(), Mode::Region, offer, false);
    t.relayout(screen, &body, &small);
    t
}

fn p(x: f64, y: f64) -> Point {
    Point::new(x, y)
}

fn center(t: &Toolbar, item: Item) -> Point {
    let r = t.layout().rect_of(item).unwrap();
    p(
        f64::from(r.x) + f64::from(r.w) / 2.0,
        f64::from(r.y) + f64::from(r.h) / 2.0,
    )
}

fn click(t: &mut Toolbar, item: Item) -> Vec<Effect> {
    let at = center(t, item);
    assert!(t.press(at).used);
    t.release(at).effects
}

#[test]
fn the_bar_is_centered_above_the_bottom_margin_with_hand_worked_sizes() {
    // Button width: 12 + 20 + 8 + text + 12, up to a multiple of four: "Screen" 48 -> 100, "Options" 56 -> 108.
    // Bar: 8 + (4 + 300 + 4) + 8 + 108 + 8 = 440, centered on 1000 -> x 280; 56 high, 48 above the bottom.
    // Buttons start 8 + 4 in from the bar's edge.
    let t = bar_on((1000, 700), false);
    let l = t.layout();
    assert_eq!(l.bar, IRect::new(280, 596, 440, 56));
    assert_eq!(l.segments, IRect::new(288, 604, 308, 40));
    assert_eq!(l.rect_of(Item::Screen), Some(IRect::new(292, 608, 100, 32)));
    assert_eq!(l.rect_of(Item::Window), Some(IRect::new(392, 608, 100, 32)));
    assert_eq!(l.rect_of(Item::Region), Some(IRect::new(492, 608, 100, 32)));
    assert_eq!(
        l.rect_of(Item::Options),
        Some(IRect::new(604, 604, 108, 40))
    );
    assert!(!l.icons_only);
}

#[test]
fn a_point_finds_the_button_under_it_and_the_gaps_belong_to_no_button() {
    let t = bar_on((1000, 700), false);
    let l = t.layout();
    assert_eq!(l.item_at(p(300.0, 620.0)), Some(Item::Screen));
    assert_eq!(l.item_at(p(391.9, 620.0)), Some(Item::Screen));
    assert_eq!(l.item_at(p(392.0, 620.0)), Some(Item::Window));
    assert_eq!(l.item_at(p(650.0, 620.0)), Some(Item::Options));
    // The padding of the bar and the gap before Options are on the toolbar but on no button.
    assert_eq!(l.item_at(p(284.0, 600.0)), None);
    assert!(l.covers(p(284.0, 600.0)));
    assert_eq!(l.item_at(p(600.0, 625.0)), None);
    assert!(l.covers(p(600.0, 625.0)));
    // Outside.
    assert!(!l.covers(p(279.0, 620.0)));
    assert!(!l.covers(p(720.0, 620.0)));
    assert!(!l.covers(p(500.0, 595.0)));
    assert!(!l.covers(p(500.0, 652.0)));
}

#[test]
fn a_narrow_screen_drops_the_labels_and_a_very_narrow_one_keeps_the_bar_on_the_screen_edge() {
    // 400 wide leaves 368 after the margins; 440 does not fit. Icon-only buttons are 44 wide:
    // 8 + (4 + 132 + 4) + 8 + 44 + 8 = 208, centered on 400 -> x 96.
    let t = bar_on((400, 700), false);
    assert!(t.layout().icons_only);
    assert_eq!(t.layout().bar, IRect::new(96, 596, 208, 56));
    assert_eq!(
        t.layout().rect_of(Item::Screen),
        Some(IRect::new(108, 608, 44, 32))
    );
    // Narrower than the bar itself: it starts at the edge instead of at a negative position.
    let t = bar_on((180, 700), false);
    assert_eq!(t.layout().bar.x, 0);
}

#[test]
fn a_short_screen_keeps_the_bar_inside_it() {
    let t = bar_on((1000, 60), false);
    assert_eq!(t.layout().bar.y, 0);
    let t = bar_on((1000, 0), false);
    assert_eq!(t.layout().bar.y, 0);
}

#[test]
fn the_surface_covers_the_bar_the_panel_and_the_room_for_a_hint_and_never_resizes_with_the_panel() {
    let mut t = bar_on((1000, 700), false);
    let closed = t.layout().bounds;
    assert!(IRect::new(280, 596, 440, 56).inside(&closed));
    assert!(closed.bottom() <= 700);
    let hint_room = IRect::new(280, 652, 440, 36);
    assert!(hint_room.inside(&closed));
    t.key(Nav::Options);
    t.relayout((1000, 700), &body, &small);
    let panel = t.layout().panel.expect("open");
    assert!(panel.inside(&t.layout().bounds));
    assert_eq!(t.layout().bounds, closed);
    // The panel is right-aligned with the bar and sits 8 above it.
    assert_eq!(panel.right(), 720);
    assert_eq!(panel.bottom(), 588);
}

#[test]
fn the_panel_and_the_first_run_line_stack_above_the_bar_inside_the_screen() {
    let mut t = bar_on((1000, 800), true);
    t.key(Nav::Options);
    t.relayout((1000, 800), &body, &small);
    let l = t.layout();
    let offer = l.offer.expect("offer");
    let panel = l.panel.expect("panel");
    assert_eq!(offer.bottom(), l.bar.y - 8);
    assert_eq!(panel.bottom(), offer.y - 8);
    assert!(panel.inside(&IRect::new(0, 0, 1000, 800)));
    assert!(l.bounds.y <= panel.y && offer.inside(&l.bounds));
}

#[test]
fn on_a_screen_too_short_for_both_the_first_run_line_steps_aside_while_the_panel_is_open() {
    // 636 high: the bar is at 532, the line at 440..524, so a 520 high panel does not fit above the line.
    let mut t = bar_on((1000, 636), true);
    assert!(t.layout().offer.is_some());
    t.key(Nav::Options);
    t.relayout((1000, 636), &body, &small);
    let l = t.layout();
    assert_eq!(l.offer, None);
    assert!(l.rect_of(Item::SetUp).is_none());
    assert_eq!(l.panel.expect("panel").bottom(), l.bar.y - 8);
    t.key(Nav::Escape);
    t.relayout((1000, 636), &body, &small);
    assert!(
        t.layout().offer.is_some(),
        "the line is back when the panel closes"
    );
}

#[test]
fn on_a_short_screen_the_panel_is_pushed_down_to_the_top_edge() {
    let mut t = bar_on((1000, 300), false);
    t.key(Nav::Options);
    t.relayout((1000, 300), &body, &small);
    assert_eq!(t.layout().panel.unwrap().y, 0);
}

#[test]
fn a_press_on_the_toolbar_is_swallowed_with_its_release_and_a_press_elsewhere_is_not() {
    let mut t = bar_on((1000, 700), false);
    let on = p(284.0, 600.0); // bar padding, no button
    let h = t.press(on);
    assert!(h.used && h.effects.is_empty());
    assert!(
        t.release(p(100.0, 100.0)).used,
        "the release is swallowed wherever it happens"
    );
    assert!(!t.release(p(100.0, 100.0)).used, "and only once");
    assert!(!t.press(p(100.0, 100.0)).used);
    assert!(!t.release(p(100.0, 100.0)).used);
}

#[test]
fn a_click_needs_the_release_on_the_same_button() {
    let mut t = bar_on((1000, 700), false);
    let down = center(&t, Item::Window);
    t.press(down);
    let h = t.release(center(&t, Item::Region));
    assert!(h.used && h.effects.is_empty());
    assert_eq!(t.mode, Mode::Region);
    assert_eq!(
        click(&mut t, Item::Window),
        vec![Effect::Mode(Mode::Window)]
    );
    assert_eq!(t.mode, Mode::Window);
    assert_eq!(click(&mut t, Item::Screen), vec![Effect::TakeScreen]);
}

#[test]
fn nothing_is_hit_while_the_toolbar_is_hidden_for_a_drag_and_it_returns_afterwards() {
    let mut t = bar_on((1000, 700), false);
    assert!(t.set_hidden(true));
    assert!(!t.set_hidden(true));
    let at = center(&t, Item::Screen);
    assert!(!t.press(at).used);
    assert!(!t.release(at).used);
    assert!(!t.covers(at));
    t.pointer(Some(at));
    assert_eq!(t.hover(), None);
    assert!(t.set_hidden(false));
    assert!(t.covers(at));
    t.pointer(Some(at));
    assert_eq!(t.hover(), Some(Item::Screen));
}

#[test]
fn hover_follows_the_pointer_and_clears_when_it_leaves_the_screen() {
    let mut t = bar_on((1000, 700), false);
    assert!(t.pointer(Some(center(&t, Item::Options))));
    assert!(!t.pointer(Some(center(&t, Item::Options))));
    assert_eq!(t.hover(), Some(Item::Options));
    assert!(t.pointer(None));
    assert_eq!(t.hover(), None);
}

#[test]
fn options_open_by_click_and_a_click_outside_closes_them_without_starting_anything() {
    let mut t = bar_on((1000, 700), false);
    assert!(click(&mut t, Item::Options).is_empty());
    assert!(t.panel_open());
    t.relayout((1000, 700), &body, &small);
    let h = t.press(p(50.0, 50.0));
    assert!(
        h.used,
        "the press that closes the panel never reaches the selection"
    );
    assert!(!t.panel_open());
    assert!(t.release(p(50.0, 50.0)).used);
    assert!(
        !t.press(p(50.0, 50.0)).used,
        "the next press is the selection's"
    );
}

#[test]
fn every_option_row_changes_exactly_its_own_field() {
    let mut t = bar_on((1000, 700), false);
    click(&mut t, Item::Options);
    t.relayout((1000, 700), &body, &small);
    let mut want = options();
    want.save_to = SaveTo::Desktop;
    assert_eq!(
        click(&mut t, Item::Save(Dest::Desktop)),
        vec![Effect::Changed(want.clone())]
    );
    want.save_to = SaveTo::Clipboard;
    assert_eq!(
        click(&mut t, Item::Save(Dest::Clipboard)),
        vec![Effect::Changed(want.clone())]
    );
    want.save_to = SaveTo::Screenshots;
    assert_eq!(
        click(&mut t, Item::Save(Dest::Screenshots)),
        vec![Effect::Changed(want.clone())]
    );
    want.timer = Timer::Secs10;
    assert_eq!(
        click(&mut t, Item::Timer(Timer::Secs10)),
        vec![Effect::Changed(want.clone())]
    );
    want.timer = Timer::Secs5;
    assert_eq!(
        click(&mut t, Item::Timer(Timer::Secs5)),
        vec![Effect::Changed(want.clone())]
    );
    want.show_pointer = true;
    assert_eq!(
        click(&mut t, Item::ShowPointer),
        vec![Effect::Changed(want.clone())]
    );
    want.remember = true;
    assert_eq!(
        click(&mut t, Item::Remember),
        vec![Effect::Changed(want.clone())]
    );
    want.show_thumbnail = false;
    assert_eq!(
        click(&mut t, Item::ShowThumbnail),
        vec![Effect::Changed(want.clone())]
    );
    want.show_magnifier = true;
    assert_eq!(
        click(&mut t, Item::ShowMagnifier),
        vec![Effect::Changed(want.clone())]
    );
    want.copy_to_clipboard = false;
    assert_eq!(
        click(&mut t, Item::CopyToClipboard),
        vec![Effect::Changed(want.clone())]
    );
    want.shutter_sound = false;
    assert_eq!(
        click(&mut t, Item::ShutterSound),
        vec![Effect::Changed(want.clone())]
    );
    want.show_pointer = false;
    assert_eq!(
        click(&mut t, Item::ShowPointer),
        vec![Effect::Changed(want)]
    );
}

#[test]
fn other_folder_asks_the_host_to_choose_and_changes_nothing_itself() {
    let mut t = bar_on((1000, 700), false);
    click(&mut t, Item::Options);
    t.relayout((1000, 700), &body, &small);
    assert_eq!(
        click(&mut t, Item::Save(Dest::Other)),
        vec![Effect::ChooseFolder]
    );
    assert_eq!(t.options, options());
}

#[test]
fn a_chosen_folder_is_named_in_its_row() {
    assert_eq!(
        crate::overlay::bar_layout::save_label(Dest::Other, Some("Shots")),
        "Other folder: Shots"
    );
    assert_eq!(
        crate::overlay::bar_layout::save_label(Dest::Other, None),
        "Other folder\u{2026}"
    );
}

#[test]
fn f6_moves_the_keyboard_to_the_bar_and_tab_visits_the_buttons_in_order_and_wraps() {
    let mut t = bar_on((1000, 700), false);
    assert!(
        !t.key(Nav::Tab).used,
        "without focus Tab belongs to the selection"
    );
    assert!(t.key(Nav::Focus).used);
    assert_eq!(t.focus(), Some(Item::Region), "starts on the current mode");
    t.key(Nav::Tab);
    assert_eq!(t.focus(), Some(Item::Options));
    t.key(Nav::Tab);
    assert_eq!(t.focus(), Some(Item::Screen));
    t.key(Nav::BackTab);
    assert_eq!(t.focus(), Some(Item::Options));
    t.key(Nav::Left);
    assert_eq!(t.focus(), Some(Item::Region));
    t.key(Nav::Right);
    assert_eq!(t.focus(), Some(Item::Options));
    assert!(t.key(Nav::Focus).used);
    assert_eq!(t.focus(), None);
    assert!(!t.key(Nav::Tab).used, "back to the selection");
}

#[test]
fn enter_and_space_on_a_focused_button_press_it() {
    let mut t = bar_on((1000, 700), false);
    t.key(Nav::Focus);
    t.key(Nav::Left); // Window
    assert_eq!(t.focus(), Some(Item::Window));
    assert_eq!(t.key(Nav::Enter).effects, vec![Effect::Mode(Mode::Window)]);
    t.key(Nav::Left); // Screen
    assert_eq!(t.key(Nav::Space).effects, vec![Effect::TakeScreen]);
}

#[test]
fn arrows_and_enter_belong_to_the_selection_until_the_toolbar_has_the_keyboard() {
    let mut t = bar_on((1000, 700), false);
    for nav in [
        Nav::Left,
        Nav::Right,
        Nav::Up,
        Nav::Down,
        Nav::Enter,
        Nav::Space,
        Nav::Tab,
    ] {
        assert!(!t.key(nav).used, "{nav:?}");
    }
}

#[test]
fn o_opens_the_options_on_the_current_choice_and_the_arrows_walk_the_rows() {
    let mut t = bar_on((1000, 700), false);
    t.options.timer = Timer::Secs5;
    assert!(t.key(Nav::Options).used);
    t.relayout((1000, 700), &body, &small);
    assert!(t.panel_open());
    assert_eq!(t.focus(), Some(Item::Save(Dest::Screenshots)));
    t.key(Nav::Down);
    assert_eq!(t.focus(), Some(Item::Save(Dest::Desktop)));
    t.key(Nav::Down);
    t.key(Nav::Down);
    assert_eq!(t.focus(), Some(Item::Save(Dest::Other)));
    t.key(Nav::Down);
    assert_eq!(
        t.focus(),
        Some(Item::Timer(Timer::Secs5)),
        "the timer row enters on its current value"
    );
    t.key(Nav::Right);
    assert_eq!(t.focus(), Some(Item::Timer(Timer::Secs10)));
    t.key(Nav::Right);
    assert_eq!(
        t.focus(),
        Some(Item::Timer(Timer::Secs10)),
        "no wrap inside a row"
    );
    t.key(Nav::Left);
    t.key(Nav::Left);
    assert_eq!(t.focus(), Some(Item::Timer(Timer::None)));
    assert_eq!(
        t.key(Nav::Enter).effects,
        vec![Effect::Changed(Options {
            timer: Timer::None,
            ..options()
        })]
    );
    t.key(Nav::Down);
    assert_eq!(t.focus(), Some(Item::ShowPointer));
    t.key(Nav::Down);
    assert_eq!(t.focus(), Some(Item::Remember));
    t.key(Nav::Down);
    assert_eq!(t.focus(), Some(Item::ShowThumbnail));
    for _ in 0..4 {
        t.key(Nav::Down);
    }
    assert_eq!(
        t.focus(),
        Some(Item::ShutterSound),
        "the last row stays last"
    );
    for _ in 0..6 {
        t.key(Nav::Up);
    }
    assert_eq!(t.focus(), Some(Item::Timer(Timer::None)));
}

#[test]
fn tab_inside_the_options_visits_every_row_and_wraps() {
    let mut t = bar_on((1000, 700), false);
    t.key(Nav::Options);
    t.relayout((1000, 700), &body, &small);
    let mut seen = vec![t.focus().unwrap()];
    for _ in 0..15 {
        t.key(Nav::Tab);
        seen.push(t.focus().unwrap());
    }
    assert_eq!(
        seen,
        vec![
            Item::Save(Dest::Screenshots),
            Item::Save(Dest::Desktop),
            Item::Save(Dest::Clipboard),
            Item::Save(Dest::Other),
            Item::Timer(Timer::None),
            Item::Timer(Timer::Secs5),
            Item::Timer(Timer::Secs10),
            Item::ShowPointer,
            Item::Remember,
            Item::ShowThumbnail,
            Item::ShowMagnifier,
            Item::CopyToClipboard,
            Item::ShutterSound,
            Item::KeysSwitch,
            Item::Keys,
            Item::Save(Dest::Screenshots),
        ]
    );
    t.key(Nav::BackTab);
    assert_eq!(t.focus(), Some(Item::Keys));
}

#[test]
fn while_the_options_are_open_every_key_but_escape_stays_out_of_the_selection() {
    let mut t = bar_on((1000, 700), false);
    t.key(Nav::Options);
    t.relayout((1000, 700), &body, &small);
    for nav in [
        Nav::Left,
        Nav::Right,
        Nav::Up,
        Nav::Down,
        Nav::Tab,
        Nav::BackTab,
        Nav::Enter,
        Nav::Space,
    ] {
        assert!(t.key(nav).used, "{nav:?}");
    }
}

#[test]
fn escape_closes_the_options_first_and_only_then_lets_the_selection_cancel() {
    let mut t = bar_on((1000, 700), false);
    t.key(Nav::Options);
    t.relayout((1000, 700), &body, &small);
    assert!(t.key(Nav::Escape).used);
    assert!(!t.panel_open());
    assert_eq!(t.focus(), None);
    assert!(
        !t.key(Nav::Escape).used,
        "the second Escape is the selection's"
    );
    // Escape with the keyboard on the bar leaves the bar and still cancels.
    t.key(Nav::Focus);
    assert!(!t.key(Nav::Escape).used);
    assert_eq!(t.focus(), None);
}

#[test]
fn o_again_closes_the_options_and_does_nothing_during_a_drag() {
    let mut t = bar_on((1000, 700), false);
    t.key(Nav::Options);
    assert!(t.panel_open());
    t.key(Nav::Options);
    assert!(!t.panel_open());
    t.set_hidden(true);
    assert!(!t.key(Nav::Options).used);
    assert!(!t.panel_open());
    assert!(!t.key(Nav::Focus).used);
}

#[test]
fn the_first_run_line_offers_two_buttons_and_not_now_is_final() {
    let mut t = bar_on((1000, 700), true);
    assert_eq!(*t.offer(), Offer::Ask);
    let l = t.layout();
    assert!(l.rect_of(Item::SetUp).is_some() && l.rect_of(Item::NotNow).is_some());
    // The offer box is 84 high (12 + a 20 line + 8 + 32 of buttons + 12), directly above the bar with an 8 gap.
    assert_eq!(l.offer.unwrap().h, 84);
    let texts: Vec<&str> = l.labels.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, vec!["Use Super+Shift+S and Print Screen for this?"]);
    assert_eq!(l.offer.unwrap().bottom(), l.bar.y - 8);
    assert_eq!(click(&mut t, Item::NotNow), vec![Effect::DismissOffer]);
    assert_eq!(*t.offer(), Offer::None);
    t.relayout((1000, 700), &body, &small);
    assert!(t.layout().rect_of(Item::NotNow).is_none());
    assert!(t.layout().offer.is_none());
}

fn done(text: &str, undo: bool, failed: bool) -> KeysDone {
    KeysDone {
        text: text.into(),
        set: undo,
        undo,
        failed,
    }
}

fn texts(t: &Toolbar) -> Vec<&str> {
    t.layout().labels.iter().map(|l| l.text.as_str()).collect()
}

#[test]
fn set_up_shows_keys_set_with_undo_clear_of_where_set_up_was() {
    let mut t = bar_on((1000, 700), true);
    let set_up = t.layout().rect_of(Item::SetUp).unwrap();
    let box_before = t.layout().offer.unwrap();
    assert_eq!(click(&mut t, Item::SetUp), vec![Effect::InstallKeys]);
    t.keys_done(done("Keys set", true, false));
    t.relayout((1000, 700), &body, &small);
    assert_eq!(texts(&t), vec!["Keys set"]);
    assert_eq!(t.layout().offer, Some(box_before), "nothing moves");
    let undo = t.layout().rect_of(Item::Undo).expect("Undo");
    assert!(undo.right() <= set_up.x, "{undo:?} is under {set_up:?}");
    assert!(t.layout().rect_of(Item::Close).is_none());
    assert_eq!(click(&mut t, Item::Undo), vec![Effect::RemoveKeys]);
    assert_eq!(*t.offer(), Offer::None);
}

#[test]
fn a_line_that_says_keys_set_goes_by_itself_but_not_from_under_the_pointer() {
    let mut t = bar_on((1000, 700), true);
    click(&mut t, Item::SetUp);
    t.keys_done(done("Keys set", true, false));
    t.relayout((1000, 700), &body, &small);
    assert!(t.line_expires());
    let at = center(&t, Item::Undo);
    t.pointer(Some(at));
    assert!(!t.expire_line(), "the pointer is on Undo");
    t.pointer(None);
    assert!(t.expire_line());
    assert_eq!(*t.offer(), Offer::None);
}

#[test]
fn a_taken_key_stays_on_the_line_until_ok() {
    let mut t = bar_on((1000, 700), true);
    click(&mut t, Item::SetUp);
    t.keys_done(done("Shift+Print is taken", false, true));
    t.relayout((1000, 700), &body, &small);
    assert_eq!(texts(&t), vec!["Shift+Print is taken"]);
    assert!(!t.line_expires());
    assert!(!t.expire_line());
    assert!(t.layout().rect_of(Item::Undo).is_none());
    assert!(click(&mut t, Item::Close).is_empty());
    assert_eq!(*t.offer(), Offer::None);
}

#[test]
fn the_keys_switch_binds_and_gives_back_and_shows_a_failure_on_itself() {
    let mut t = bar_on((1000, 700), false);
    click(&mut t, Item::Options);
    t.relayout((1000, 700), &body, &small);
    assert_eq!(t.keys_note(), "Super+Shift+S and Print Screen");
    assert_eq!(click(&mut t, Item::KeysSwitch), vec![Effect::InstallKeys]);
    t.keys_done(done("Keys set", true, false));
    t.relayout((1000, 700), &body, &small);
    assert!(t.keys_set);
    assert_eq!(t.layout().offer, None, "the switch is the answer");
    assert_eq!(t.keys_note(), "Super+Shift+S and Print Screen");
    assert_eq!(click(&mut t, Item::KeysSwitch), vec![Effect::RemoveKeys]);
    t.keys_done(done("Could not remove the keys", false, true));
    t.relayout((1000, 700), &body, &small);
    assert_eq!(t.keys_note(), "Could not remove the keys");
    assert_eq!(t.layout().offer, None);
}

#[test]
fn the_switch_answers_the_first_run_question_without_adding_a_line() {
    let mut t = bar_on((1000, 800), true);
    click(&mut t, Item::Options);
    t.relayout((1000, 800), &body, &small);
    click(&mut t, Item::KeysSwitch);
    t.keys_done(done("Keys set", true, false));
    assert_eq!(*t.offer(), Offer::None);
}

#[test]
fn the_offer_keeps_the_surface_size_after_it_is_dismissed() {
    let mut t = bar_on((1000, 700), true);
    let with = t.layout().bounds;
    click(&mut t, Item::NotNow);
    t.relayout((1000, 700), &body, &small);
    assert_eq!(t.layout().bounds, with);
}

#[test]
fn the_first_run_buttons_are_reachable_by_keyboard_after_the_bar() {
    let mut t = bar_on((1000, 700), true);
    t.key(Nav::Focus);
    assert_eq!(t.focus(), Some(Item::Region));
    let order: Vec<Item> = (0..6)
        .map(|_| {
            t.key(Nav::Tab);
            t.focus().unwrap()
        })
        .collect();
    // Region, then Options, then the two first-run buttons (left to right), then around again.
    assert_eq!(
        order,
        vec![
            Item::Options,
            Item::NotNow,
            Item::SetUp,
            Item::Screen,
            Item::Window,
            Item::Region
        ]
    );
}

#[test]
fn the_mode_follows_the_selection() {
    let mut t = bar_on((1000, 700), false);
    assert!(t.set_mode(Mode::Window));
    assert!(!t.set_mode(Mode::Window));
    t.key(Nav::Focus);
    assert_eq!(t.focus(), Some(Item::Window));
}

#[test]
fn the_hint_sits_under_its_button_and_stays_on_the_screen() {
    let t = bar_on((1000, 700), false);
    let m = *t.metrics();
    // 14 characters at 8 = 112, plus 24 of padding = 136, centered under Screen (292 + 50 - 68 = 274).
    let r =
        crate::overlay::bar_layout::tooltip_rect(t.layout(), Item::Screen, (1000, 700), 112, &m)
            .unwrap();
    assert_eq!(r, IRect::new(274, 656, 136, 28));
    // Wider than the room to the left edge: pushed in.
    let t = bar_on((200, 700), false);
    let r = crate::overlay::bar_layout::tooltip_rect(t.layout(), Item::Screen, (200, 700), 112, &m)
        .unwrap();
    assert!(r.x >= 0);
    assert_eq!(
        crate::overlay::bar_layout::tooltip_rect(t.layout(), Item::Remember, (200, 700), 10, &m),
        None
    );
}

#[test]
fn the_panel_and_the_offer_count_as_the_toolbar_where_no_button_is() {
    let mut t = bar_on((1000, 700), true);
    let offer = t.layout().offer.expect("the offer shows");
    let inside_offer = p(f64::from(offer.x) + 2.0, f64::from(offer.y) + 2.0);
    assert!(t.covers(inside_offer));
    assert_eq!(t.layout().item_at(inside_offer), None);
    let mut t2 = bar_on((1000, 700), false);
    click(&mut t2, Item::Options);
    t2.relayout((1000, 700), &body, &small);
    let panel = t2.layout().panel.expect("the panel shows");
    let inside_panel = p(f64::from(panel.x) + 2.0, f64::from(panel.y) + 2.0);
    assert!(t2.covers(inside_panel));
    assert_eq!(t2.layout().item_at(inside_panel), None);
    t.set_hidden(true);
    assert!(!t.covers(inside_offer));
    let outside = p(5.0, 5.0);
    assert!(!t2.covers(outside));
}

#[test]
fn sizes_round_up_to_a_multiple_of_four() {
    use crate::overlay::bar_layout::up4;
    assert_eq!([0, 1, 4, 5, 13, 16].map(up4), [0, 4, 4, 8, 16, 16]);
}

#[test]
fn the_list_of_keys_opens_over_the_bar_and_escape_closes_it_before_canceling() {
    let mut t = bar_on((1000, 700), false);
    assert!(t.key(Nav::Keys).used);
    t.relayout((1000, 700), &body, &small);
    let l = t.layout();
    let panel = l.panel.expect("the list is shown");
    assert!(panel.y >= 0 && panel.bottom() <= l.bar.y);
    assert!(l.labels.iter().any(|x| x.text == "Keys"));
    assert!(l.labels.iter().any(|x| x.text == "Copy only, save no file"));
    assert!(l.rect_of(Item::ShowPointer).is_none(), "not the options");
    assert!(t.key(Nav::Enter).used, "the selection does not see keys");
    assert!(t.key(Nav::Escape).used);
    t.relayout((1000, 700), &body, &small);
    assert!(t.layout().panel.is_none());
    assert!(!t.key(Nav::Escape).used, "the next one cancels");
}

#[test]
fn the_key_for_the_list_toggles_it_and_the_options_row_opens_it() {
    let mut t = bar_on((1000, 700), false);
    t.key(Nav::Keys);
    t.key(Nav::Keys);
    assert!(!t.panel_open());
    t.key(Nav::Options);
    t.relayout((1000, 700), &body, &small);
    assert!(click(&mut t, Item::Keys).is_empty());
    t.relayout((1000, 700), &body, &small);
    assert!(t.layout().labels.iter().any(|x| x.text == "Keys"));
    t.key(Nav::Options);
    t.relayout((1000, 700), &body, &small);
    assert!(t.layout().panel.is_none(), "O closes the list too");
}

#[test]
fn keys_pressed_over_the_list_of_keys_change_no_setting() {
    for start in [Nav::Down, Nav::Up, Nav::Tab, Nav::BackTab] {
        for press in [Nav::Enter, Nav::Space] {
            let mut t = bar_on((1000, 700), false);
            t.options.save_to = SaveTo::Clipboard;
            t.key(Nav::Keys);
            t.relayout((1000, 700), &body, &small);
            t.key(start);
            assert!(t.key(press).effects.is_empty(), "{start:?} {press:?}");
            assert_eq!(t.options.save_to, SaveTo::Clipboard);
            assert_eq!(t.focus(), None, "nothing in the list takes the focus");
        }
    }
}
