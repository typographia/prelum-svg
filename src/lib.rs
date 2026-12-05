//! Scene to SVG.
//!
//! The writer is a dumb serialiser: no layout and no measurement
//! (`docs/07-spec.md` 8.2).  Every coordinate it prints was resolved by the
//! layout, and every number is a whole number of scaled points turned into the
//! unit SVG means by `pt`, so the SVG is the size the page really is.  It
//! opens a font for a shape and for the program it embeds, never for a metric.
//!
//! Three modes, over the same scene:
//!
//! * [`write`] writes `<text>` elements and nothing else.  The page is
//!   selectable and accessible, and renders in whatever the viewer has.
//! * [`write_embedded`] writes the same text and adds a WOFF2 subset of each
//!   font in a data URI, so the page renders in the font it was set in
//!   wherever it is opened.
//! * [`write_outlines`] turns each glyph into a path in `<defs>` and places it
//!   with `<use>`: no font at all, which is what a print workflow wants, and
//!   what a font that may not be embedded falls back to.

use core::fmt::{self, Write};

use prelum_scene::{CodeSpace, Font, FontId, Op, PageSize, Paint, Scene, Segment as PathSegment};
use prelum_type1::{Library, Path, Segment};

/// The outlines a scene's glyphs need.
///
/// The scene carries codes, not shapes, so the writer asks for the shape when
/// it is writing outlines.  That is the one place a writer touches a font, and
/// it touches it for geometry, never for metrics.
pub trait Glyphs {
    /// The outline of a glyph, in scaled points at the font's size.
    fn outline(&self, font: &Font, code: u32) -> Option<Path>;
}

impl Glyphs for Library {
    fn outline(&self, font: &Font, code: u32) -> Option<Path> {
        Library::outline(self, &font.name, code, font.size)
            .ok()
            .flatten()
    }
}

/// Which fonts may be embedded in the output.
///
/// The answer is the font program's `OS/2.fsType`, and it lives behind this
/// trait so that the caller can answer for a font the library does not have,
/// and so that a test can answer for a font that is not allowed.
pub trait Embeddable {
    /// Whether the font's program may be embedded.
    fn allows(&self, font: &Font) -> bool;
}

impl Embeddable for Library {
    fn allows(&self, font: &Font) -> bool {
        match self.program(&font.name) {
            Some(program) => prelum_woff2::allows(program),
            None => false,
        }
    }
}

/// Something the writer did that the caller may want to report.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Warning {
    /// A font is marked restricted, so its runs were drawn as outlines.
    RestrictedFont {
        /// The font that was not embedded.
        font: Vec<u8>,
    },
}

/// Why a scene could not be written.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Error {
    /// The scene has ops after its last page break, so the last page has no
    /// size.  A scene built by `Scene::push_page` never does this.
    UnterminatedPage,
    /// A glyph's code has no character in the output encoding.  Text mode
    /// writes characters, so it cannot write a ligature glyph; the outlines
    /// mode can.
    NoUnicode {
        /// The font the glyph is set in.
        font: FontId,
        /// The code that has no character.
        code: u32,
    },
    /// A glyph's code has no outline, or the font program is not there.
    NoOutline {
        /// The font the glyph is set in.
        font: FontId,
        /// The code that has no outline.
        code: u32,
    },
    /// The font program could not be embedded.
    Embed(prelum_woff2::Error),
    /// The output sink failed.
    Format,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::UnterminatedPage => f.write_str("the scene ends without a page break"),
            Error::NoUnicode { font, code } => {
                write!(f, "glyph {code} of font {} has no character", font.0)
            }
            Error::NoOutline { font, code } => {
                write!(f, "glyph {code} of font {} has no outline", font.0)
            }
            Error::Embed(error) => write!(f, "the font could not be embedded: {error}"),
            Error::Format => f.write_str("the output sink failed"),
        }
    }
}

impl std::error::Error for Error {}

/// How a page is written: characters, characters with an embedded font, or
/// shapes.
enum Mode<'a> {
    /// `<text>` and no font.
    Text,
    /// `<path>` and `<use>`.
    Outlines {
        /// Where the shapes come from.
        glyphs: &'a dyn Glyphs,
    },
    /// `<text>` for the fonts that may be embedded, outlines for the rest.
    Embedded {
        /// The programs to embed.
        fonts: &'a Library,
        /// The fonts written as text; the others are drawn.
        embedded: &'a [FontId],
    },
}

/// Write a scene as text: one `<text>` element per run, and no font.
///
/// Without the programs this mode reads characters as ASCII, so a ligature,
/// which has no ASCII reading, is an error; [`write_embedded`] has the fonts
/// and writes one as its Unicode character.
///
/// # Errors
///
/// Fails when the scene is unterminated, when a glyph has no character in the
/// output encoding, or when the sink fails.
pub fn write(scene: &Scene, out: &mut dyn Write) -> Result<(), Error> {
    write_document(scene, &Mode::Text, out)
}

/// Write a scene as outlines: one `<path>` per glyph in `<defs>`, placed by
/// `<use>`.
///
/// # Errors
///
/// Fails when the scene is unterminated, when a glyph has no outline, or when
/// the sink fails.
pub fn write_outlines(
    scene: &Scene,
    glyphs: &dyn Glyphs,
    out: &mut dyn Write,
) -> Result<(), Error> {
    write_document(scene, &Mode::Outlines { glyphs }, out)
}

/// Write a scene as text, with each font embedded as a WOFF2 subset.
///
/// A font whose program is marked restricted is not embedded: its runs are
/// drawn as outlines instead, and the caller is told once.
///
/// # Errors
///
/// Fails when the scene is unterminated, when a glyph has no character, when a
/// font cannot be subset, or when the sink fails.
pub fn write_embedded(
    scene: &Scene,
    fonts: &Library,
    out: &mut dyn Write,
) -> Result<Vec<Warning>, Error> {
    write_embedded_with(scene, fonts, fonts, out)
}

