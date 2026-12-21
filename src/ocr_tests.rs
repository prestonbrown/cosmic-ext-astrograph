use super::*;
use crate::editor::io::Format;
use crate::editor::marks::{Doc, Pt, RedactStyle, Shape, Style};
use crate::editor::render;
use crate::overlay::text::Text;
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::AtomicBool;

fn white(w: u32, h: u32) -> Picture {
    Picture {
        width: w,
        height: h,
        channels: 3,
        data: vec![255; (w * h * 3) as usize],
        format: Format::Png,
        color_chunks: vec![],
    }
}

fn black_text(doc: &mut Doc, x: f32, y: f32, text: &str, size: f32) {
    let style = Style {
        color: [0, 0, 0],
        text_size: size,
        ..Style::default()
    };
    doc.add(
        Shape::Text {
            at: Pt::new(x, y),
            text: text.into(),
        },
        style,
    );
}

/// A white picture with each line of text in black, `size` pixels tall, one line per row of `line` pixels.
pub(crate) fn lines(w: u32, lines: &[&str], size: f32, line: f32) -> Picture {
    let h = (line * lines.len() as f32 + 40.0) as u32;
    let mut doc = Doc::default();
    for (i, t) in lines.iter().enumerate() {
        black_text(&mut doc, 20.0, 20.0 + line * i as f32, t, size);
    }
    let font = Text::load(None).expect("a font is installed");
    render::export(&white(w, h), &doc, &font)
}

fn never() -> AtomicBool {
    AtomicBool::new(false)
}

fn fake(dir: &Path, name: &str, script: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("astro-ocr-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn reads_the_words_of_a_picture() {
    let pic = lines(
        700,
        &["Invoice 4821 is overdue", "Pay the balance today"],
        32.0,
        60.0,
    );
    let got = recognize(&pic, &never()).expect("tesseract reads it");
    assert_eq!(
        got.lines().filter(|l| !l.is_empty()).collect::<Vec<_>>(),
        ["Invoice 4821 is overdue", "Pay the balance today"]
    );
}

#[test]
fn small_interface_sized_text_is_read() {
    let pic = lines(400, &["Settings saved"], 13.0, 30.0);
    let got = recognize(&pic, &never()).expect("tesseract reads it");
    assert_eq!(got, "Settings saved");
}

#[test]
fn a_redacted_word_is_not_in_the_output() {
    let mut doc = Doc::default();
    black_text(&mut doc, 20.0, 20.0, "Account number", 32.0);
    black_text(&mut doc, 20.0, 90.0, "TOPSECRET", 32.0);
    black_text(&mut doc, 20.0, 160.0, "Thank you", 32.0);
    doc.add(
        Shape::Redact {
            a: Pt::new(10.0, 80.0),
            b: Pt::new(400.0, 140.0),
        },
        Style {
            color: [0, 0, 0],
            redact: RedactStyle::Solid,
            ..Style::default()
        },
    );
    let font = Text::load(None).unwrap();
    // Without the redaction the word is readable, so its absence below is the redaction's doing.
    let mut plain = Doc::default();
    black_text(&mut plain, 20.0, 90.0, "TOPSECRET", 32.0);
    let shown = recognize(&render::export(&white(500, 220), &plain, &font), &never()).unwrap();
    assert_eq!(shown, "TOPSECRET");

    let flat = render::export(&white(500, 220), &doc, &font);
    let got = recognize(&flat, &never()).unwrap();
    assert!(!got.to_uppercase().contains("SECRET"), "got {got:?}");
    assert!(got.contains("Account number"), "got {got:?}");
    assert!(got.contains("Thank you"), "got {got:?}");
}

#[test]
fn an_area_reads_only_what_is_inside_it() {
    let pic = lines(
        700,
        &["Top line here", "Middle line here", "Bottom line here"],
        32.0,
        60.0,
    );
    let area = region(&pic, 0, 60, 700, 60);
    assert_eq!(recognize(&area, &never()).unwrap(), "Middle line here");
}

#[test]
fn the_area_is_limited_to_the_picture() {
    let pic = white(100, 50);
    let r = region(&pic, 90, 40, 500, 500);
    assert_eq!((r.width, r.height), (10, 10));
    assert_eq!(r.data.len(), 10 * 10 * 3);
}

#[test]
fn a_blank_picture_has_no_text() {
    assert_eq!(recognize(&white(300, 100), &never()), Err(Error::NoText));
}

#[test]
fn text_carries_no_page_marks_or_trailing_blank_lines() {
    assert_eq!(clean("Hello\nWorld\n\x0c\n"), "Hello\nWorld");
    assert_eq!(clean("\n\x0c"), "");
    assert_eq!(clean("  \n"), "");
}

#[test]
fn a_missing_tesseract_is_found_missing_by_the_path() {
    let empty = scratch("empty");
    let with = scratch("with");
    let prog = fake(&with, "tesseract", "exit 0");
    assert_eq!(find_in(Some(empty.as_os_str())), None);
    assert_eq!(find_in(None), None);
    let both = std::env::join_paths([&empty, &with]).unwrap();
    assert_eq!(find_in(Some(&both)), Some(prog));
    // A file that is not executable does not count.
    let plain = scratch("plain");
    std::fs::write(plain.join("tesseract"), "x").unwrap();
    assert_eq!(find_in(Some(plain.as_os_str())), None);
}

#[test]
fn without_tesseract_the_error_names_the_package() {
    let empty = scratch("none");
    let got = recognize_on(Some(empty.as_os_str()), &white(10, 10), &never());
    assert_eq!(got, Err(Error::Missing));
    let words = Error::Missing.to_string();
    assert!(words.contains("tesseract-ocr"), "{words}");
}

#[test]
fn a_failing_tesseract_is_an_error_not_empty_text() {
    let d = scratch("fail");
    let p = fake(&d, "tesseract", "cat >/dev/null; echo oops >&2; exit 3");
    let got = recognize_with(&p, &white(10, 10), &never());
    assert!(matches!(got, Err(Error::Failed(_))), "{got:?}");
}

#[test]
fn a_canceled_read_stops_the_program_quickly() {
    let d = scratch("cancel");
    let pid = d.join("pid");
    let p = fake(
        &d,
        "tesseract",
        &format!("echo $$ > {}\ncat >/dev/null\nsleep 30", pid.display()),
    );
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let t = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        flag.store(true, std::sync::atomic::Ordering::SeqCst);
    });
    let start = std::time::Instant::now();
    let got = recognize_with(&p, &white(10, 10), &cancel);
    t.join().unwrap();
    assert_eq!(got, Err(Error::Canceled));
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
    let pid: i32 = std::fs::read_to_string(&pid)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(
        unsafe { libc::kill(pid, 0) } != 0,
        "the program is still running"
    );
}

