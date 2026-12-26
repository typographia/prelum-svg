//! A document set from an OpenType font under `xetex`, and the same
//! machinery under `pdftex`.
//!
//! This is phase 1's exit check (docs/12 8): the glyph a character produces has
//! the id and advance the font gives it, the scene and the SVG carry that id,
//! and a `pdftex` document is still set from its TFM, byte for byte
//! where it was before.

use std::path::Path as FsPath;

use prelum_box::Node;
use prelum_expand::{DiagnosticKind, FontSource, Interpreter};
use prelum_input::{BytesSource, CatcodeTable, Personality};
use prelum_scene::{CodeSpace, Font, Op, Scene};
use prelum_svg::Glyphs;
use prelum_type1::Path;

const FONT: &str = "lmmono12-regular.otf";
/// XeTeX keeps the whole packed `[file]` name; the file is resolved from the
/// part inside the brackets (xetex.web:16805).
const FONT_NAME: &str = "[lmmono12-regular.otf]";
const GID_A: u16 = 27;
/// The font's GPOS `size` feature is 120 decipoints, so XeTeX sets it at
/// 12.045pt (12 × 72.27/72) when the document gives no `at`.
const DESIGN_SIZE: i32 = 789_381;
/// 515 font units at 1000 per em, 12.045pt.
const ADVANCE_A: i32 = 406_531;
/// 625 font units at 1000 per em, 12.045pt.
const HEIGHT_A: i32 = 493_363;

fn refs(name: &str) -> Option<Vec<u8>> {
    let path = FsPath::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../../refs/engines/texlive-source/texk/dvisvgm/dvisvgm-src/tests/data/{name}"
    ));
    std::fs::read(path).ok()
}

/// Serves the OpenType font for the name in brackets and for its inner name,
/// which is what the two personalities ask for.
struct Fonts;

impl FontSource for Fonts {
    fn read(&mut self, name: &[u8]) -> Option<Vec<u8>> {
        if name == FONT.as_bytes() {
            return refs(FONT);
        }
        if name == b"cmr10" {
            return std::fs::read(
                FsPath::new(env!("CARGO_MANIFEST_DIR")).join(
                    "../../../refs/engines/texlive-source/texk/dvipdfm-x/tests/cmr10.tfm",
                ),
            )
            .ok();
        }
        None
    }
}

fn run(personality: Personality, src: &str) -> Option<Interpreter> {
    refs(FONT)?;
    let mut it = Interpreter::plain_with_personality(personality, CatcodeTable::plain());
    it.set_font_source(Box::new(Fonts));
    it.push_source(Box::new(BytesSource::new("test", src.as_bytes().to_vec())));
    it.run();
    Some(it)
}

/// The engine's font table and each font's code space, as the scene wants it.
fn fonts(it: &Interpreter) -> (Vec<Font>, Vec<CodeSpace>) {
    let eqtb = it.expander().eqtb();
    let mut fonts = Vec::new();
    let mut spaces = Vec::new();
    for i in 0..eqtb.font_count() {
        let font = eqtb.font(u16::try_from(i).unwrap_or(0));
        fonts.push(Font {
            name: font.name.clone(),
            size: font.size,
            shift: 0,
        });
        spaces.push(match font.metrics.as_ref().and_then(|m| m.open_type()) {
            Some(_) => CodeSpace::GlyphId,
            None => CodeSpace::Tex,
        });
    }
    (fonts, spaces)
}

fn scene(it: &Interpreter) -> (Scene, Vec<CodeSpace>) {
    let (fonts, spaces) = fonts(it);
    let mut scene = Scene::default();
    for page in it.pages() {
        if let Node::VList(list) = page {
            scene.push_page_on_coded(list, &fonts, &spaces, prelum_scene::Paper::tight(list));
        }
    }
    (scene, spaces)
}

/// The one glyph of box 0.
fn glyph(it: &Interpreter) -> Node {
    let node = it
        .expander()
        .eqtb()
        .box_register(0)
        .expect("box 0 is set");
    match node {
        Node::HList(h) => h.list.first().cloned().expect("the box has one glyph"),
        other => panic!("box 0 should be an hbox, got {other:?}"),
    }
}

