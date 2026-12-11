use egui::{Color32, TextureHandle};
use houdon_core::model::Model;
use houdon_i18n::Localizer;

const PRESETS: &[(&str, f32, &[u8])] = &[
    (
        "lineup-child",
        120.0,
        include_bytes!("lineup_assets/child.svg"),
    ),
    (
        "lineup-teen",
        150.0,
        include_bytes!("lineup_assets/teen.svg"),
    ),
    (
        "lineup-adult",
        170.0,
        include_bytes!("lineup_assets/adult.svg"),
    ),
    (
        "lineup-tall",
        190.0,
        include_bytes!("lineup_assets/tall.svg"),
    ),
    (
        "lineup-chair",
        85.0,
        include_bytes!("lineup_assets/chair.svg"),
    ),
    (
        "lineup-desk",
        75.0,
        include_bytes!("lineup_assets/desk.svg"),
    ),
    (
        "lineup-door",
        200.0,
        include_bytes!("lineup_assets/door.svg"),
    ),
    (
        "lineup-bike",
        105.0,
        include_bytes!("lineup_assets/bike.svg"),
    ),
    (
        "lineup-tree",
        600.0,
        include_bytes!("lineup_assets/tree.svg"),
    ),
    (
        "lineup-beetle",
        1.0,
        include_bytes!("lineup_assets/beetle.svg"),
    ),
    ("lineup-car", 145.0, include_bytes!("lineup_assets/car.svg")),
    (
        "lineup-house",
        650.0,
        include_bytes!("lineup_assets/house.svg"),
    ),
];

enum Shape {
    Image(TextureHandle),
    Model {
        model: Box<Model>,
        angle: f32,
        texture: TextureHandle,
    },
}

struct Item {
    name: String,
    height: f32,
    shape: Shape,
}

impl Item {
    fn texture(&self) -> &TextureHandle {
        match &self.shape {
            Shape::Image(t) | Shape::Model { texture: t, .. } => t,
        }
    }
}

#[cfg(target_arch = "wasm32")]
type ImportedFile = (String, Result<Vec<u8>, String>);

#[derive(Default)]
pub struct Lineup {
    items: Vec<Item>,
    initialized: bool,
    selection: usize,
    error: String,
    #[cfg(target_arch = "wasm32")]
    pending: std::rc::Rc<std::cell::RefCell<Vec<ImportedFile>>>,
}

fn svg_image(bytes: &[u8]) -> Result<egui::ColorImage, String> {
    let tree =
        resvg::usvg::Tree::from_data(bytes, &Default::default()).map_err(|e| e.to_string())?;
    let size = tree.size();
    let scale = 768.0 / size.width().max(size.height());
    let mut surface = resvg::tiny_skia::Pixmap::new(
        (size.width() * scale).round().max(1.0) as u32,
        (size.height() * scale).round().max(1.0) as u32,
    )
    .ok_or("Invalid SVG size")?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut surface.as_mut(),
    );
    Ok(egui::ColorImage::from_rgba_premultiplied(
        [surface.width() as usize, surface.height() as usize],
        surface.data(),
    ))
}

// Render an orthographic silhouette into a cached texture when its angle changes.
fn projection(model: &Model, degrees: f32) -> Result<egui::ColorImage, String> {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let points: Vec<_> = model
        .vertices
        .iter()
        .map(|v| {
            let [x, y, z] = v.position;
            (x * cos + z * sin, y)
        })
        .collect();
    let left = points.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
    let right = points.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max);
    let top = model.bounds.max.y;
    let height = top - model.bounds.min.y;
    let width = right - left;
    if !height.is_finite() || height <= 0.0 || !width.is_finite() {
        return Err("Invalid model dimensions".into());
    }
    let scale = 768.0 / width.max(height);
    let mut surface = resvg::tiny_skia::Pixmap::new(
        (width * scale).ceil().max(1.0) as u32,
        (height * scale).ceil().max(1.0) as u32,
    )
    .ok_or("Invalid model size")?;
    let mut paint = resvg::tiny_skia::Paint::default();
    paint.set_color_rgba8(203, 197, 237, 255);
    for tri in model.indices.as_chunks::<3>().0 {
        let mut path = resvg::tiny_skia::PathBuilder::new();
        for (i, &index) in tri.iter().enumerate() {
            let (x, y) = points[index as usize];
            let xy = ((x - left) * scale, (top - y) * scale);
            if i == 0 {
                path.move_to(xy.0, xy.1)
            } else {
                path.line_to(xy.0, xy.1)
            }
        }
        path.close();
        if let Some(path) = path.finish() {
            surface.fill_path(
                &path,
                &paint,
                resvg::tiny_skia::FillRule::Winding,
                Default::default(),
                None,
            );
        }
    }
    Ok(egui::ColorImage::from_rgba_premultiplied(
        [surface.width() as usize, surface.height() as usize],
        surface.data(),
    ))
}

impl Lineup {
    fn add(&mut self, item: Item) {
        self.selection = self.items.len();
        self.items.push(item);
        self.error.clear();
    }

    fn preset(&mut self, ctx: &egui::Context, tr: &Localizer, index: usize) {
        let (key, height, data) = PRESETS[index];
        match svg_image(data) {
            Ok(image) => self.add(Item {
                name: tr.tr(key),
                height,
                shape: Shape::Image(ctx.load_texture(key, image, Default::default())),
            }),
            Err(err) => self.error = err,
        }
    }