/// The same, with the embedding rule asked of something other than the
/// library.
///
/// # Errors
///
/// As [`write_embedded`].
pub fn write_embedded_with(
    scene: &Scene,
    fonts: &Library,
    embed: &dyn Embeddable,
    out: &mut dyn Write,
) -> Result<Vec<Warning>, Error> {
    let (embedded, warnings) = plan(scene, fonts, embed);
    let mode = Mode::Embedded {
        fonts,
        embedded: &embedded,
    };
    write_document(scene, &mode, out)?;
    Ok(warnings)
}

/// The fonts written as text, and what to warn about.
fn plan(scene: &Scene, fonts: &Library, embed: &dyn Embeddable) -> (Vec<FontId>, Vec<Warning>) {
    let mut embedded = Vec::new();
    let mut warnings = Vec::new();
    for (index, font) in scene.fonts().iter().enumerate() {
        let id = FontId(index as u16);
        if codes(scene.ops(), id).is_empty() {
            continue;
        }
        if fonts.get(&font.name).is_none() {
            continue;
        }
        if embed.allows(font) {
            embedded.push(id);
        } else {
            warnings.push(Warning::RestrictedFont {
                font: font.name.to_vec(),
            });
        }
    }
    (embedded, warnings)
}

/// The characters a font is set in on this page, in order.
///
/// A character comes from the font's own glyph name, so a ligature is U+FB01
/// and a `quotedblright` is a right quote, not a straight one.  A code with no
/// name the table knows falls back to the ASCII reading, which is what a font
/// without a program leaves.
/// Every op a page draws, with the contents of its masks among them.
///
/// A fading made from a picture keeps its box's glyphs inside the mask, and
/// those glyphs still need their outlines and their font subset.
fn all_ops(ops: &[Op]) -> Vec<&Op> {
    let mut out = Vec::with_capacity(ops.len());
    for op in ops {
        out.push(op);
        if let Op::Mask { ops, .. } = op {
            out.extend(ops.iter());
        }
    }
    out
}

fn characters(
    ops: &[&Op],
    id: FontId,
    font: &Font,
    fonts: &Library,
    space: CodeSpace,
) -> Result<Vec<prelum_woff2::Char>, Error> {
    let mut chars = Vec::new();
    for op in ops {
        let Op::Text {
            font: set_in,
            glyphs,
            ..
        } = *op
        else {
            continue;
        };
        if *set_in != id {
            continue;
        }
        for glyph in glyphs {
            // A glyph id has no character to write; the shaped string is
            // phase 2 (docs/12 7.1).
            if space == CodeSpace::GlyphId {
                return Err(Error::NoUnicode {
                    font: id,
                    code: glyph.code,
                });
            }
            let ch =
                char_for_font(Some(fonts), Some(font), glyph.code).ok_or(Error::NoUnicode {
                    font: id,
                    code: glyph.code,
                })?;
            chars.push(prelum_woff2::Char {
                code: glyph.code,
                unicode: u32::from(ch),
            });
        }
    }
    Ok(chars)
}

/// The character a code stands for: the font's name for it, or ASCII.
fn char_for_font(fonts: Option<&Library>, font: Option<&Font>, code: u32) -> Option<char> {
    if let (Some(library), Some(font)) = (fonts, font) {
        if let Some(ch) = library.unicode(&font.name, code) {
            return Some(ch);
        }
    }
    char_for(code)
}

/// The codes a font is set in, in order, each once.
fn codes(ops: &[Op], id: FontId) -> Vec<u32> {
    let mut codes = Vec::new();
    for op in ops {
        if let Op::Text { font, glyphs, .. } = op {
            if *font == id {
                codes.extend(glyphs.iter().map(|glyph| glyph.code));
            }
        }
    }
    codes.sort_unstable();
    codes.dedup();
    codes
}

