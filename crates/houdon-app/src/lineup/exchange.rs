//! Editable projects retain source assets. Image exports share one orthographic layout.
use super::{Appearance, Item, Lineup, Shape, caption_rows, placement, projection};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use resvg::{tiny_skia, usvg};
use serde::{Deserialize, Serialize};
use std::io::{Cursor, Write};

#[derive(Serialize, Deserialize)]
struct Project {
    version: u32,
    #[serde(default)]
    title: String,
    #[serde(default)]
    subtitle: String,
    selection: usize,
    zoom_steps: i8,
    objects: Vec<Object>,
}

#[derive(Serialize, Deserialize)]
struct Object {
    name: String,
    height_cm: f32,
    #[serde(default)]
    style: Appearance,
    angle: f32,
    format: String,
    data: String,
}

type Result<T> = std::result::Result<T, String>;
fn message(e: impl std::fmt::Display) -> String {
    e.to_string()
}

impl Lineup {
    fn project(&self) -> Result<Vec<u8>> {
        let objects = self
            .items
            .iter()
            .map(|item| Object {
                name: item.name.clone(),
                height_cm: item.height,
                style: item.style.clone(),
                angle: match &item.shape {
                    Shape::Model { angle, .. } => *angle,
                    _ => 0.0,
                },
                format: item.format.clone(),
                data: STANDARD.encode(&item.source),
            })
            .collect();
        serde_json::to_vec(&Project {
            version: 1,
            title: self.title.clone(),
            subtitle: self.subtitle.clone(),
            selection: self.selection,
            zoom_steps: self.zoom_steps,
            objects,
        })
        .map_err(message)
    }
    pub(super) fn restore(&mut self, ctx: &egui::Context, bytes: &[u8]) -> Result<()> {
        let project: Project = serde_json::from_slice(bytes).map_err(message)?;
        if project.version != 1 {
            return Err(format!("Unsupported .lineup version {}", project.version));
        }
        let mut items = Vec::new();
        for object in project.objects {
            if !object.height_cm.is_finite() || object.height_cm <= 0.0 || !object.angle.is_finite()
            {
                return Err("Invalid object dimensions".into());
            }
            let mut item = Self::decode_item(
                ctx,
                object.name,
                object.format,
                STANDARD.decode(object.data).map_err(message)?,
                object.angle,
            )?;
            item.height = object.height_cm;
            item.style = object.style;
            if !(-1_000_000.0..=1_000_000.0).contains(&item.style.offset)
                || !(0.0..=5.0).contains(&item.style.thickness)
            {
                return Err("Invalid appearance".into());
            }
            if item.format == "svg" && (item.style.fill.is_some() || item.style.thickness > 0.0) {
                item.repaint_svg()?;
            }
            items.push(item);
        }
        self.selection = project.selection.min(items.len().saturating_sub(1));
        self.zoom_steps = project.zoom_steps.clamp(-6, 12);
        self.title = project.title;
        self.subtitle = project.subtitle;
        self.items = items;
        self.initialized = true;
        Ok(())
    }

