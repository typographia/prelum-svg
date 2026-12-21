//! The whole path, once: source, layout, page, scene, SVG.
//!
//! The scene and SVG specs test their own layer; this test is the seam
//! between them and the engine, which is where a font table or a page
//! dimension can go missing without either layer noticing.

use prelum_box::Node;
use prelum_expand::{FontSource, Interpreter};
use prelum_input::{BytesSource, CatcodeTable};
use prelum_scene::{Font, FontId, Op, Scene};
use prelum_svg::{write, write_embedded, write_embedded_with, write_outlines, Embeddable, Warning};
use prelum_type1::Library;

/// cmr10, read from the reference tree.
struct Cmr10;

impl FontSource for Cmr10 {
    fn read(&mut self, name: &[u8]) -> Option<Vec<u8>> {
        if name != b"cmr10" {
            return None;
        }
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../refs/engines/texlive-source/texk/dvipdfm-x/tests/cmr10.tfm");
        std::fs::read(path).ok()
    }
}

fn run(src: &str) -> Option<Interpreter> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../refs/engines/texlive-source/texk/dvipdfm-x/tests/cmr10.tfm");
    if !path.exists() {
        return None;
    }
    let mut it = Interpreter::plain(CatcodeTable::plain());
    it.set_font_source(Box::new(Cmr10));
    it.push_source(Box::new(BytesSource::new("test", src.as_bytes().to_vec())));
    it.run();
    Some(it)
}

/// The engine's font table as the scene wants it.
fn fonts(it: &Interpreter) -> Vec<Font> {
    let eqtb = it.expander().eqtb();
    (0..eqtb.font_count())
        .map(|i| {
            let font = eqtb.font(u16::try_from(i).unwrap_or(0));
            Font {
                name: font.name.clone(),
                size: font.size,
                shift: 0,
            }
        })
        .collect()
}