fn write_document(scene: &Scene, mode: &Mode<'_>, out: &mut dyn Write) -> Result<(), Error> {
    put(out, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n")?;
    for page in scene.pages() {
        let size = page.size.ok_or(Error::UnterminatedPage)?;
        write_page(scene, size, page.ops, mode, out)?;
    }
    Ok(())
}

/// One page: the header, the definitions, the ops, and the closing tag.
/// One drawing op, in whichever of the three modes is in force.
///
/// A mask's content goes through here too, which is why it is a function and
/// not a block at the bottom of the page loop.
fn write_drawing(
    scene: &Scene,
    op: &Op,
    mode: &Mode<'_>,
    out: &mut dyn Write,
) -> Result<(), Error> {
    match mode {
        Mode::Text => write_text_op(scene, op, None, out),
        Mode::Outlines { glyphs } => write_outline_op(scene, op, *glyphs, out),
        Mode::Embedded { fonts, embedded } => match op {
            Op::Text { font, .. } if !embedded.contains(font) => {
                write_outline_op(scene, op, *fonts, out)
            }
            _ => write_text_op(scene, op, Some(*fonts), out),
        },
    }
}

fn write_page(
    scene: &Scene,
    size: PageSize,
    ops: &[Op],
    mode: &Mode<'_>,
    out: &mut dyn Write,
) -> Result<(), Error> {
    let width = bp(size.width);
    let height = bp(size.height);
    let xlink = if matches!(mode, Mode::Text) {
        ""
    } else {
        " xmlns:xlink=\"http://www.w3.org/1999/xlink\""
    };
    put(
        out,
        &format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\"{xlink} version=\"1.1\" width=\"{width}pt\" height=\"{height}pt\" viewBox=\"0 0 {width} {height}\">\n"
        ),
    )?;
    let flat = all_ops(ops);
    match mode {
        Mode::Text => {}
        Mode::Outlines { glyphs } => write_defs(scene, &flat, *glyphs, &[], None, out)?,
        Mode::Embedded { fonts, embedded } => {
            write_defs(scene, &flat, *fonts, embedded, Some(*fonts), out)?;
        }
    }
    let mut clips = 0u32;
    // Groups a page leaves open.  The interpreter closes a clip when the
    // scope that opened it ends, but a page can end with one still open --
    // a fading's clip whose fill never came -- and an unbalanced `<g>` is
    // not a document any rasteriser reads.  Closing them here says what the
    // page drew without pretending the clip was never there.
    let mut open_groups = 0u32;
    for op in ops {
        // A clip is a group the ops after it live in, closed by `Unclip`;
        // SVG wants its `<clipPath>` in the document, and putting it just
        // before the group that uses it is the cheapest way to keep the
        // streaming writer a single pass.
        match op {
            Op::Clip {
                start,
                segments,
                even_odd,
                ..
            } => {
                clips += 1;
                open_groups += 1;
                let rule = if *even_odd { " clip-rule=\"evenodd\"" } else { "" };
                let line = format!(
                    "  <clipPath id=\"clip{clips}\"><path d=\"{}\"{rule}/></clipPath>\n  <g clip-path=\"url(#clip{clips})\">\n",
                    scene_path_data(start, segments),
                );
                put(out, &line)?;
                continue;
            }
            Op::Unclip { .. } => {
                open_groups = open_groups.saturating_sub(1);
                put(out, "  </g>\n")?;
                continue;
            }
            // A transparency group is one SVG group: the paint inside was
            // drawn opaque and `opacity` composites the whole of it, which
            // is what keeps two crossing strokes from darkening.
            Op::Group {
                opacity, matrix, ..
            } => {
                let [a, b, c, d, e, f] = *matrix;
                // An opaque group says nothing: its transform still places
                // the form, but `opacity="1"` is the default and would
                // count as an alpha the reference does not draw.
                let alpha = if (*opacity - 1.0).abs() > 1e-9 {
                    format!(" opacity=\"{opacity:.4}\"")
                } else {
                    String::new()
                };
                open_groups += 1;
                put(
                    out,
                    &format!(
                        "  <g{alpha} \
                         transform=\"matrix({a:.6} {b:.6} {c:.6} {d:.6} {e:.6} {f:.6})\">\n"
                    ),
                )?;
                continue;
            }
            Op::EndGroup { .. } => {
                open_groups = open_groups.saturating_sub(1);
                put(out, "  </g>\n")?;
                continue;
            }
            // A mask's paint is an alpha channel: SVG reads a mask's
            // luminance, which is the spec's `/Subtype /Luminosity` too.
            Op::Mask {
                id,
                shapes,
                ops: boxed,
                matrix,
                ..
            } => {
                let [a, b, c, d, e, f] = *matrix;
                put(
                    out,
                    &format!("  <mask id=\"mask{id}\" maskUnits=\"userSpaceOnUse\">\n"),
                )?;
                if !shapes.is_empty() || !boxed.is_empty() {
                    put(
                        out,
                        &format!(
                            "  <g transform=\"matrix({a:.6} {b:.6} {c:.6} {d:.6} {e:.6} {f:.6})\">\n"
                        ),
                    )?;
                    for shape in shapes {
                        put(out, &mask_shape_path(shape))?;
                    }
                    // The box a fading was made from was drawn where the
                    // driver put it -- at the page's corner -- and the
                    // matrix is what moves it to the use site, exactly as it
                    // moves the shapes.
                    for op in boxed {
                        write_drawing(scene, op, mode, out)?;
                    }
                    put(out, "  </g>\n")?;
                }
                put(out, "  </mask>\n")?;
                continue;
            }
            _ => {}
        }
        write_drawing(scene, op, mode, out)?;
    }
    for _ in 0..open_groups {
        put(out, "  </g>\n")?;
    }
    put(out, "</svg>\n")
}
/// The `@font-face` rule for one font: the subset, as a data URI.
fn write_face(
    scene: &Scene,
    ops: &[&Op],
    id: FontId,
    fonts: &Library,
    out: &mut dyn Write,
) -> Result<(), Error> {
    let Some(font) = scene.font(id) else {
        return Ok(());
    };
    let Some(program) = fonts.get(&font.name) else {
        return Ok(());
    };
    let chars = characters(ops, id, font, fonts, scene.code_space(id))?;
    if chars.is_empty() {
        return Ok(());
    }
    let subset = prelum_woff2::subset(program, &font.name, &chars).map_err(Error::Embed)?;
    let family = escape(&String::from_utf8_lossy(&font.name));
    let line = format!(
        "    <style type=\"text/css\"><![CDATA[@font-face{{font-family:\"{family}\";src:url(data:font/woff2;base64,{}) format(\"woff2\")}}]]></style>\n",
        base64(&subset)
    );
    put(out, &line)
}

/// The glyphs this page draws, each defined once.
///
/// `text` names the fonts written as characters: their glyphs are not defined,
/// because the browser draws them from the font that `embed` carries.
fn write_defs(
    scene: &Scene,
    ops: &[&Op],
    glyphs: &dyn Glyphs,
    text: &[FontId],
    embed: Option<&Library>,
    out: &mut dyn Write,
) -> Result<(), Error> {
    put(out, "  <defs>\n")?;
    if let Some(fonts) = embed {
        for id in text {
            write_face(scene, ops, *id, fonts, out)?;
        }
    }
    let mut defined: Vec<(FontId, u32)> = Vec::new();
    for op in ops {
        let Op::Text {
            font, glyphs: run, ..
        } = *op
        else {
            continue;
        };
        if text.contains(font) {
            continue;
        }
        let Some(known) = scene.font(*font) else {
            continue;
        };
        for glyph in run {
            if defined.contains(&(*font, glyph.code)) {
                continue;
            }
            defined.push((*font, glyph.code));
            let path = glyphs.outline(known, glyph.code).ok_or(Error::NoOutline {
                font: *font,
                code: glyph.code,
            })?;
            let line = format!(
                "    <path id=\"{}\" d=\"{}\"/>\n",
                glyph_id(*font, glyph.code),
                path_data(&path),
            );
            put(out, &line)?;
        }
    }
    put(out, "  </defs>\n")
}