#[test]
fn xetex_sets_a_glyph_id_from_the_font() {
    let Some(it) = run(
        Personality::XeTeX,
        concat!(
            r#"\hsize=100pt \parindent=0pt \vsize=200pt \topskip=10pt \maxdepth=5pt "#,
            r#"\font\x="[lmmono12-regular.otf]" \setbox0=\hbox{\x A}"#,
        ),
    ) else {
        eprintln!("skipping: refs/ is not checked out");
        return;
    };
    assert!(it.diagnostics().is_empty(), "{:?}", it.diagnostics());
    let font = it.expander().eqtb().font(1);
    assert_eq!(
        &*font.name,
        FONT_NAME.as_bytes(),
        "the packed name keeps the brackets"
    );
    assert_eq!(font.size, DESIGN_SIZE);
    match glyph(&it) {
        Node::Word(w) => {
            assert_eq!(w.chars, vec![u32::from('A')]);
            assert_eq!(w.glyphs.len(), 1);
            assert_eq!(w.glyphs[0].glyph, GID_A, "the cmap's glyph id, not a byte");
            assert_eq!(w.glyphs[0].advance, ADVANCE_A);
            assert_eq!(w.dims.width, ADVANCE_A);
            assert_eq!(w.dims.height, HEIGHT_A);
            assert_eq!(w.dims.depth, 0);
        }
        other => panic!("expected a native word, got {other:?}"),
    }
}

#[test]
fn the_scene_carries_the_glyph_id_and_the_svg_draws_it() {
    let Some(it) = run(
        Personality::XeTeX,
        concat!(
            r#"\hsize=100pt \parindent=0pt \vsize=200pt \topskip=10pt \maxdepth=5pt "#,
            r#"\font\x="[lmmono12-regular.otf]" \x A\par\penalty-10000"#,
        ),
    ) else {
        eprintln!("skipping: refs/ is not checked out");
        return;
    };
    assert!(it.diagnostics().is_empty(), "{:?}", it.diagnostics());
    let (scene, _) = scene(&it);
    let found: Vec<(u32, i32, CodeSpace)> = scene
        .ops()
        .iter()
        .filter_map(|op| match op {
            Op::Text { font, glyphs, .. } => {
                let space = scene.code_space(*font);
                glyphs
                    .first()
                    .map(|glyph| (glyph.code, glyph.advance, space))
            }
            _ => None,
        })
        .collect();
    assert!(
        found.iter().any(|&(code, advance, space)| {
            code == u32::from(GID_A) && advance == ADVANCE_A && space == CodeSpace::GlyphId
        }),
        "the scene should carry the glyph id, got {found:?}"
    );

    // The SVG draws the outline of that glyph id.
    let bytes = refs(FONT).expect("the font is there");
    let otf = prelum_font_otf::Font::parse(&bytes).expect("a valid font");
    struct One(prelum_font_otf::Font);
    impl Glyphs for One {
        fn outline(&self, font: &Font, code: u32) -> Option<Path> {
            if font.name.as_ref() != FONT_NAME.as_bytes() {
                return None;
            }
            self.0
                .outline(u16::try_from(code).ok()?, font.size)
                .ok()
                .flatten()
        }
    }
    let mut svg = String::new();
    prelum_svg::write_outlines(&scene, &One(otf), &mut svg).expect("the page draws");
    assert!(
        svg.contains(&format!("id=\"g0-{GID_A}\"")),
        "the glyph id should name its path:\n{svg}"
    );
}

#[test]
fn pdftex_does_not_treat_brackets_as_a_file_name() {
    let Some(it) = run(
        Personality::PdfTeX,
        r#"\font\x="[lmmono12-regular.otf]" \setbox0=\hbox{\x A}"#,
    ) else {
        eprintln!("skipping: refs/ is not checked out");
        return;
    };
    // The quotes and brackets are part of the name under `pdftex`, so the
    // host looks for a metric file by that name and finds none: the syntax
    // is not a native font there, which is what it did before `xetex`.
    assert!(matches!(
        it.diagnostics().first().map(|d| &d.kind),
        Some(DiagnosticKind::FontNotLoadable { found: false, .. })
    ));
    assert_eq!(it.expander().eqtb().font_count(), 1, "no font was added");
}