#[test]
fn a_plain_tex_document_renders() {
    let Some(it) = run(concat!(
        r"\hsize=100pt \parindent=0pt \vsize=200pt \topskip=10pt \maxdepth=5pt ",
        r"\baselineskip=0pt \lineskip=0pt \lineskiplimit=0pt ",
        r"\font\a=cmr10 \a Hello\par\penalty-10000",
    )) else {
        return;
    };
    assert_eq!(it.pages().len(), 1, "the eject penalty fires one page");

    let fonts = fonts(&it);
    let mut scene = Scene::default();
    for page in it.pages() {
        if let Node::VList(v) = page {
            scene.push_page(v, &fonts);
        }
    }

    let text: String = scene
        .ops()
        .iter()
        .filter_map(|op| match op {
            Op::Text { glyphs, .. } => Some(
                glyphs
                    .iter()
                    .filter_map(|g| char::from_u32(g.code))
                    .collect::<String>(),
            ),
            _ => None,
        })
        .collect();
    assert_eq!(text, "Hello");

    let mut svg = String::new();
    write(&scene, &mut svg).expect("the document writes");
    assert!(svg.contains(">Hello</text>"), "{svg}");
    assert!(svg.contains(r#"font-family="cmr10""#), "{svg}");
    // 10 TeX points are 9.96265 big points, and the SVG's `pt` is the big one.
    assert!(svg.contains(r#"font-size="9.962640""#), "{svg}");
}

#[test]
fn a_ligature_needs_outlines() {
    // "fi" is one glyph of code 12, and code 12 has no character, so text mode
    // refuses it.  The shape is in the font program, so outlines mode draws it.
    let Some(it) = run(concat!(
        r"\hsize=100pt \parindent=0pt \vsize=200pt \topskip=10pt \maxdepth=5pt ",
        r"\baselineskip=0pt \lineskip=0pt \lineskiplimit=0pt ",
        r"\font\a=cmr10 \a fi\par\penalty-10000",
    )) else {
        return;
    };
    let fonts = fonts(&it);
    let mut scene = Scene::default();
    for page in it.pages() {
        if let Node::VList(v) = page {
            scene.push_page(v, &fonts);
        }
    }

    let mut text = String::new();
    assert_eq!(
        write(&scene, &mut text),
        Err(prelum_svg::Error::NoUnicode {
            font: FontId(0),
            code: 12,
        })
    );

    let Some(program) = read("cmr10.pfb") else {
        return;
    };
    let mut library = Library::new();
    library
        .insert(b"cmr10", &program)
        .expect("cmr10.pfb parses");
    let mut svg = String::new();
    write_outlines(&scene, &library, &mut svg).expect("the ligature draws");
    assert!(svg.contains(r##"<path id="g0-12""##), "{svg}");
    assert!(svg.contains(r##"xlink:href="#g0-12""##), "{svg}");

    // With the program, the ligature is a character of its own: `fi` is U+FB01,
    // so text mode writes it and the subset maps it back to the glyph.
    let mut embedded = String::new();
    write_embedded(&scene, &library, &mut embedded).expect("the ligature is a character");
    assert!(embedded.contains("\u{FB01}"), "{embedded}");
    assert!(!embedded.contains("<use "), "the run is text, not outlines");
}

/// The scene of a run document: one page, one font.
fn build(it: &Interpreter) -> Scene {
    let fonts = fonts(it);
    let mut scene = Scene::default();
    for page in it.pages() {
        if let Node::VList(v) = page {
            scene.push_page(v, &fonts);
        }
    }
    scene
}

fn library() -> Option<Library> {
    let program = read("cmr10.pfb")?;
    let mut library = Library::new();
    library
        .insert(b"cmr10", &program)
        .expect("cmr10.pfb parses");
    Some(library)
}

#[test]
fn rule_success_a_text_page_embeds_its_font() {
    // Text mode with the font program is the product target: the page carries
    // the characters and the subset, so it renders in cmr10 anywhere.
    let Some(it) = run(concat!(
        r"\hsize=100pt \parindent=0pt \vsize=200pt \topskip=10pt \maxdepth=5pt ",
        r"\baselineskip=0pt \lineskip=0pt \lineskiplimit=0pt ",
        r"\font\a=cmr10 \a Hello\par\penalty-10000",
    )) else {
        return;
    };
    let scene = build(&it);
    let Some(library) = library() else {
        return;
    };

    let mut svg = String::new();
    let warnings = write_embedded(&scene, &library, &mut svg).expect("the document writes");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(svg.contains(">Hello</text>"), "{svg}");
    assert!(
        svg.contains(r#"@font-face{font-family:"cmr10";src:url(data:font/woff2;base64,"#),
        "{svg}"
    );
    assert!(svg.contains(r#"format("woff2")"#), "{svg}");
    assert!(!svg.contains("<use "), "the run is text, not outlines");
    assert!(
        !svg.contains("<path "),
        "the glyphs are not defined as paths"
    );
}

/// A policy that forbids every font.
struct Restricted;

impl Embeddable for Restricted {
    fn allows(&self, _font: &Font) -> bool {
        false
    }
}

#[test]
fn rule_success_a_restricted_font_is_drawn() {
    // A font marked restricted is never embedded: the run is drawn instead,
    // and the caller is told which font it was.
    let Some(it) = run(concat!(
        r"\hsize=100pt \parindent=0pt \vsize=200pt \topskip=10pt \maxdepth=5pt ",
        r"\baselineskip=0pt \lineskip=0pt \lineskiplimit=0pt ",
        r"\font\a=cmr10 \a Hi\par\penalty-10000",
    )) else {
        return;
    };
    let scene = build(&it);
    let Some(library) = library() else {
        return;
    };

    let mut svg = String::new();
    let warnings =
        write_embedded_with(&scene, &library, &Restricted, &mut svg).expect("the document writes");
    assert_eq!(
        warnings,
        vec![Warning::RestrictedFont {
            font: b"cmr10".to_vec(),
        }]
    );
    assert!(
        !svg.contains("@font-face"),
        "a restricted font is not embedded"
    );
    assert!(!svg.contains("<text "), "the run is drawn, not set");
    assert!(svg.contains(r##"<path id="g0-72""##), "{svg}");
    assert!(svg.contains(r##"xlink:href="#g0-72""##), "{svg}");
}

fn read(name: &str) -> Option<Vec<u8>> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../refs/engines/texlive-source/texk/dvipdfm-x/tests")
        .join(name);
    std::fs::read(path).ok()
}