    fn import(&mut self, ctx: &egui::Context, name: String, data: Result<Vec<u8>, String>) {
        let result = data.and_then(|bytes| {
            let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
            let (shape, height) = match ext.as_str() {
                "glb" => {
                    let model = Model::from_gltf_slice(&name, &bytes).map_err(|e| e.to_string())?;
                    let image = projection(&model, 0.0)?;
                    let height = (model.bounds.max.y - model.bounds.min.y) * 100.0;
                    (
                        Shape::Model {
                            model: Box::new(model),
                            angle: 0.0,
                            texture: ctx.load_texture(&name, image, Default::default()),
                        },
                        height,
                    )
                }
                "png" | "svg" => {
                    let image = if ext == "svg" {
                        svg_image(&bytes)?
                    } else {
                        let img =
                            image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
                                .map_err(|e| e.to_string())?
                                .into_rgba8();
                        egui::ColorImage::from_rgba_unmultiplied(
                            [img.width() as usize, img.height() as usize],
                            &img,
                        )
                    };
                    (
                        Shape::Image(ctx.load_texture(&name, image, Default::default())),
                        100.0,
                    )
                }
                _ => return Err("SVG / PNG / GLB".into()),
            };
            Ok(Item {
                name,
                height,
                shape,
            })
        });
        match result {
            Ok(item) => self.add(item),
            Err(err) => self.error = err,
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn pick(&mut self, ctx: &egui::Context) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Lineup", &["svg", "png", "glb"])
            .pick_file()
        {
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            self.import(ctx, name, std::fs::read(path).map_err(|e| e.to_string()));
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn pick(&mut self, ctx: &egui::Context) {
        let pending = self.pending.clone();
        let ctx = ctx.clone();
        wasm_bindgen_futures::spawn_local(async move {
            match crate::studio::scene_files::web::pick_bytes(".svg,.png,.glb", true).await {
                Ok(files) => pending.borrow_mut().extend(files),
                Err(err) => pending
                    .borrow_mut()
                    .push((String::new(), Err(format!("{err:?}")))),
            }
            ctx.request_repaint();
        });
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, tr: &Localizer) {
        if !self.initialized {
            self.preset(ui.ctx(), tr, 2);
            self.preset(ui.ctx(), tr, 6);
            self.initialized = true;
        }
        #[cfg(target_arch = "wasm32")]
        {
            let files = std::mem::take(&mut *self.pending.borrow_mut());
            for (name, data) in files {
                self.import(ui.ctx(), name, data);
            }
        }
        egui::CentralPanel::default_margins().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.menu_button(tr.tr("lineup-add"), |ui| {
                    for (i, (key, ..)) in PRESETS.iter().enumerate() {
                        if ui.button(tr.tr(key)).clicked() {
                            self.preset(ui.ctx(), tr, i);
                            ui.close();
                        }
                    }
                });
                if ui.button(tr.tr("lineup-import")).clicked() {
                    self.pick(ui.ctx());
                }
            });
            if !self.error.is_empty() {
                ui.colored_label(Color32::LIGHT_RED, &self.error);
            }
            if let Some(item) = self.items.get_mut(self.selection) {
                ui.horizontal_wrapped(|ui| {
                    ui.text_edit_singleline(&mut item.name);
                    ui.label(tr.tr("lineup-height"));
                    ui.add(
                        egui::DragValue::new(&mut item.height)
                            .speed(0.1)
                            .range(0.01..=1_000_000.0),
                    );
                    if let Shape::Model {
                        model,
                        angle,
                        texture,
                    } = &mut item.shape
                    {
                        ui.label(tr.tr("lineup-turn"));
                        if ui.add(egui::DragValue::new(angle).suffix("°")).changed()
                            && let Ok(image) = projection(model, *angle)
                        {
                            texture.set(image, Default::default());
                        }
                    }
                });
                if ui.button(tr.tr("lineup-remove")).clicked() {
                    self.items.remove(self.selection);
                    self.selection = self.selection.min(self.items.len().saturating_sub(1));
                }
            }
            ui.separator();
            let available = ui.available_size();
            let highest = self.items.iter().map(|i| i.height).fold(0.01, f32::max);
            let scale = (available.y - 45.0).max(1.0) / highest;
            egui::ScrollArea::horizontal().show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (index, item) in self.items.iter().enumerate() {
                        let h = item.height * scale;
                        let size = item.texture().size_vec2();
                        let w = h * size.x / size.y;
                        let (rect, response) = ui.allocate_exact_size(
                            egui::vec2(w.max(105.0), available.y.max(1.0)),
                            egui::Sense::click(),
                        );
                        let ground = rect.bottom() - 33.0;
                        let image = egui::Rect::from_min_size(
                            egui::pos2(rect.center().x - w / 2.0, ground - h),
                            egui::vec2(w, h),
                        );
                        let painter = ui.painter_at(rect);
                        painter.image(
                            item.texture().id(),
                            image,
                            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                            Color32::WHITE,
                        );
                        let color = if index == self.selection {
                            ui.visuals().selection.stroke.color
                        } else {
                            ui.visuals().text_color()
                        };
                        painter.hline(rect.x_range(), ground, egui::Stroke::new(1.0, color));
                        painter.text(
                            egui::pos2(rect.center().x, ground + 3.0),
                            egui::Align2::CENTER_TOP,
                            format!("{} · {} cm", item.name, item.height),
                            egui::FontId::proportional(13.0),
                            color,
                        );
                        if response.clicked() {
                            self.selection = index;
                        }
                    }
                });
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preset_has_visible_geometry_and_a_positive_height() {
        for &(name, height, svg) in PRESETS {
            let image = svg_image(svg).unwrap();
            assert!(
                height > 0.0 && image.pixels.iter().any(|pixel| pixel.a() > 0),
                "{name}"
            );
        }
    }
}