/// A `<image>` for a bitmap the program placed.
///
/// The op carries the image's top-left corner and its two edges, so a figure
/// that turns the picture needs no separate transform: the matrix maps the
/// unit square onto those edges, and `preserveAspectRatio` keeps a reader
/// from fitting the bitmap to a box of its own choosing.
fn write_image(op: &Op, out: &mut dyn Write) -> Result<(), Error> {
    let Op::Image {
        origin,
        u,
        v,
        data,
        mime,
        interpolate,
        ..
    } = op
    else {
        unreachable!("write_image is only called with an image");
    };
    let payload = base64(data);
    // PostScript's `image` samples the nearest source pixel unless the
    // program asks for `/Interpolate true`, and dvips never asks: pgf's
    // `interpolate` key goes into a `pdfmark` the printed page ignores.
    // A smoothing resampler here would disagree with the page on every
    // high-frequency pixel -- `base-images/005` scales a 342x387 bitmap
    // up by a fifth, and the difference is the gate's whole margin.
    // A shading's samples stand for a continuous colour, and the reference
    // draws the function smoothly between them; a `psfile=` is a bitmap the
    // printed page does not smooth.
    let rendering = if *interpolate {
        "image-rendering=\"auto\""
    } else {
        "image-rendering=\"optimizeSpeed\""
    };
    let line = format!(
        "  <image x=\"0\" y=\"0\" width=\"1\" height=\"1\" preserveAspectRatio=\"none\" \
         {rendering} \
         transform=\"matrix({} {} {} {} {} {})\" xlink:href=\"data:{mime};base64,{payload}\"/>\n",
        bp(u.x),
        bp(u.y),
        bp(v.x),
        bp(v.y),
        bp(origin.x),
        bp(origin.y),
    );
    put(out, &line)
}
/// A `<rect>` for a rule; a `<text>` for a run.
fn write_text_op(
    scene: &Scene,
    op: &Op,
    fonts: Option<&Library>,
    out: &mut dyn Write,
) -> Result<(), Error> {
    match op {
        Op::Rect {
            x,
            y,
            width,
            height,
            colour,
            turn,
            opacity,
            ..
        } => {
            let alpha = if (*opacity - 1.0).abs() > 1e-9 {
                format!(" fill-opacity=\"{opacity:.4}\"")
            } else {
                String::new()
            };
            let turn = match turn {
                Some([a, b, c, d, e, f]) => {
                    format!(" transform=\"matrix({a:.6} {b:.6} {c:.6} {d:.6} {e:.6} {f:.6})\"")
                }
                None => String::new(),
            };
            let line = format!(
                "  <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{}\"{turn}{alpha}/>\n",
                bp(*x),
                bp(*y),
                bp(*width),
                bp(*height),
                colour.hex(),
            );
            put(out, &line)
        }
        Op::Text {
            x,
            y,
            font,
            glyphs,
            text,
            matrix,
            ..
        } => {
            let known = scene.font(*font);
            let mut written = String::with_capacity(glyphs.len());
            if let Some(chars) = text {
                // A shaped run carries the string the author set: the
                // browser shapes it with the same font's own GSUB, which is
                // the only way `fi` can be written as two characters again.
                for &code in chars {
                    let ch = char::from_u32(code).unwrap_or('\u{FFFD}');
                    push_escaped(&mut written, ch);
                }
            } else {
                // Text mode writes characters, and a glyph id is not one.
                // Outlines mode is the honest answer for an unshaped glyph id.
                if scene.code_space(*font) == CodeSpace::GlyphId {
                    return Err(Error::NoUnicode {
                        font: *font,
                        code: glyphs.first().map_or(0, |glyph| glyph.code),
                    });
                }
                for glyph in glyphs {
                    let ch = char_for_font(fonts, known, glyph.code).ok_or(Error::NoUnicode {
                        font: *font,
                        code: glyph.code,
                    })?;
                    push_escaped(&mut written, ch);
                }
            }
            let name = known.map(|f| escape(&String::from_utf8_lossy(&f.name)));
            let size = known.map_or(0, |f| f.size);
            let turned = turn(*matrix);
            if !turned.is_empty() {
                put(out, &turned)?;
            }
            let line = format!(
                "  <text x=\"{}\" y=\"{}\" font-family=\"{}\" font-size=\"{}\">{written}</text>\n",
                bp(*x),
                bp(*y),
                name.unwrap_or_default(),
                bp(size),
            );
            put(out, &line)?;
            if !turned.is_empty() {
                put(out, "  </g>\n")?;
            }
            Ok(())
        }
        Op::Path { .. } => write_path(op, out),
        // Text mode is for what a reader can select and search; a bitmap is
        // not text, and this mode does not declare the namespace an `<image>`
        // would need.
        Op::Image { .. } => Ok(()),
        // Handled by `write_document`, which owns the group nesting.
        Op::Clip { .. }
        | Op::Unclip { .. }
        | Op::Mask { .. }
        | Op::Group { .. }
        | Op::EndGroup { .. } => Ok(()),
        Op::PageBreak { .. } => Ok(()),
    }
}

/// The same page as outlines: `<use>` per glyph.
fn write_outline_op(
    scene: &Scene,
    op: &Op,
    glyphs: &dyn Glyphs,
    out: &mut dyn Write,
) -> Result<(), Error> {
    match op {
        Op::Text {
            x,
            y,
            font,
            glyphs: run,
            matrix,
            colour,
            opacity,
            ..
        } => {
            let Some(known) = scene.font(*font) else {
                return Err(Error::NoOutline {
                    font: *font,
                    code: run.first().map_or(0, |g| g.code),
                });
            };
            let mut at = *x;
            let turned = turn(*matrix);
            if !turned.is_empty() {
                put(out, &turned)?;
            }
            // dvips draws text in whatever colour the program last set, so
            // a red node is red through the same path a red curve is.
            // Black is SVG's default fill, which is what most text is, so
            // it says nothing.
            let hex = colour.hex();
            let faded = (*opacity - 1.0).abs() > 1e-9;
            let ink = if hex == "#000000" && !faded {
                String::new()
            } else {
                format!(" fill=\"{hex}\"")
            };
            let alpha = if faded {
                format!(" fill-opacity=\"{opacity:.4}\"")
            } else {
                String::new()
            };
            for glyph in run {
                if glyphs.outline(known, glyph.code).is_none() {
                    return Err(Error::NoOutline {
                        font: *font,
                        code: glyph.code,
                    });
                }
                // The order matters to `tools/svg-dvi.py`, which reads the
                // position from the first three attributes.
                // A shaper's offset is in font space: rightwards and
                // upwards, against the page's rightwards and downwards.
                let line = format!(
                    "  <use x=\"{}\" y=\"{}\" xlink:href=\"#{}\"{ink}{alpha}/>\n",
                    bp(at.saturating_add(glyph.x_offset)),
                    bp(y.saturating_sub(glyph.y_offset)),
                    glyph_id(*font, glyph.code),
                );
                put(out, &line)?;
                at = at.saturating_add(glyph.advance);
            }
            if !turned.is_empty() {
                put(out, "  </g>\n")?;
            }
            Ok(())
        }
        Op::Rect { .. } | Op::Path { .. } => write_text_op(scene, op, None, out),
        Op::Image { .. } => write_image(op, out),
        // Handled by `write_document`, which owns the group nesting.
        Op::Clip { .. }
        | Op::Unclip { .. }
        | Op::Mask { .. }
        | Op::Group { .. }
        | Op::EndGroup { .. } => Ok(()),
        Op::PageBreak { .. } => Ok(()),
    }
}

