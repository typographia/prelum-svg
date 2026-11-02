//! The whole path, once: source, layout, page, scene, SVG.
//!
//! The scene and SVG specs test their own layer; this test is the seam
//! between them and the engine, which is where a font table or a page
//! dimension can go missing without either layer noticing.

use prelum_box::Node;
use prelum_expand::{FontSource, Interpreter};
use prelum_input::{BytesSource, CatcodeTable};
use prelum_scene::{Font, Op, Scene};
use prelum_svg::write;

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
    let mut it = Interpreter::new(CatcodeTable::plain());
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
    assert!(svg.contains(r#"font-size="10.0""#), "{svg}");
}
