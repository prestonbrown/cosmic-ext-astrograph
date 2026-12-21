use super::*;
use crate::notify::fake::Fake;
use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::AtomicU32;
use std::thread::JoinHandle;

fn path(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("settings.ron")
}

fn answered(dir: &tempfile::TempDir) -> bool {
    Settings::load(&path(dir)).settings.keys_offer_answered
}

/// Counts what the offer did.
#[derive(Default)]
struct Calls {
    installed: AtomicU32,
    opened: AtomicU32,
}

fn count(c: &AtomicU32) -> u32 {
    c.load(Ordering::SeqCst)
}

/// Runs `offer_once` against the fake daemon on a thread.
fn run(offer: &Arc<Offer>, dir: &tempfile::TempDir, calls: &Arc<Calls>) -> JoinHandle<bool> {
    let (offer, path, calls) = (offer.clone(), path(dir), calls.clone());
    std::thread::spawn(move || {
        offer
            .offer_once(
                &path,
                &|| false,
                || {
                    calls.installed.fetch_add(1, Ordering::SeqCst);
                    vec!["Done.".into()]
                },
                || {
                    calls.opened.fetch_add(1, Ordering::SeqCst);
                },
            )
            .unwrap()
    })
}

fn offer_on(fake: &Fake, card_file: Option<PathBuf>) -> Arc<Offer> {
    Arc::new(Offer::new(Address::Peer(fake.address.clone()), card_file))
}

#[test]
fn the_card_leads_with_default_so_a_click_on_its_body_does_not_answer() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::start(dir.path());
    let offer = offer_on(&fake, None);
    let job = run(&offer, &dir, &Arc::default());
    let posted = fake.next_posted();
    assert_eq!(posted.app, "Astrograph");
    assert_eq!(
        posted.actions,
        ["default", "", "set-up", "Set up", "not-now", "Not now"]
    );
    assert_eq!(posted.expire, -1, "the server's default timeout");
    fake.action(posted.id, "not-now");
    assert!(job.join().unwrap());
}

#[test]
fn clicking_the_card_opens_a_selection_and_installs_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::start(dir.path());
    let (offer, calls) = (offer_on(&fake, None), Arc::new(Calls::default()));
    let job = run(&offer, &dir, &calls);
    let id = fake.next_posted().id;
    fake.action(id, "default");
    assert!(job.join().unwrap());
    assert_eq!((count(&calls.installed), count(&calls.opened)), (0, 1));
    assert!(!answered(&dir), "the line in the selection still asks");
}

#[test]
fn the_set_up_action_installs_and_answers() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::start(dir.path());
    let (offer, calls) = (offer_on(&fake, None), Arc::new(Calls::default()));
    let job = run(&offer, &dir, &calls);
    let id = fake.next_posted().id;
    fake.action(id, "set-up");
    job.join().unwrap();
    assert_eq!((count(&calls.installed), count(&calls.opened)), (1, 0));
    assert!(answered(&dir));
    let result = fake.next_posted();
    assert_eq!(
        (result.summary.as_str(), result.body.as_str()),
        ("Astrograph keys", "Done.")
    );
    assert!(result.actions.is_empty());
}

#[test]
fn the_not_now_action_answers_without_installing() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::start(dir.path());
    let (offer, calls) = (offer_on(&fake, None), Arc::new(Calls::default()));
    let job = run(&offer, &dir, &calls);
    let id = fake.next_posted().id;
    fake.action(id, "not-now");
    job.join().unwrap();
    assert_eq!(count(&calls.installed), 0);
    assert!(answered(&dir));
}

#[test]
fn only_a_dismissal_by_the_user_counts_as_not_now() {
    for (reason, is_answered) in [(2, true), (1, false), (3, false), (4, false)] {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::start(dir.path());
        let (offer, calls) = (offer_on(&fake, None), Arc::new(Calls::default()));
        let job = run(&offer, &dir, &calls);
        let id = fake.next_posted().id;
        fake.closed_signal(id, reason);
        job.join().unwrap();
        assert_eq!(answered(&dir), is_answered, "reason {reason}");
        assert_eq!(
            count(&calls.installed) + count(&calls.opened),
            0,
            "reason {reason}"
        );
    }
}