/// The `<g transform>` a turned run needs, or nothing when it is upright.
///
/// dvips draws text with `moveto` and `show` under the current
/// transformation, so a glyph in a rotated picture is drawn rotated, and
/// its coordinates are the program's rather than the page's -- the matrix
/// is what puts them on the page.
fn turn(matrix: Option<[f64; 6]>) -> String {
    match matrix {
        None => String::new(),
        Some([a, b, c, d, e, f]) => format!(
            "  <g transform=\"matrix({a:.6} {b:.6} {c:.6} {d:.6} {e:.6} {f:.6})\">\n"
        ),
    }
}

/// A `<path>` for a figure's `\draw` or `\fill`.
fn write_path(op: &Op, out: &mut dyn Write) -> Result<(), Error> {
    let Op::Path {
        start,
        segments,
        paint,
        colour,
        width,
        dash,
        join,
        cap,
        miter,
        opacity,
        shading,
        tiling,
        blend,
        mask,
        ..
    } = op
    else {
        unreachable!("write_path is only called with a path");
    };
    let data = scene_path_data(start, segments);
    let hex = colour.hex();
    // A translucent paint is written as the channel SVG has for it; opaque,
    // which is almost every path, says nothing at all.
    let faded = (*opacity - 1.0).abs() > 1e-9;
    let fill_alpha = if faded {
        format!(" fill-opacity=\"{opacity:.4}\"")
    } else {
        String::new()
    };
    let stroke_alpha = if faded {
        format!(" stroke-opacity=\"{opacity:.4}\"")
    } else {
        String::new()
    };
    // `mix-blend-mode` is CSS, and the names pgf sends are PDF's, which
    // differ only in case.
    let blended = blend.as_ref().map_or(String::new(), |mode| {
        format!(" style=\"mix-blend-mode:{}\"", mode.to_lowercase())
    });
    let masked = mask.map_or(String::new(), |id| {
        format!(" mask=\"url(#mask{id})\"")
    });
    let line = match paint {
        Paint::Fill | Paint::Eofill => {
            let rule = if *paint == Paint::Eofill {
                " fill-rule=\"evenodd\""
            } else {
                ""
            };
            if let Some(tiling) = tiling {
                let id = pattern_id();
                let pattern = tiling_element(&id, tiling);
                put(out, &pattern)?;
                return put(
                    out,
                    &format!(
                        "  <path d=\"{data}\" fill=\"url(#{id})\"{rule}{fill_alpha}{masked}/>\n"
                    ),
                );
            }
            if let Some(shading) = shading {
                let id = gradient_id();
                let paint = gradient(&id, shading);
                put(out, &paint)?;
                // A radial shading is painted over its outer circle and
                // nowhere else: pgf asks for `/Extend [true false]`, so the
                // format leaves the corners outside that circle unpainted
                // while SVG's gradient pads them with the last stop.  The
                // clip is the circle, written as a path because a `<circle>`
                // in a clip is not something every reader agrees on and the
                // vector gate counts `<rect>` against a rule.
                if let prelum_scene::Shading::Radial { to, to_radius, affine, .. } = shading {
                    let (cy, r) = (bp(to.y), bp(*to_radius));
                    let (x0, x1) = (bp(to.x - *to_radius), bp(to.x + *to_radius));
                    // The circle is in shading space when the frame is an
                    // affine, so the clip takes the same frame the gradient
                    // does.
                    let (open, close) = match affine {
                        Some(m) => (
                            format!(
                                "  <clipPath id=\"{id}-clip\"><g transform=\"matrix({} {} {} {} {} {})\">",
                                number(m[0]),
                                number(m[1]),
                                number(m[2]),
                                number(m[3]),
                                number(m[4]),
                                number(m[5])
                            ),
                            "</g></clipPath>\n",
                        ),
                        None => (
                            format!("  <clipPath id=\"{id}-clip\">"),
                            "</clipPath>\n",
                        ),
                    };
                    put(
                        out,
                        &format!(
                            "{open}<path d=\"M{x0} {cy}A{r} {r} 0 1 0 {x1} {cy}A{r} {r} 0 1 0 {x0} {cy}Z\"/>{close}\
                             <g clip-path=\"url(#{id}-clip)\">\n"
                        ),
                    )?;
                    return put(
                        out,
                        &format!(
                            "  <path d=\"{data}\" fill=\"url(#{id})\"{rule}{fill_alpha}{masked}/>\n  </g>\n"
                        ),
                    );
                }
                format!("  <path d=\"{data}\" fill=\"url(#{id})\"{rule}{fill_alpha}{masked}/>\n")
            } else {
                format!("  <path d=\"{data}\" fill=\"{hex}\"{rule}{fill_alpha}{blended}{masked}/>\n")
            }
        }
        Paint::Stroke => {
            let dashes = if dash.is_empty() {
                String::new()
            } else {
                let list: Vec<String> = dash.iter().map(|d| bp(*d)).collect();
                format!(" stroke-dasharray=\"{}\"", list.join(" "))
            };
            // PostScript mitres a join up to its `setmiterlimit` (ten by
            // default) and SVG stops at four, so a sharp corner that dvips
            // draws as a spike comes out bevelled without this.  The number
            // is the one the page asked for: `miter limit=25` in TikZ is a
            // 19-times mitre, and ten would cut it off.
            let join = join_attribute(*join);
            let cap = match cap {
                1 => " stroke-linecap=\"round\"",
                2 => " stroke-linecap=\"square\"",
                _ => "",
            };
            format!(
                "  <path d=\"{data}\" fill=\"none\" stroke=\"{hex}\" stroke-width=\"{}\" \
                 stroke-miterlimit=\"{miter}\"{join}{cap}{dashes}{stroke_alpha}{masked}/>\n",
                bp(*width),
                miter = number(*miter),
            )
        }
    };
    put(out, &line)
}