    pub(super) fn save(&mut self, kind: &str) {
        let data = if kind == "lineup" {
            self.project()
        } else {
            Chart::new(self).and_then(|chart| chart.export(kind))
        };
        self.error = data
            .and_then(|data| {
                crate::studio::scene_files::write_file(&data, kind, kind, &format!("lineup.{kind}"))
            })
            .err()
            .unwrap_or_default();
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn document(w: u32, h: u32, content: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{w}" height="{h}" font-family="Hack, monospace" font-size="16" fill="white">{content}</svg>"#
    )
}

struct Layer {
    name: String,
    body: String,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}
struct Chart {
    width: u32,
    height: u32,
    layers: Vec<Layer>,
}

fn image_data(item: &Item) -> Result<(&str, String)> {
    match &item.shape {
        Shape::Model { model, angle, .. } => {
            let img = projection(model, *angle)?;
            let rgba = img
                .pixels
                .into_iter()
                .flat_map(|p| p.to_srgba_unmultiplied())
                .collect::<Vec<_>>();
            let mut png = Cursor::new(Vec::new());
            image::write_buffer_with_format(
                &mut png,
                &rgba,
                img.size[0] as u32,
                img.size[1] as u32,
                image::ExtendedColorType::Rgba8,
                image::ImageFormat::Png,
            )
            .map_err(message)?;
            Ok(("image/png", STANDARD.encode(png.into_inner())))
        }
        _ => Ok((
            if item.format == "svg" {
                "image/svg+xml"
            } else {
                "image/png"
            },
            STANDARD.encode(item.artwork()?),
        )),
    }
}

impl Chart {
    fn new(lineup: &Lineup) -> Result<Self> {
        let items = &lineup.items;
        let max_height = items
            .iter()
            .map(|i| i.height)
            .reduce(f32::max)
            .ok_or("Empty lineup")?;
        let (slots, span) = placement(items);
        let scale = (820.0 / max_height).min(16000.0 / span);
        let ground = 930u32;
        let (captions, rows) = caption_rows(items, &slots, scale, 10.0);
        let height = ground + rows as u32 * 80 + 10;
        let mut margin = 96.0_f32;
        let mut right = span * scale;
        for &(i, left, slot) in &slots {
            let center = (left + slot * 0.5) * scale;
            margin = margin.max(12.0 + captions[i].1 / 2.0 - center);
            right = right.max(center + captions[i].1 / 2.0);
        }
        let header_width = lineup
            .title
            .chars()
            .count()
            .max(lineup.subtitle.chars().count()) as f32
            * 16.0
            + 120.0;
        let x = (margin + right + 34.0)
            .max(header_width)
            .clamp(360.0, 16384.0)
            .ceil() as u32;
        if height as u64 * x as u64 > 32_000_000 || margin + right > 16384.0 {
            return Err("Export canvas is too large".into());
        }
        let mut layers = Vec::new();
        for (i, left, slot_cm) in slots {
            let item = &items[i];
            let size = item.texture().size_vec2();
            let h = item.height * scale;
            let w = h * size.x / size.y;
            let slot = (slot_cm * scale).max(captions[i].1).ceil().max(1.0) as u32;
            let label_offset = captions[i].0 as u32 * 80;
            let top = ground.saturating_sub(h.ceil() as u32);
            let cx = slot as f32 / 2.0;
            let (mime, encoded) = image_data(item)?;
            let mut body = format!(
                r#"<image x="{}" y="{}" width="{w}" height="{h}" xlink:href="data:{mime};base64,{encoded}"/><text x="{cx}" y="{}" text-anchor="middle">{}</text><text x="{cx}" y="{}" text-anchor="middle">{} cm</text>"#,
                cx - w / 2.0,
                (ground - top) as f32 - h,
                ground - top + label_offset + 26,
                escape(&item.name),
                ground - top + label_offset + 48,
                item.height
            );
            body.push_str(&format!(
                r#"<text x="{cx}" y="{}" text-anchor="middle" font-size="14">{}</text>"#,
                ground - top + label_offset + 70,
                escape(&item.style.note)
            ));
            layers.push(Layer {
                name: item.name.clone(),
                body,
                x: (margin + (left + slot_cm * 0.5) * scale - cx).round() as u32,
                y: top,
                w: slot,
                h: height - top,
            });
        }
        let mut grid = format!(r##"<rect width="{x}" height="{height}" fill="#24232c"/>"##);
        grid.push_str(&format!(r#"<text x="96" y="38" font-size="28">{}</text><text x="96" y="65" font-size="17">{}</text>"#,escape(&lineup.title),escape(&lineup.subtitle)));
        let unit = 10f32.powf((max_height / 10.0).log10().floor());
        let tick = [1.0, 2.0, 5.0, 10.0]
            .into_iter()
            .map(|v| v * unit)
            .find(|v| *v >= max_height / 12.0)
            .unwrap_or(unit * 10.0);
        for n in 0..=12 {
            let cm = n as f32 * tick;
            let y = ground as f32 - cm * scale;
            if y < 88.0 {
                break;
            }
            grid.push_str(&format!(r##"<path d="M92 {y}H{x}" stroke="#50505d"/><text x="84" y="{y}" text-anchor="end">{} cm</text>"##,(cm*100.0).round()/100.0));
        }
        layers.insert(
            0,
            Layer {
                name: "Scale".into(),
                body: grid,
                x: 0,
                y: 0,
                w: x,
                h: height,
            },
        );
        Ok(Self {
            width: x,
            height,
            layers,
        })
    }
    fn svg(&self) -> String {
        let body = self
            .layers
            .iter()
            .map(|l| {
                format!(
                    r#"<g transform="translate({} {})"><title>{}</title>{}</g>"#,
                    l.x,
                    l.y,
                    escape(&l.name),
                    l.body
                )
            })
            .collect::<String>();
        document(self.width, self.height, &body)
    }
    fn export(&self, kind: &str) -> Result<Vec<u8>> {
        let svg = self.svg();
        if kind == "svg" {
            return Ok(svg.into_bytes());
        }
        let mut opts = usvg::Options::default();
        opts.fontdb_mut()
            .load_font_data(epaint_default_fonts::HACK_REGULAR.to_vec());
        opts.image_href_resolver.resolve_string = Box::new(|_, _| None);
        let render = |svg: &str, w: u32, h: u32, scale: f32| -> Result<Vec<u8>> {
            let tree = usvg::Tree::from_str(svg, &opts).map_err(message)?;
            let mut pix = tiny_skia::Pixmap::new(w, h).ok_or("Invalid export size")?;
            resvg::render(
                &tree,
                tiny_skia::Transform::from_scale(scale, scale),
                &mut pix.as_mut(),
            );
            pix.encode_png().map_err(message)
        };
        let merged = render(&svg, self.width, self.height, 1.0)?;
        if kind == "png" {
            return Ok(merged);
        }
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let mut add = |name: &str, data: &[u8]| -> Result<()> {
            zip.start_file(
                name,
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored),
            )
            .map_err(message)?;
            zip.write_all(data).map_err(message)
        };
        add("mimetype", b"image/openraster")?;
        add("mergedimage.png", &merged)?;
        let scale = 256.0 / self.width.max(self.height) as f32;
        add(
            "Thumbnails/thumbnail.png",
            &render(
                &svg,
                (self.width as f32 * scale).ceil() as u32,
                (self.height as f32 * scale).ceil() as u32,
                scale,
            )?,
        )?;
        let mut stack = format!(
            r#"<image version="0.0.3" w="{}" h="{}" name="Lineup"><stack>"#,
            self.width, self.height
        );
        for (i, l) in self.layers.iter().enumerate().rev() {
            let src = format!("data/layer{i}.png");
            add(&src, &render(&document(l.w, l.h, &l.body), l.w, l.h, 1.0)?)?;
            stack.push_str(&format!(
                r#"<layer name="{}" src="{src}" x="{}" y="{}" composite-op="svg:src-over"/>"#,
                escape(&l.name),
                l.x,
                l.y
            ));
        }
        stack.push_str("</stack></image>");
        add("stack.xml", stack.as_bytes())?;
        Ok(zip.finish().map_err(message)?.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn project_restores_sources_order_height_selection_zoom_and_rotation() {
        let ctx = egui::Context::default();
        let mut lineup = Lineup::default();
        let data = include_bytes!("../../../../assets/models/test/two_materials.glb");
        let mut model =
            Lineup::decode_item(&ctx, "модель".into(), "glb".into(), data.to_vec(), 37.0).unwrap();
        model.height = 112.5;
        lineup.add(model);
        lineup.preset(&ctx, &houdon_i18n::Localizer::new(Default::default()), 12);
        lineup.zoom_steps = 2;
        lineup.title = "Project X".into();
        lineup.subtitle = "2026".into();
        lineup.items[1].style.fill = Some([210, 43, 76]);
        lineup.items[1].style.outline = [33, 24, 65];
        lineup.items[1].style.thickness = 1.5;
        lineup.items[1].style.note = "Команда А".into();
        lineup.items[1].style.offset = -120.0;
        lineup.items[1].style.depth = -1;
        let bytes = lineup.project().unwrap();
        let mut loaded = Lineup::default();
        loaded.restore(&ctx, &bytes).unwrap();
        assert_eq!(loaded.project().unwrap(), bytes);
        assert!(loaded.restore(&ctx, b"{}").is_err());
        assert_eq!(loaded.project().unwrap(), bytes);
        assert!(matches!(
            loaded.items[0].shape,
            Shape::Model { angle: 37.0, .. }
        ));
    }

    #[test]
    fn ora_contains_transparent_layers_and_matches_png_export() {
        let ctx = egui::Context::default();
        let mut lineup = Lineup::default();
        let mut red = tiny_skia::Pixmap::new(4, 4).unwrap();
        red.fill(tiny_skia::Color::from_rgba8(255, 0, 0, 255));
        lineup.add(
            Lineup::decode_item(
                &ctx,
                "A & B".into(),
                "png".into(),
                red.encode_png().unwrap(),
                0.0,
            )
            .unwrap(),
        );
        lineup.preset(&ctx, &houdon_i18n::Localizer::new(Default::default()), 12);
        let chart = Chart::new(&lineup).unwrap();
        let svg = chart.svg();
        assert!(
            svg.contains("data:image/png;base64,") && svg.contains("data:image/svg+xml;base64,")
        );
        let png = chart.export("png").unwrap();
        let merged = tiny_skia::Pixmap::decode_png(&png).unwrap();
        assert!(
            merged
                .pixels()
                .iter()
                .any(|p| p.red() == 255 && p.green() == 0)
        );
        assert!(
            merged
                .pixels()
                .iter()
                .any(|p| p.red() == 203 && p.blue() == 237)
        );
        let ora = chart.export("ora").unwrap();
        let mut archive = zip::ZipArchive::new(Cursor::new(ora)).unwrap();
        assert_eq!(archive.by_index(0).unwrap().name(), "mimetype");
        let mut buffer = Vec::new();
        archive
            .by_name("mergedimage.png")
            .unwrap()
            .read_to_end(&mut buffer)
            .unwrap();
        assert_eq!(buffer, png);
        buffer.clear();
        archive
            .by_name("data/layer2.png")
            .unwrap()
            .read_to_end(&mut buffer)
            .unwrap();
        assert!(
            tiny_skia::Pixmap::decode_png(&buffer)
                .unwrap()
                .pixels()
                .iter()
                .any(|p| p.alpha() == 0)
        );
        let mut xml = String::new();
        archive
            .by_name("stack.xml")
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        assert!(xml.contains("A &amp; B"));
        assert_eq!(xml.matches("<layer ").count(), 3);
    }
    #[test]
    fn paint_and_labels_survive_coincident_placements() {
        let ctx = egui::Context::default();
        let mut lineup = Lineup::default();
        let tr = houdon_i18n::Localizer::new(Default::default());
        for _ in 0..2 {
            lineup.preset(&ctx, &tr, 2);
        }
        let (slots, _) = placement(&lineup.items);
        lineup.items[1].style.offset = -slots[1].1;
        lineup.items[1].style.depth = -1;
        lineup.items[1].style.fill = Some([240, 55, 80]);
        lineup.items[1].style.outline = [38, 100, 210];
        lineup.items[1].style.thickness = 1.5;
        let (slots, _) = placement(&lineup.items);
        assert_eq!(slots[0].0, 1);
        assert_eq!(caption_rows(&lineup.items, &slots, 4.0, 10.0).1, 2);
        let svg = lineup.items[1].artwork().unwrap();
        let image = super::super::svg_image(&svg).unwrap();
        for rgb in [[240, 55, 80], [38, 100, 210]] {
            assert!(
                image
                    .pixels
                    .iter()
                    .any(|p| p.to_srgba_unmultiplied()[..3] == rgb)
            );
        }
    }
}
