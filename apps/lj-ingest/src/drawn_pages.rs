//! The pages of a Word or OpenDocument file laid out and drawn as grey PNG for the OCR: a scan
//! converted to Word may cut a page into a mosaic of pictures, which only the layout puts together.

use std::path::Path;

use anyhow::{anyhow, bail, Result};
use resvg::{tiny_skia, usvg};

/// Mistral's OCR reads a page at 200 dpi.
const DPI: f64 = 200.0;

pub struct PageDrawer {
    fonts: lj_office::Fonts,
    svg: usvg::Options<'static>,
}

impl PageDrawer {
    /// The `.ttf`, `.otf` and `.ttc` faces of `dir`, which lay the pages out and draw their text.
    pub fn new(dir: &Path) -> Result<Self> {
        let mut fonts = lj_office::Fonts::new();
        let mut svg = usvg::Options::default();
        let db = svg.fontdb_mut();
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            let face = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "ttf" | "otf" | "ttc"));
            if face {
                let bytes = std::fs::read(&path)?;
                fonts.add(bytes.clone())?;
                db.load_font_data(bytes);
            }
        }
        if fonts.is_empty() {
            bail!("{}: no font face", dir.display());
        }
        // The SVG names each face by its PostScript name alone.
        let faces: Vec<usvg::fontdb::FaceInfo> = db.faces().cloned().collect();
        for mut face in faces {
            db.remove_face(face.id);
            face.families = vec![(
                face.post_script_name.clone(),
                usvg::fontdb::Language::English_UnitedStates,
            )];
            db.push_face_info(face);
        }
        Ok(Self { fonts, svg })
    }

    /// The pages of `file` the OCR reads: those that show a picture or draw `floor` characters,
    /// which a file listed without text draws from a picture's own text, a metafile's.
    pub fn pages_to_read(&self, file: &[u8], floor: usize) -> Result<Vec<lj_draw::Page>> {
        let layout = lj_office::open(file)?.layout(&self.fonts);
        let pages = match layout.page_count() {
            1 => unstacked(layout.drawing(0)),
            n => (0..n).map(|page| layout.drawing(page)).collect(),
        };
        Ok(pages
            .into_iter()
            .filter(|page| shows_image(&page.items) || drawn_chars(&page.items) >= floor)
            .collect())
    }

    /// `page` drawn as a grey PNG.
    pub fn png(&self, page: &lj_draw::Page) -> Result<Vec<u8>> {
        let tree = usvg::Tree::from_str(&lj_draw::svg(page, "p-"), &self.svg)?;
        let scale = DPI / 72.0;
        let (width, height) = (
            ((page.width * scale).round() as u32).max(1),
            ((page.height * scale).round() as u32).max(1),
        );
        let mut pixmap = tiny_skia::Pixmap::new(width, height)
            .ok_or_else(|| anyhow!("a {width}x{height} page has no pixmap"))?;
        pixmap.fill(tiny_skia::Color::WHITE);
        let size = tree.size();
        let fit = tiny_skia::Transform::from_scale(
            width as f32 / size.width(),
            height as f32 / size.height(),
        );
        resvg::render(&tree, fit, &mut pixmap.as_mut());
        let grey: Vec<u8> = pixmap
            .data()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&[r, g, b, _]| {
                ((299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b)) / 1000) as u8
            })
            .collect();
        let mut png = Vec::new();
        let mut encoder = png::Encoder::new(&mut png, width, height);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header()?.write_image_data(&grey)?;
        Ok(png)
    }
}

/// The one page of a document, unless it stacks several distinct pictures each covering more than
/// half of it, as a PDF converted to Word anchors every page's scan to the first page: then its
/// other items, and each such picture on a page of its own, in drawing order.
fn unstacked(page: lj_draw::Page) -> Vec<lj_draw::Page> {
    let (width, height) = (page.width, page.height);
    let mut stacked: Vec<lj_draw::Item> = Vec::new();
    let mut rest = Vec::new();
    for item in &page.items {
        if picture_area(item) <= width * height / 2.0 {
            rest.push(item.clone());
        } else if !stacked.contains(item) {
            stacked.push(item.clone());
        }
    }
    if stacked.len() < 2 {
        return vec![page];
    }
    let alone = |item| lj_draw::Page {
        width,
        height,
        items: vec![item],
        ..lj_draw::Page::default()
    };
    std::iter::once(lj_draw::Page {
        items: rest,
        ..page
    })
    .chain(stacked.into_iter().map(alone))
    .collect()
}

