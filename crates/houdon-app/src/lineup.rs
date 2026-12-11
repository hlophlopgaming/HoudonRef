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
    thumbnails: Vec<TextureHandle>,
    zoom_steps: i8,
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
        let narrow = ui.available_width() < 740.0;
        if !narrow {
            egui::Panel::right("lineup_tools")
                .default_size(245.0)
                .resizable(true)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| self.tools(ui, tr));
                });
        }
        egui::CentralPanel::default_margins().show(ui, |ui| {
            if narrow {
                ui.menu_button(tr.tr("lineup-tools"), |ui| {
                    ui.set_width(245.0);
                    egui::ScrollArea::vertical()
                        .max_height(ui.ctx().content_rect().height() * 0.6)
                        .show(ui, |ui| self.tools(ui, tr));
                });
            }
            ui.horizontal_wrapped(|ui| {
                ui.heading(tr.tr("section-lineup"));
                if ui
                    .add_enabled(self.zoom_steps > -6, egui::Button::new("−"))
                    .clicked()
                {
                    self.zoom_steps -= 1;
                }
                if ui
                    .add_enabled(self.zoom_steps < 12, egui::Button::new("+"))
                    .clicked()
                {
                    self.zoom_steps += 1;
                }
                if ui.button(tr.tr("lineup-fit")).clicked() {
                    self.zoom_steps = 0;
                }
            });
            self.chart(ui, tr);
        });
    }

    fn tools(&mut self, ui: &mut egui::Ui, tr: &Localizer) {
        ui.heading(tr.tr("lineup-add"));
        if self.thumbnails.is_empty() {
            for (key, _, svg) in PRESETS {
                if let Ok(image) = svg_image(svg) {
                    self.thumbnails
                        .push(ui.ctx().load_texture(*key, image, Default::default()));
                }
            }
        }
        egui::Grid::new("lineup_library")
            .num_columns(2)
            .show(ui, |ui| {
                for (index, (key, ..)) in PRESETS.iter().enumerate() {
                    let name = tr.tr(key);
                    let button = if let Some(texture) = self.thumbnails.get(index) {
                        let size = texture.size_vec2();
                        let icon =
                            egui::Image::new((texture.id(), size * (24.0 / size.max_elem())));
                        egui::Button::image_and_text(icon, name)
                    } else {
                        egui::Button::new(name)
                    };
                    if ui.add(button).clicked() {
                        self.preset(ui.ctx(), tr, index);
                    }
                    if index % 2 == 1 {
                        ui.end_row();
                    }
                }
            });
        if ui.button(tr.tr("lineup-import")).clicked() {
            self.pick(ui.ctx());
        }
        if !self.error.is_empty() {
            ui.colored_label(Color32::LIGHT_RED, &self.error);
        }
        ui.separator();
        ui.heading(tr.tr("lineup-objects"));
        for (index, item) in self.items.iter().enumerate() {
            if ui
                .selectable_label(
                    index == self.selection,
                    format!("{} · {} cm", item.name, item.height),
                )
                .clicked()
            {
                self.selection = index;
            }
        }
        if let Some(item) = self.items.get_mut(self.selection) {
            ui.separator();
            ui.label(tr.tr("lineup-name"));
            ui.text_edit_singleline(&mut item.name);
            ui.horizontal(|ui| {
                ui.label(tr.tr("lineup-height"));
                ui.add(
                    egui::DragValue::new(&mut item.height)
                        .speed(0.1)
                        .range(0.01..=1_000_000.0),
                );
            });
            if let Shape::Model {
                model,
                angle,
                texture,
            } = &mut item.shape
            {
                ui.label(tr.tr("lineup-turn"));
                if ui
                    .add(egui::Slider::new(angle, -180.0..=180.0).suffix("°"))
                    .changed()
                    && let Ok(image) = projection(model, *angle)
                {
                    texture.set(image, Default::default());
                }
            }
            ui.horizontal_wrapped(|ui| {
                for (offset, arrow) in [(-1, "←"), (1, "→")] {
                    let next = self
                        .selection
                        .checked_add_signed(offset)
                        .filter(|i| *i < self.items.len());
                    if ui
                        .add_enabled(next.is_some(), egui::Button::new(arrow))
                        .clicked()
                        && let Some(next) = next
                    {
                        self.items.swap(self.selection, next);
                        self.selection = next;
                    }
                }
                if ui.button(tr.tr("lineup-remove")).clicked() {
                    self.items.remove(self.selection);
                    self.selection = self.selection.min(self.items.len().saturating_sub(1));
                }
            });
        }
    }

    fn chart(&mut self, ui: &mut egui::Ui, tr: &Localizer) {
        if self.items.is_empty() {
            ui.label(tr.tr("lineup-empty"));
            return;
        }
        let available = ui.available_size();
        let highest = self.items.iter().map(|i| i.height).fold(0.01, f32::max);
        let width_cm = |item: &Item| {
            let s = item.texture().size_vec2();
            item.height * s.x / s.y
        };
        let columns = |scale: f32| {
            self.items
                .iter()
                .map(|i| (width_cm(i) * scale).max(85.0) + 12.0)
                .sum::<f32>()
        };
        let mut hi = (available.y - 84.0).max(1.0) / highest;
        let mut lo = 0.0;
        // Keep labels selectable when the lineup is too long to fit even at minimum width.
        if columns(0.0) < available.x - 58.0 {
            for _ in 0..20 {
                let mid = (lo + hi) * 0.5;
                if columns(mid) > available.x - 58.0 {
                    hi = mid
                } else {
                    lo = mid
                }
            }
        }
        let scale = hi * 1.35_f32.powi(i32::from(self.zoom_steps));
        let height = (available.y - 16.0).max(highest * scale + 64.0).max(65.0);
        let width = (available.x - 16.0).max(58.0 + columns(scale));
        egui::ScrollArea::both().show(ui, |ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
            let p = ui.painter_at(rect);
            let ground = rect.bottom() - 35.0;
            let unit = 10.0_f32.powf((52.0 / scale).log10().floor());
            let tick = [1.0, 2.0, 5.0, 10.0]
                .into_iter()
                .map(|n| n * unit)
                .find(|s| s * scale >= 48.0)
                .unwrap_or(unit * 10.0);
            let mut y = ground;
            let mut tick_index = 0;
            while y >= rect.top() + 8.0 {
                p.hline(
                    rect.x_range(),
                    y,
                    egui::Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color),
                );
                p.text(
                    egui::pos2(rect.left() + 2.0, y - 1.0),
                    egui::Align2::LEFT_BOTTOM,
                    format!("{} cm", (tick_index as f32 * tick * 100.0).round() / 100.0),
                    egui::FontId::proportional(11.0),
                    ui.visuals().weak_text_color(),
                );
                tick_index += 1;
                y = ground - tick_index as f32 * tick * scale;
            }
            let mut left = rect.left() + 58.0;
            let mut drop_x = None;
            let mut centers = Vec::new();
            for (i, item) in self.items.iter().enumerate() {
                let w = width_cm(item) * scale;
                let slot = w.max(85.0) + 12.0;
                let center = left + slot * 0.5;
                let h = item.height * scale;
                let image = egui::Rect::from_min_size(
                    egui::pos2(center - w / 2.0, ground - h),
                    egui::vec2(w, h),
                );
                let hit = egui::Rect::from_min_max(
                    egui::pos2(left, ground - h.max(20.0)),
                    egui::pos2(left + slot, rect.bottom()),
                );
                centers.push(center);
                let response = ui
                    .interact(hit, ui.scope_id().with(i), egui::Sense::click_and_drag())
                    .on_hover_cursor(egui::CursorIcon::Grab);
                if response.drag_started() {
                    self.selection = i;
                }
                if response.drag_stopped()
                    && let Some(pos) = response.interact_pointer_pos()
                {
                    drop_x = Some((i, pos.x));
                }
                if response.clicked() {
                    self.selection = i;
                }
                if i == self.selection || response.hovered() {
                    p.rect_filled(
                        hit,
                        4.0,
                        ui.visuals().selection.bg_fill.gamma_multiply(0.35),
                    );
                }
                p.image(
                    item.texture().id(),
                    image,
                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
                let labels = p.with_clip_rect(hit.intersect(p.clip_rect()));
                labels.text(
                    egui::pos2(center, ground + 2.0),
                    egui::Align2::CENTER_TOP,
                    &item.name,
                    egui::FontId::proportional(13.0),
                    ui.visuals().text_color(),
                );
                labels.text(
                    egui::pos2(center, ground + 17.0),
                    egui::Align2::CENTER_TOP,
                    format!("{} cm", item.height),
                    egui::FontId::proportional(11.0),
                    ui.visuals().weak_text_color(),
                );
                left += slot;
            }
            if let Some((from, x)) = drop_x
                && let Some((to, _)) = centers
                    .iter()
                    .enumerate()
                    .min_by(|(_, a), (_, b)| ((*a - x).abs()).total_cmp(&(*b - x).abs()))
                && from != to
            {
                let item = self.items.remove(from);
                self.items.insert(to, item);
                self.selection = to;
            }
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
    #[test]
    fn adding_from_library_updates_chart_and_compact_view_keeps_controls() {
        let ctx = egui::Context::default();
        let tr = Localizer::new(houdon_i18n::Language::English);
        let mut lineup = Lineup::default();
        let mut frame = |width, events| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 700.0),
                )),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| lineup.ui(ui, &tr));
            output.textures_delta.clear();
            output
        };
        fn label(output: &egui::FullOutput, text: &str) -> egui::Pos2 {
            output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == text => {
                        Some(t.pos + t.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {text}"))
        }
        frame(1100.0, vec![]);
        let pos = label(&frame(1100.0, vec![]), "Tree");
        for pressed in [true, false] {
            frame(
                1100.0,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
        label(&frame(1100.0, vec![]), "Tree · 600 cm");
        label(&frame(420.0, vec![]), "Objects and settings");
        assert_eq!(lineup.items.len(), 3);
    }
}