#[test]
fn a_signal_for_another_card_is_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::start(dir.path());
    let (offer, calls) = (offer_on(&fake, None), Arc::new(Calls::default()));
    let job = run(&offer, &dir, &calls);
    let id = fake.next_posted().id;
    fake.action(id + 100, "set-up");
    fake.closed_signal(id + 100, 2);
    fake.action(id, "not-now");
    job.join().unwrap();
    assert_eq!(count(&calls.installed), 0);
    assert!(answered(&dir));
}

#[test]
fn a_later_run_replaces_the_card_the_earlier_one_left() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::start(dir.path());
    let card_file = dir.path().join("card");
    let first = offer_on(&fake, Some(card_file.clone()));
    let job = run(&first, &dir, &Arc::default());
    let id = fake.next_posted().id;
    fake.closed_signal(id, 4);
    job.join().unwrap();
    assert_eq!(std::fs::read_to_string(&card_file).unwrap(), id.to_string());

    let second = offer_on(&fake, Some(card_file));
    let job = run(&second, &dir, &Arc::default());
    let posted = fake.next_posted();
    assert_eq!((posted.replaces, posted.id), (id, id));
    fake.action(posted.id, "not-now");
    job.join().unwrap();
}

#[test]
fn an_answer_in_the_selection_closes_the_card_and_the_card_then_does_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::start(dir.path());
    let (offer, calls) = (offer_on(&fake, None), Arc::new(Calls::default()));
    let job = run(&offer, &dir, &calls);
    let id = fake.next_posted().id;
    // The client learns the id from the reply; the answer must come after that.
    while offer.pending.lock().unwrap().is_none() {
        std::thread::sleep(Duration::from_millis(5));
    }
    offer.answered_in_selection(&path(&dir));
    assert_eq!(
        fake.closed.recv_timeout(Duration::from_secs(5)).unwrap(),
        id
    );
    // A daemon that honors the call reports the close; even a late click on the card finds the offer answered.
    fake.action(id, "set-up");
    job.join().unwrap();
    assert_eq!(count(&calls.installed), 0, "the keys were not set up twice");
    assert!(answered(&dir));
}

#[test]
fn nothing_is_posted_while_a_selection_shows_the_line_or_after_an_answer() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::start(dir.path());
    let offer = offer_on(&fake, None);
    offer.line_shown(true);
    assert!(!run(&offer, &dir, &Arc::default()).join().unwrap());
    offer.line_shown(false);
    mark_answered(&path(&dir));
    assert!(!run(&offer, &dir, &Arc::default()).join().unwrap());
    assert!(fake.posted.try_recv().is_err());
}

#[test]
fn closing_a_card_left_by_an_earlier_run_tells_the_daemon_its_id() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::start(dir.path());
    let card_file = dir.path().join("card");
    std::fs::write(&card_file, "41").unwrap();
    let offer = offer_on(&fake, Some(card_file.clone()));
    offer
        .close_card()
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    assert_eq!(
        fake.closed.recv_timeout(Duration::from_secs(5)).unwrap(),
        41
    );
    assert!(!card_file.exists());
}

// The decisions that need no daemon.

#[test]
fn it_is_due_until_answered_or_set_up() {
    let fresh = Settings::default();
    let answered = Settings {
        keys_offer_answered: true,
        ..Settings::default()
    };
    assert!(due(&fresh, false));
    assert!(!due(&answered, false));
    assert!(!due(&fresh, true));
}

#[test]
fn a_daemon_that_is_not_up_yet_leaves_the_offer_due() {
    let dir = tempfile::tempdir().unwrap();
    let offer = Offer::new(
        Address::Peer("unix:path=/nonexistent/astrograph-bus".into()),
        None,
    );
    let got = offer.offer_once(&path(&dir), &|| false, Vec::new, || {});
    assert!(got.is_err());
    assert!(!answered(&dir));
}

#[test]
fn keys_already_set_up_are_not_offered() {
    let dir = tempfile::tempdir().unwrap();
    let offer = Offer::new(Address::Session, None);
    let asked = Cell::new(false);
    let got = offer.offer_with(
        &path(&dir),
        &|| true,
        || {
            asked.set(true);
            Ok(Answer::SetUp)
        },
        Vec::new,
        || {},
        |_| {},
    );
    assert_eq!(got, Ok(false));
    assert!(!asked.get());
}