/// The area a picture covers on the page, its crop's when cropped, 0 for any other item.
fn picture_area(item: &lj_draw::Item) -> f64 {
    let area = |m: &lj_draw::Matrix| (m.a * m.d - m.b * m.c).abs();
    match item {
        lj_draw::Item::Image(image) => area(&image.transform),
        lj_draw::Item::Group(group) => match (group.items.as_slice(), &group.clip) {
            (
                [lj_draw::Item::Image(_)],
                Some(lj_draw::Clip {
                    shape: lj_draw::Shape::Rect { width, height, .. },
                    ..
                }),
            ) => area(&group.transform) * width * height,
            ([inner], _) => area(&group.transform) * picture_area(inner),
            _ => 0.0,
        },
        _ => 0.0,
    }
}

fn shows_image(items: &[lj_draw::Item]) -> bool {
    items.iter().any(|item| match item {
        lj_draw::Item::Image(_) => true,
        lj_draw::Item::Group(group) => shows_image(&group.items),
        _ => false,
    })
}

fn drawn_chars(items: &[lj_draw::Item]) -> usize {
    items
        .iter()
        .map(|item| match item {
            lj_draw::Item::Text(text) => text.text.chars().filter(|c| !c.is_whitespace()).count(),
            lj_draw::Item::Group(group) => drawn_chars(&group.items),
            _ => 0,
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use lj_draw::{Clip, Group, Image, Item, Matrix, Page, Shape};

    fn picture(x: f64, y: f64, width: f64, height: f64, tag: u8) -> Item {
        Item::Group(Box::new(Group::new(vec![Item::Image(Image {
            transform: Matrix::scale(width, height).then(Matrix::translate(x, y)),
            mime: "image/png",
            data: vec![tag].into(),
            smooth: true,
            recolor: None,
        })])))
    }

    fn a4(items: Vec<Item>) -> Page {
        Page {
            width: 595.0,
            height: 842.0,
            items,
            ..Page::default()
        }
    }

    #[test]
    fn scans_stacked_on_one_page_are_read_one_page_each_after_the_rest() {
        let logo = picture(130.0, 80.0, 110.0, 35.0, 0);
        let first = picture(0.0, 0.0, 595.0, 842.0, 1);
        let overlay = picture(48.0, 50.0, 505.0, 375.0, 2);
        let second = picture(44.0, 112.0, 516.0, 723.0, 3);
        let page = a4(vec![
            logo.clone(),
            first.clone(),
            overlay.clone(),
            second.clone(),
        ]);
        assert_eq!(
            unstacked(page),
            vec![a4(vec![logo, overlay]), a4(vec![first]), a4(vec![second])]
        );
    }

    #[test]
    fn a_scan_under_a_stamp_drawn_twice_or_between_letterhead_crops_stays_one_page() {
        let full = picture(0.0, 0.0, 595.0, 842.0, 1);
        let stamped = a4(vec![full.clone(), picture(400.0, 700.0, 120.0, 80.0, 2)]);
        assert_eq!(unstacked(stamped.clone()), vec![stamped]);
        let twice = a4(vec![full.clone(), full.clone()]);
        assert_eq!(unstacked(twice.clone()), vec![twice]);
        let crop = |y: f64, height: f64| {
            let Item::Group(mut group) = full.clone() else {
                unreachable!()
            };
            group.clip = Some(Clip {
                shape: Shape::Rect {
                    x: 0.0,
                    y,
                    width: 595.0,
                    height,
                    radius: 0.0,
                },
                even_odd: false,
            });
            Item::Group(group)
        };
        let letterhead = a4(vec![crop(0.0, 115.0), crop(703.0, 139.0)]);
        assert_eq!(unstacked(letterhead.clone()), vec![letterhead]);
    }
}