#[test]
fn a_big_picture_is_sent_whole_to_the_program() {
    // The program echoes the size of what it was sent: a pipe that fills must not stall either side.
    let d = scratch("big");
    let p = fake(&d, "tesseract", "wc -c");
    let mut pic = white(3000, 3000);
    for (i, b) in pic.data.iter_mut().enumerate() {
        *b = (i * 7 % 251) as u8;
    }
    let got = recognize_with(&p, &pic, &never()).unwrap();
    assert!(got.trim().parse::<u64>().unwrap() > 1_000_000, "{got}");
}

#[test]
fn missing_language_data_names_its_package() {
    let d = scratch("lang");
    let p = fake(
        &d,
        "tesseract",
        "cat >/dev/null; echo 'Error opening data file /x/eng.traineddata' >&2; exit 1",
    );
    let got = recognize_with(&p, &white(10, 10), &never());
    assert_eq!(got, Err(Error::MissingLanguage));
    assert!(got.unwrap_err().to_string().contains("tesseract-ocr-eng"));
}

#[test]
fn a_read_that_runs_past_its_limit_is_stopped_and_reported() {
    let d = scratch("limit");
    let pid = d.join("pid");
    let p = fake(
        &d,
        "tesseract",
        &format!("echo $$ > {}\ncat >/dev/null\nexec sleep 30", pid.display()),
    );
    let start = std::time::Instant::now();
    let got = recognize_within(
        &p,
        &white(10, 10),
        &never(),
        std::time::Duration::from_millis(400),
    );
    assert!(
        matches!(got, Err(Error::Failed(ref m)) if m == "took too long"),
        "{got:?}"
    );
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
    let pid: i32 = std::fs::read_to_string(&pid)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(
        unsafe { libc::kill(pid, 0) } != 0,
        "the program is still running"
    );
}

/// Run as a child of `the_program_dies_with_the_process_that_started_it`: starts a slow read and waits for it.
#[test]
fn helper_for_the_parent_death_test() {
    let Some(dir) = std::env::var_os("OCR_PDEATH_HELPER") else {
        return;
    };
    let p = PathBuf::from(dir).join("tesseract");
    let _ = recognize_with(&p, &white(10, 10), &never());
}

#[test]
fn the_program_dies_with_the_process_that_started_it() {
    let d = scratch("pdeath");
    let pid = d.join("pid");
    fake(
        &d,
        "tesseract",
        &format!("echo $$ > {}\ncat >/dev/null\nexec sleep 60", pid.display()),
    );
    let mut helper = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "ocr::tests::helper_for_the_parent_death_test",
            "--nocapture",
        ])
        .env("OCR_PDEATH_HELPER", &d)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !pid.exists() || std::fs::read_to_string(&pid).unwrap().trim().is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "the read never started"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let child: i32 = std::fs::read_to_string(&pid)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(
        unsafe { libc::kill(child, 0) } == 0,
        "the program runs while its parent lives"
    );
    helper.kill().unwrap();
    helper.wait().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while unsafe { libc::kill(child, 0) } == 0 {
        if std::time::Instant::now() > deadline {
            unsafe { libc::kill(child, libc::SIGKILL) };
            panic!("the program outlived the process that started it");
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}
