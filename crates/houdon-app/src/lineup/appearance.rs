use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Appearance {
    pub fill: Option<[u8; 3]>,
    pub outline: [u8; 3],
    /// Inside contour, as a percentage of the silhouette height.
    pub thickness: f32,
    pub note: String,
    pub offset: f32,
    pub depth: i32,
}
impl Default for Appearance {
    fn default() -> Self {
        Self {
            fill: None,
            outline: [65, 54, 94],
            thickness: 0.0,
            note: String::new(),
            offset: 0.0,
            depth: 0,
        }
    }
}

impl Item {
    pub(super) fn artwork(&self) -> Result<Cow<'_, [u8]>, String> {
        let style = &self.style;
        if self.format != "svg" || (style.fill.is_none() && style.thickness == 0.0) {
            return Ok(Cow::Borrowed(&self.source));
        }
        let size = self.texture().size_vec2();
        let width = 100.0 * size.x / size.y;
        let mut filter = String::new();
        let hex = |c: [u8; 3]| format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
        if let Some(rgb) = style.fill {
            filter.push_str(&format!(r#"<feFlood flood-color="{}"/><feComposite in2="SourceAlpha" operator="in" result="base"/>"#,hex(rgb)));
        }
        let base = if style.fill.is_some() {
            "base"
        } else {
            "SourceGraphic"
        };
        if style.thickness > 0.0 {
            filter.push_str(&format!(r#"<feMorphology in="SourceAlpha" operator="erode" radius="{}" result="inside"/><feComposite in="SourceAlpha" in2="inside" operator="out" result="edge"/><feFlood flood-color="{}"/><feComposite in2="edge" operator="in"/><feComposite in2="{base}" operator="over"/>"#,style.thickness,hex(style.outline)));
        }
        let data = STANDARD.encode(&self.source);
        Ok(Cow::Owned(format!(r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{width}" height="100"><defs><filter id="paint" filterUnits="userSpaceOnUse" x="0" y="0" width="{width}" height="100" color-interpolation-filters="sRGB">{filter}</filter></defs><image width="{width}" height="100" filter="url(#paint)" xlink:href="data:image/svg+xml;base64,{data}"/></svg>"##).into_bytes()))
    }

    pub(super) fn repaint_svg(&mut self) -> Result<(), String> {
        let img = svg_image(&self.artwork()?)?;
        if let Shape::Image(texture) = &mut self.shape {
            texture.set(img, Default::default());
        }
        Ok(())
    }
}

/// Positions in centimetres for the canvas and every export format.
pub(super) fn placement(items: &[Item]) -> (Vec<(usize, f32, f32)>, f32) {
    let highest = items.iter().map(|i| i.height).fold(0.01, f32::max);
    let mut next = 0.0;
    let mut left = 0.0_f32;
    let mut right = 0.0_f32;
    let mut slots = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let size = item.texture().size_vec2();
        let width = (item.height * size.x / size.y).max(highest * 0.17) + highest * 0.035;
        let x = next + item.style.offset;
        left = left.min(x);
        right = right.max(x + width);
        slots.push((i, x, width));
        next += width;
    }
    for (_, x, _) in &mut slots {
        *x -= left;
    }
    slots.sort_by_key(|(i, ..)| items[*i].style.depth);
    (slots, right - left)
}

/// Keep captions legible even when two figures occupy exactly the same position.
pub(super) fn caption_rows(
    items: &[Item],
    slots: &[(usize, f32, f32)],
    scale: f32,
    character_width: f32,
) -> (Vec<(usize, f32)>, usize) {
    let mut captions = vec![(0, 0.0); items.len()];
    let mut intervals = Vec::new();
    for &(i, x, slot) in slots {
        let item = &items[i];
        let count = item
            .name
            .chars()
            .count()
            .max(item.style.note.chars().count())
            .max(format!("{} cm", item.height).len());
        let width = (count as f32 + 2.0) * character_width;
        let center = (x + slot * 0.5) * scale;
        intervals.push((i, center - width * 0.5, center + width * 0.5, width));
    }
    intervals.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut ends = Vec::new();
    for (i, left, right, width) in intervals {
        let row = ends
            .iter()
            .position(|end| *end < left)
            .unwrap_or(ends.len());
        if row == ends.len() {
            ends.push(right);
        } else {
            ends[row] = right;
        }
        captions[i] = (row, width);
    }
    (captions, ends.len())
}