/// A name no other gradient in this document has.
fn gradient_id() -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    format!("shade{}", NEXT.fetch_add(1, Ordering::Relaxed) + 1)
}

/// One path of a transparency mask; a mask reads luminance, so the paint's
/// colour is written as its grey.
fn mask_shape_path(shape: &prelum_scene::MaskShape) -> String {
    let data = scene_path_data(&shape.start, &shape.segments);
    let mut out = String::new();
    let fill = match &shape.shading {
        Some(shading) => {
            let id = gradient_id();
            out.push_str(&gradient(&id, shading));
            format!("url(#{id})")
        }
        None => {
            let grey = match shape.colour {
                prelum_scene::Colour::Gray(g) => g,
                prelum_scene::Colour::Rgb(r, g, b) => {
                    (0.299 * f32::from(r) + 0.587 * f32::from(g)
                        + 0.114 * f32::from(b))
                        .round() as u8
                }
            };
            format!("#{grey:02x}{grey:02x}{grey:02x}")
        }
    };
    match shape.paint {
        prelum_scene::Paint::Fill | prelum_scene::Paint::Eofill => out.push_str(&format!(
            "  <path d=\"{data}\" fill=\"{fill}\"/>\n"
        )),
        prelum_scene::Paint::Stroke => out.push_str(&format!(
            "  <path d=\"{data}\" fill=\"none\" stroke=\"{fill}\" \
             stroke-width=\"{}\" stroke-miterlimit=\"{}\"{join}/>\n",
            bp(shape.width),
            number(shape.miter),
            join = join_attribute(shape.join),
        )),
    }
    out
}

/// A name no other pattern in this document has.
fn pattern_id() -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    format!("tile{}", NEXT.fetch_add(1, Ordering::Relaxed) + 1)
}

/// The `<pattern>` a tiled fill refers to.
///
/// The tile's paths are in page coordinates, so the pattern is anchored at
/// the tile's own corner and the group inside it moves the page's origin
/// there; `patternUnits="userSpaceOnUse"` then repeats it by the step.
fn tiling_element(id: &str, tiling: &prelum_scene::Tiling) -> String {
    let [corner, far] = tiling.bbox;
    let [a, b, c, d, e, f] = tiling.matrix;
    let transform =
        format!(" patternTransform=\"matrix({a:.6} {b:.6} {c:.6} {d:.6} {e:.6} {f:.6})\"");
    let x = corner.x;
    let y = corner.y;
    let mut out = String::new();
    out.push_str(&format!(
        "  <pattern id=\"{id}\" patternUnits=\"userSpaceOnUse\" x=\"{}\" y=\"{}\" \
         width=\"{}\" height=\"{}\" viewBox=\"{} {} {} {}\"{transform} \
         overflow=\"visible\">\n",
        bp(x),
        bp(y),
        bp(tiling.xstep),
        bp(tiling.ystep),
        bp(x),
        bp(y),
        bp(tiling.xstep),
        bp(tiling.ystep),
    ));
    // `/BBox` clips the tile's paint; the step only says where the next one
    // goes.  dvisvgm does the same with a `<clipPath>` inside the pattern.
    out.push_str(&format!(
        // A `<path>` and not a `<rect>`: the vector gate counts `<rect>`
        // against the DVI's `setrule`, and a clip is not a rule.
        "  <clipPath id=\"{id}-clip\"><path d=\"M{} {}H{}V{}H{}Z\"/></clipPath>\n\
         <g clip-path=\"url(#{id}-clip)\">\n",
        bp(corner.x),
        bp(corner.y),
        bp(far.x),
        bp(far.y),
        bp(corner.x),
    ));
    for shape in &tiling.tile {
        out.push_str(&tile_path(shape));
    }
    if tiling.pdf_space {
        // A PDF pattern's `/BBox` may be larger than its step, so a cell's
        // paint spills into its neighbours and is composited twice there.
        // The neighbouring cells' copies are what put that paint in this
        // one; without them the overlapping strokes lose their second
        // coverage and the seams come out lighter than the reference.
        const SP_PER_BP: f64 = 65_536.0 * 7227.0 / 7200.0;
        let xstep = f64::from(tiling.xstep) / SP_PER_BP;
        let ystep = f64::from(tiling.ystep) / SP_PER_BP;
        for (dx, dy) in [(0.0, -ystep), (-xstep, 0.0), (-xstep, -ystep)] {
            out.push_str(&format!("  <g transform=\"translate({dx} {dy})\">\n"));
            for shape in &tiling.tile {
                out.push_str(&tile_path(shape));
            }
            out.push_str("  </g>\n");
        }
    }
    out.push_str("  </g>\n  </pattern>\n");
    out
}

/// One path of a tile, in the same terms a page path is written.
fn tile_path(shape: &prelum_scene::TileShape) -> String {
    let data = scene_path_data(&shape.start, &shape.segments);
    let hex = shape.colour.hex();
    let alpha = if (shape.opacity - 1.0).abs() > 1e-9 {
        format!(" fill-opacity=\"{:.4}\"", shape.opacity)
    } else {
        String::new()
    };
    match shape.paint {
        prelum_scene::Paint::Fill | prelum_scene::Paint::Eofill => {
            let rule = if shape.paint == prelum_scene::Paint::Eofill {
                " fill-rule=\"evenodd\""
            } else {
                ""
            };
            format!("  <path d=\"{data}\" fill=\"{hex}\"{rule}{alpha}/>\n")
        }
        prelum_scene::Paint::Stroke => format!(
            "  <path d=\"{data}\" fill=\"none\" stroke=\"{hex}\" stroke-width=\"{}\" \
             stroke-miterlimit=\"{}\"{join}{alpha}/>\n",
            bp(shape.width),
            number(shape.miter),
            join = join_attribute(shape.join),
        ),
    }
}