#[test]
fn a_pdftex_tfm_document_is_unchanged() {
    let Some(it) = run(
        Personality::PdfTeX,
        concat!(
            r#"\hsize=100pt \parindent=0pt \vsize=200pt \topskip=10pt \maxdepth=5pt "#,
            r#"\font\a=cmr10 \a A\par\penalty-10000"#,
        ),
    ) else {
        eprintln!("skipping: refs/ is not checked out");
        return;
    };
    assert!(it.diagnostics().is_empty(), "{:?}", it.diagnostics());
    let (scene, _) = scene(&it);
    let space = scene
        .fonts()
        .iter()
        .enumerate()
        .find(|(_, font)| font.name.as_ref() == b"cmr10")
        .map(|(i, _)| scene.code_space(prelum_scene::FontId(i as u16)))
        .expect("cmr10 is in the scene");
    assert_eq!(space, CodeSpace::Tex, "a TFM code is not a glyph id");
    // Text mode still writes the character, which is what the pdftex path did
    // before the OpenType path existed.
    let mut svg = String::new();
    prelum_svg::write(&scene, &mut svg).expect("the page writes");
    assert!(svg.contains(">A</text>"), "the character is written:\n{svg}");
}

/// Lin Libertine, from tectonic's test assets: its GSUB ligature table names
/// `f_i`, so a shaped `fi` is one glyph and the text mode still has two
/// characters to write.
const LIBERTINE: &str = "LinLibertine_R_G.ttf";

fn libertine() -> Option<Vec<u8>> {
    let path = FsPath::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../refs/engines/tectonic/tests/assets")
        .join(LIBERTINE);
    std::fs::read(path).ok()
}

struct Libertine;

impl FontSource for Libertine {
    fn read(&mut self, name: &[u8]) -> Option<Vec<u8>> {
        if name == LIBERTINE.as_bytes() {
            libertine()
        } else {
            None
        }
    }
}

#[test]
fn text_mode_writes_the_shaped_string() {
    let Some(bytes) = libertine() else {
        eprintln!("skipping: refs/ is not checked out");
        return;
    };
    let mut it = Interpreter::plain_with_personality(Personality::XeTeX, CatcodeTable::plain());
    it.set_font_source(Box::new(Libertine));
    // `_` is a letter so that the file name survives the `\font` scan.
    let src = concat!(
        r#"\hsize=100pt \parindent=0pt \vsize=200pt \topskip=10pt \maxdepth=5pt "#,
        "\\catcode95=11 ",
        r#"\font\x="[LinLibertine_R_G.ttf]" \x fi\par\penalty-10000"#,
    );
    it.push_source(Box::new(BytesSource::new("test", src.as_bytes().to_vec())));
    it.run();
    assert!(it.diagnostics().is_empty(), "{:?}", it.diagnostics());
    let (scene, _) = scene(&it);
    let (text, glyphs) = scene
        .ops()
        .iter()
        .find_map(|op| match op {
            Op::Text { text, glyphs, .. } => Some((text.clone(), glyphs.clone())),
            _ => None,
        })
        .expect("one text run");
    assert_eq!(
        text.as_deref(),
        Some(&[u32::from('f'), u32::from('i')][..]),
        "the characters as written travel with the run"
    );
    let font = prelum_font_otf::Font::parse(&bytes).expect("a valid font");
    let ligature = font.glyph_id(b"f_i").expect("post names f_i");
    assert_eq!(glyphs.len(), 1, "the ligature is one glyph");
    assert_eq!(glyphs[0].code, u32::from(ligature));

    let mut svg = String::new();
    prelum_svg::write(&scene, &mut svg).expect("the page writes");
    assert!(
        svg.contains(">fi</text>"),
        "text mode writes the string the author set:\n{svg}"
    );
}
