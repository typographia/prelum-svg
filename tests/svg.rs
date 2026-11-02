//! The SVG writer: a scene in, bytes out.

use prelum_box::print_scaled;
use prelum_scene::{Font, FontId, Op, PlacedGlyph, Scene, SourceSpan};
use prelum_svg::{char_for, write, Error};

/// One point, in scaled points.
const PT: i32 = 65_536;

fn font(name: &[u8], size: i32) -> Font {
    Font {
        name: name.to_vec().into_boxed_slice(),
        size,
    }
}

/// A one-page scene with the given ops.
fn scene(fonts: Vec<Font>, ops: Vec<Op>, width: i32, height: i32) -> Scene {
    let mut scene = Scene::default();
    for font in fonts {
        scene.add_font(font);
    }
    for op in ops {
        scene.push(op);
    }
    scene.push(Op::PageBreak {
        width,
        height,
        span: SourceSpan::SYNTHETIC,
    });
    scene
}

/// A text op in font zero.
fn text(x: i32, y: i32, codes: &[u32], advance: i32) -> Op {
    Op::Text {
        x,
        y,
        font: FontId(0),
        width: advance * i32::try_from(codes.len()).unwrap_or(0),
        glyphs: codes
            .iter()
            .map(|&code| PlacedGlyph { code, advance })
            .collect(),
        span: SourceSpan::SYNTHETIC,
    }
}

fn render(scene: &Scene) -> String {
    let mut out = String::new();
    write(scene, &mut out).expect("the scene writes");
    out
}

#[test]
fn rule_success_the_writer_does_not_measure() {
    // The same scene writes the same bytes, and a scene with no fonts at all
    // still writes: nothing in the writer reaches for a font table.
    let s = scene(vec![], vec![text(0, 0, &[u32::from(b'a')], 10)], PT, PT);
    assert_eq!(render(&s), render(&s));
    assert!(render(&s).contains(">a</text>"));
}

#[test]
fn rule_success_a_rule_is_a_filled_rect() {
    let s = scene(
        vec![],
        vec![Op::Rect {
            x: 0,
            y: PT,
            width: 10 * PT,
            height: PT / 2,
            span: SourceSpan::SYNTHETIC,
        }],
        10 * PT,
        2 * PT,
    );
    let rect = r##"  <rect x="0.0" y="1.0" width="10.0" height="0.5" fill="#000000"/>"##;
    assert!(render(&s).contains(rect));
}

#[test]
fn rule_success_a_text_run_is_one_text_element() {
    let s = scene(
        vec![font(b"cmr10", 10 * PT)],
        vec![text(
            PT,
            2 * PT,
            &[u32::from(b'H'), u32::from(b'i')],
            5 * PT,
        )],
        PT,
        3 * PT,
    );
    let svg = render(&s);
    assert_eq!(svg.matches("<text ").count(), 1);
    assert!(svg.contains(">Hi</text>"));
    assert!(svg.contains(r#"font-family="cmr10""#));
    assert!(svg.contains(r#"font-size="10.0""#));
    assert!(svg.contains(r#"x="1.0" y="2.0""#));
}

#[test]
fn rule_success_the_numbers_are_scaled_points() {
    // The same numbers the transcript prints, including the rounding of the
    // fifth decimal place and the sign.
    assert_eq!(print_scaled(0), "0.0");
    assert_eq!(print_scaled(1), "0.00002");
    assert_eq!(print_scaled(PT / 2), "0.5");
    assert_eq!(print_scaled(-PT / 2), "-0.5");
    assert_eq!(print_scaled(10 * PT), "10.0");
}

#[test]
fn rule_success_a_page_break_ends_a_page() {
    let mut s = Scene::default();
    s.push(text(0, 0, &[u32::from(b'a')], 10));
    s.push(Op::PageBreak {
        width: PT,
        height: PT,
        span: SourceSpan::SYNTHETIC,
    });
    s.push(text(0, 0, &[u32::from(b'b')], 10));
    s.push(Op::PageBreak {
        width: PT,
        height: PT,
        span: SourceSpan::SYNTHETIC,
    });
    let svg = render(&s);
    assert_eq!(svg.matches("<svg ").count(), 2);
    assert_eq!(svg.matches("</svg>").count(), 2);
    assert!(svg.contains(r#"viewBox="0 0 1.0 1.0""#));
}

#[test]
fn rule_success_an_unterminated_scene_is_an_error() {
    let mut s = Scene::default();
    s.push(text(0, 0, &[u32::from(b'a')], 10));
    let mut out = String::new();
    assert_eq!(write(&s, &mut out), Err(Error::UnterminatedPage));
}

#[test]
fn rule_success_a_glyph_needs_a_character() {
    // 0x0C is the fi ligature in TeX text encoding: no character, so the
    // writer refuses rather than printing a form feed.
    assert_eq!(char_for(0x0C), None);
    assert_eq!(char_for(u32::from(b'A')), Some('A'));
    let s = scene(vec![], vec![text(0, 0, &[0x0C], 10)], PT, PT);
    let mut out = String::new();
    assert_eq!(
        write(&s, &mut out),
        Err(Error::NoUnicode {
            font: FontId(0),
            code: 0x0C,
        })
    );
}