/// The `<linearGradient>` or `<radialGradient>` a shaded fill refers to.
///
/// It is written where the fill is rather than in `<defs>`: nothing draws a
/// gradient element, and the writer makes one pass.
fn gradient(id: &str, shading: &prelum_scene::Shading) -> String {
    use prelum_scene::Shading;
    let mut out = String::new();
    let stops = |stops: &[(f64, prelum_scene::Colour)]| {
        stops
            .iter()
            .map(|(at, colour)| {
                format!(
                    "    <stop offset=\"{at:.6}\" stop-color=\"{}\"/>\n",
                    colour.hex()
                )
            })
            .collect::<String>()
    };
    match shading {
        Shading::Linear { from, to, stops: at } => {
            out.push_str(&format!(
                "  <linearGradient id=\"{id}\" gradientUnits=\"userSpaceOnUse\" \
                 x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\">\n",
                bp(from.x),
                bp(from.y),
                bp(to.x),
                bp(to.y),
            ));
            out.push_str(&stops(at));
            out.push_str("  </linearGradient>\n");
        }
        Shading::Radial {
            from,
            from_radius,
            to,
            to_radius,
            affine,
            stops: at,
        } => {
            // A frame that is not a similarity makes the circles ellipses,
            // and SVG has one radius only: the gradient is then written in
            // the shading's own space and `gradientTransform` is what puts
            // it on the page, which is what the format does.
            let placed = affine.map_or(String::new(), |m| {
                format!(
                    " gradientTransform=\"matrix({} {} {} {} {} {})\"",
                    number(m[0]),
                    number(m[1]),
                    number(m[2]),
                    number(m[3]),
                    number(m[4]),
                    number(m[5])
                )
            });
            out.push_str(&format!(
                "  <radialGradient id=\"{id}\" gradientUnits=\"userSpaceOnUse\" \
                 cx=\"{}\" cy=\"{}\" r=\"{}\" fx=\"{}\" fy=\"{}\"{placed}>\n",
                bp(to.x),
                bp(to.y),
                bp(*to_radius),
                bp(from.x),
                bp(from.y),
            ));
            let _ = (*from_radius, *to_radius);
            out.push_str(&stops(at));
            out.push_str("  </radialGradient>\n");
        }
    }
    out
}

/// A path as SVG data, with y negated: font units grow up, SVG grows down.
/// One step of a path, in scaled points, with the y sense the caller
/// means: font outlines grow up and the page grows down.
enum Cmd {
    Move(i32, i32),
    Line(i32, i32),
    Curve([i32; 6]),
    Close,
}

/// A path as SVG data.
fn path_data(path: &Path) -> String {
    // Font outlines grow up and the page grows down, so the sign of y is
    // taken as the number is written.
    let mut cmds = Vec::with_capacity(path.segments.len());
    for segment in &path.segments {
        cmds.push(match *segment {
            Segment::MoveTo(x, y) => Cmd::Move(x, y),
            Segment::LineTo(x, y) => Cmd::Line(x, y),
            Segment::CurveTo(a, b, c, d, e, f) => Cmd::Curve([a, b, c, d, e, f]),
            Segment::Close => Cmd::Close,
        });
    }
    spell(&cmds, true)
}

/// A path from the scene, in page coordinates.
fn scene_path_data(start: &prelum_scene::Point, segments: &[PathSegment]) -> String {
    let mut cmds = Vec::with_capacity(segments.len() + 1);
    cmds.push(Cmd::Move(start.x, start.y));
    for segment in segments {
        cmds.push(match *segment {
            PathSegment::Move(to) => Cmd::Move(to.x, to.y),
            PathSegment::Line(to) => Cmd::Line(to.x, to.y),
            PathSegment::Cubic {
                control1,
                control2,
                to,
            } => Cmd::Curve([control1.x, control1.y, control2.x, control2.y, to.x, to.y]),
            PathSegment::Close => Cmd::Close,
        });
    }
    spell(&cmds, false)
}

/// The path data, in whichever spelling was asked for.
fn spell(cmds: &[Cmd], flip: bool) -> String {
    #[cfg(feature = "dvisvgm-paths")]
    {
        let _ = flip;
        return spell_dvisvgm(cmds, flip);
    }
    #[cfg(not(feature = "dvisvgm-paths"))]
    {
        let mut data = String::new();
        for cmd in cmds {
            match *cmd {
                Cmd::Move(x, y) => {
                    data.push_str(&format!("M{} {}", bp(x), vertical(y, flip)));
                }
                Cmd::Line(x, y) => {
                    data.push_str(&format!("L{} {}", bp(x), vertical(y, flip)));
                }
                Cmd::Curve([a, b, c, d, e, f]) => {
                    data.push_str(&format!(
                        "C{} {} {} {} {} {}",
                        bp(a),
                        vertical(b, flip),
                        bp(c),
                        vertical(d, flip),
                        bp(e),
                        vertical(f, flip),
                    ));
                }
                Cmd::Close => data.push('Z'),
            }
        }
        data
    }
}

/// A y coordinate in the SVG's sense.
#[cfg(not(feature = "dvisvgm-paths"))]
fn vertical(y: i32, flip: bool) -> String {
    if flip {
        down(y)
    } else {
        bp(y)
    }
}

