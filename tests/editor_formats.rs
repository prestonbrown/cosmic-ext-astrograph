//! Files the editor cannot write back faithfully are left alone, and what it writes keeps its colors and orientation.

mod editor_common;

use std::fs;

use cosmic_ext_astrograph::editor::io::{self, Format};
use editor_common::*;

/// An animated PNG: the first frame is the IDAT picture, the second lives in an fdAT chunk.
#[test]
fn an_animated_png_is_not_replaced_by_its_first_frame() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("a.png");
    let mut out = Vec::new();
    {
        let mut e = png::Encoder::new(&mut out, 8, 8);
        e.set_color(png::ColorType::Rgb);
        e.set_animated(2, 0).unwrap();
        let mut w = e.write_header().unwrap();
        w.write_image_data(&[10; 192]).unwrap();
        w.write_image_data(&[240; 192]).unwrap();
        w.finish().unwrap();
    }
    fs::write(&path, out).unwrap();
    let mut s = open(&path);
    redact_all(&mut s);
    let before = fs::read(&path).unwrap();
    let saved = s.save(None).unwrap();
    assert_ne!(saved, path, "the result goes to a new name");
    assert_eq!(
        fs::read(&path).unwrap(),
        before,
        "the animation is untouched"
    );
}

#[test]
fn a_sixteen_bit_png_keeps_its_depth_or_is_left_alone() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("a.png");
    let mut out = Vec::new();
    {
        let mut e = png::Encoder::new(&mut out, 40, 20);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Sixteen);
        let mut w = e.write_header().unwrap();
        w.write_image_data(&[0x12; 40 * 20 * 6]).unwrap();
        w.finish().unwrap();
    }
    fs::write(&path, out).unwrap();
    let mut s = open(&path);
    redact_all(&mut s);
    let before = fs::read(&path).unwrap();
    let saved = s.save(None).unwrap();
    assert_ne!(saved, path, "the result goes to a new name");
    assert_eq!(
        fs::read(&path).unwrap(),
        before,
        "the 16-bit original is untouched"
    );
}

/// A gray PNG's profile describes gray; the editor writes RGB.
#[test]
fn a_gray_profile_is_not_copied_into_an_rgb_png() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("a.png");
    let mut icc = vec![0u8; 132];
    icc[16..20].copy_from_slice(b"GRAY");
    let mut out = Vec::new();
    {
        let mut info = png::Info::with_size(40, 20);
        info.color_type = png::ColorType::Grayscale;
        info.icc_profile = Some(icc.into());
        let e = png::Encoder::with_info(&mut out, info).unwrap();
        let mut w = e.write_header().unwrap();
        w.write_image_data(&[90; 800]).unwrap();
        w.finish().unwrap();
    }
    fs::write(&path, out).unwrap();
    let mut s = open(&path);
    redact_all(&mut s);
    s.save(None).unwrap();
    let now = fs::read(&path).unwrap();
    let rgb = now[25] == 2;
    assert!(!(rgb && now.windows(4).any(|w| w == b"iCCP")));
}

/// The EXIF orientation (6: turn right) must be applied, or kept.
#[test]
fn a_turned_jpeg_stays_upright_after_saving() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("a.jpg");
    let plain = io::encode(&picture(40, 20, [90; 3], Format::Jpeg)).unwrap();
    let mut exif =
        b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0".to_vec();
    let mut jpg = plain[..2].to_vec();
    jpg.extend_from_slice(&[0xff, 0xe1]);
    jpg.extend_from_slice(&((exif.len() + 2) as u16).to_be_bytes());
    jpg.append(&mut exif);
    jpg.extend_from_slice(&plain[2..]);
    fs::write(&path, jpg).unwrap();
    let mut s = open(&path);
    redact_all(&mut s);
    s.save(None).unwrap();
    let now = fs::read(&path).unwrap();
    let back = io::open(&path).unwrap();
    assert!(
        (back.width, back.height) == (20, 40) || now.windows(4).any(|w| w == b"Exif"),
        "the picture is {}x{} with no orientation: it now shows sideways",
        back.width,
        back.height
    );
}

#[test]
fn a_jpeg_keeps_its_color_profile_through_a_save() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("a.jpg");
    let mut pic = picture(40, 20, [120; 3], Format::Jpeg);
    pic.color_chunks = (0..300u32).map(|i| (i % 251) as u8).collect();
    let profile = pic.color_chunks.clone();
    fs::write(&path, io::encode(&pic).unwrap()).unwrap();
    assert_eq!(io::open(&path).unwrap().color_chunks, profile);
    let mut s = open(&path);
    redact_all(&mut s);
    s.save(None).unwrap();
    assert_eq!(io::open(&path).unwrap().color_chunks, profile);
}

#[test]
fn a_profile_does_not_cross_from_jpeg_to_png() {
    let d = tempfile::tempdir().unwrap();
    let mut pic = picture(40, 20, [120; 3], Format::Jpeg);
    pic.color_chunks = vec![1; 300];
    let mut s = session(pic, d.path().join("a.jpg"));
    redact_all(&mut s);
    let to = d.path().join("b.png");
    s.save(Some(to.clone())).unwrap();
    let now = fs::read(&to).unwrap();
    assert!(!now.windows(4).any(|w| w == b"iCCP"));
    assert!(
        !now.windows(16).any(|w| w == [1u8; 16]),
        "profile bytes in a PNG"
    );
    assert!(io::open(&to).is_ok(), "the PNG still opens");
}