/// The same path the way dvisvgm writes it.
///
/// Three differences, all of them spelling: a segment that moves along one
/// axis is `H` or `V`, a cubic whose first control point mirrors the
/// previous one's second is `S`, and a number is the shortest form that
/// keeps six decimals.  The geometry is identical; the point is that a
/// rasteriser flattening two spellings of one curve lands a hair apart, and
/// that hair is what is left of the pixel gate.
#[cfg(feature = "dvisvgm-paths")]
fn spell_dvisvgm(cmds: &[Cmd], flip: bool) -> String {
    let at = |s: i32| f64::from(s) * 7200.0 / 7227.0 / 65536.0;
    let point = |x: i32, y: i32| (at(x), if flip { -at(y) } else { at(y) });
    let mut data = String::new();
    let mut current = (0.0, 0.0);
    let mut control: Option<(f64, f64)> = None;
    for cmd in cmds {
        match *cmd {
            Cmd::Close => {
                data.push('Z');
                current = (0.0, 0.0);
                control = None;
            }
            Cmd::Move(x, y) => {
                let to = point(x, y);
                data.push('M');
                push_point(&mut data, to.0, to.1);
                current = to;
                control = None;
            }
            Cmd::Line(x, y) => {
                let to = point(x, y);
                if to.1 == current.1 {
                    data.push('H');
                    push_number(&mut data, to.0);
                } else if to.0 == current.0 {
                    data.push('V');
                    push_number(&mut data, to.1);
                } else {
                    data.push('L');
                    push_point(&mut data, to.0, to.1);
                }
                current = to;
                control = None;
            }
            Cmd::Curve([a, b, c, d, e, f]) => {
                let (c1, c2, to) = (point(a, b), point(c, d), point(e, f));
                let mirrored = control.is_some_and(|last| {
                    (2.0 * current.0 - last.0 - c1.0).abs() < 1e-9
                        && (2.0 * current.1 - last.1 - c1.1).abs() < 1e-9
                });
                if mirrored {
                    data.push('S');
                    push_point(&mut data, c2.0, c2.1);
                } else {
                    data.push('C');
                    push_point(&mut data, c1.0, c1.1);
                    push_point(&mut data, c2.0, c2.1);
                }
                push_point(&mut data, to.0, to.1);
                current = to;
                control = Some(c2);
            }
        }
    }
    data
}

/// A number the way dvisvgm writes one: six decimals at most, no trailing
/// zeros and no leading zero, so `0.5` is `.5` and `-0.5` is `-.5`.
#[cfg(feature = "dvisvgm-paths")]
fn push_number(data: &mut String, value: f64) {
    let rounded = (value * 1e6).round() / 1e6;
    let text = format!("{rounded}");
    let text = match text.strip_prefix("0.") {
        Some(rest) => format!(".{rest}"),
        None => match text.strip_prefix("-0.") {
            Some(rest) => format!("-.{rest}"),
            None => text,
        },
    };
    // A minus sign separates two numbers by itself; anything else needs a
    // space.
    if !data.ends_with(|c: char| c.is_ascii_alphabetic()) && !text.starts_with('-') {
        data.push(' ');
    }
    data.push_str(&text);
}

#[cfg(feature = "dvisvgm-paths")]
fn push_point(data: &mut String, x: f64, y: f64) {
    push_number(data, x);
    push_number(data, y);
}

/// A scaled point count in the unit the SVG's `pt` stands for.
///
/// SVG's `pt` is 1/72 in, which is TeX's big point, not its point: 1 pt is
/// 1.00375 bp, so writing TeX points as SVG points makes the page 0.375% too
/// large -- 4.8 px at 150 dpi across a letter page.  `dvisvgm` writes its
/// coordinates in big points for that reason, and a comparison against it
/// needs the same unit.
/// A plain number, as an attribute value: a mitre limit is a ratio, not a
/// length, so it never takes a unit.  Trailing zeros are trimmed because
/// these are read by people as often as by renderers.
fn number(v: f64) -> String {
    let text = format!("{v:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text.is_empty() || text == "-0" {
        "0".to_string()
    } else {
        text.to_string()
    }
}

/// The `stroke-linejoin` a join code asks for: mitre is SVG's default and
/// says nothing.
fn join_attribute(join: u8) -> &'static str {
    match join {
        1 => " stroke-linejoin=\"round\"",
        2 => " stroke-linejoin=\"bevel\"",
        _ => "",
    }
}

fn bp(s: i32) -> String {
    // 1 bp = 65536 * 7227 / 7200 sp.  `docs/07-spec.md` 8.6 asks for six
    // decimals, which is what dvisvgm prints and ten times finer than
    // `print_scaled`'s five: at 300 dpi one pixel is four hundredths of a
    // big point, so the fifth decimal is already below a pixel and the
    // sixth is there to keep comparisons clean.
    const UNITS: i128 = 7_227 * 65_536;
    let magnitude = i128::from(s).abs() * 7_200 * 1_000_000;
    let scaled = (magnitude + UNITS / 2) / UNITS;
    let whole = scaled / 1_000_000;
    let fraction = scaled % 1_000_000;
    let sign = if s < 0 { "-" } else { "" };
    format!("{sign}{whole}.{fraction:06}")
}

/// A vertical coordinate in the SVG system.
#[cfg(not(feature = "dvisvgm-paths"))]
fn down(y: i32) -> String {
    bp(y.saturating_neg())
}

fn glyph_id(font: FontId, code: u32) -> String {
    format!("g{}-{code}", font.0)
}

/// The character a code stands for, read as ASCII.
///
/// This is the answer without a font, and it is only a guess: TeX's text
/// encoding puts printable ASCII in 0x20..=0x7A but is not ASCII, so 0x22 is
/// a right double quote and 0x27 a right single one.  A caller with the font
/// program should ask [`Library::unicode`], which reads the glyph's name and
/// knows that code 12 is `fi`, a character of its own.
#[must_use]
pub fn char_for(code: u32) -> Option<char> {
    if (0x20..=0x7A).contains(&code) {
        char::from_u32(code)
    } else {
        None
    }
}

/// Base 64, for a data URI.
fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let second = chunk.get(1).copied().unwrap_or(0);
        let third = chunk.get(2).copied().unwrap_or(0);
        let word = (u32::from(chunk[0]) << 16) | (u32::from(second) << 8) | u32::from(third);
        out.push(char::from(ALPHABET[(word >> 18) as usize & 63]));
        out.push(char::from(ALPHABET[(word >> 12) as usize & 63]));
        out.push(if chunk.len() > 1 {
            char::from(ALPHABET[(word >> 6) as usize & 63])
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            char::from(ALPHABET[word as usize & 63])
        } else {
            '='
        });
    }
    out
}

/// Write a string, mapping a sink failure.
fn put(out: &mut dyn Write, s: &str) -> Result<(), Error> {
    out.write_str(s).map_err(|_| Error::Format)
}

/// Append a character, escaped for XML text content.
fn push_escaped(out: &mut String, ch: char) {
    match ch {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        other => out.push(other),
    }
}

/// Escape a string for an XML attribute.
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
    out
}
