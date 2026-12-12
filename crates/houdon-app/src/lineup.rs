mod appearance;
mod exchange;
mod shortcuts;
use appearance::{Appearance, caption_rows, placement};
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
    (
        "lineup-palm",
        800.0,
        include_bytes!("lineup_assets/palm.svg"),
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
    style: Appearance,
    format: String,
    source: Vec<u8>,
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
enum ToolTab {
    #[default]
    Library,
    Object,
    Composition,
}

#[derive(Default)]
pub struct Lineup {
    items: Vec<Item>,
    tab: ToolTab,
    compact_open: bool,
    help: bool,
    preset_cursor: usize,
    focus_field: Option<egui::Key>,
    initialized: bool,
    title: String,
    subtitle: String,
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

fn focus_edit(request: &mut Option<egui::Key>, key: egui::Key, response: egui::Response) {
    if *request == Some(key) {
        response.request_focus();
        response.scroll_to_me(None);
        *request = None;
    }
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
                format: "svg".into(),
                source: data.to_vec(),
                style: Default::default(),
                name: tr.tr(key),
                height,
                shape: Shape::Image(ctx.load_texture(key, image, Default::default())),
            }),
            Err(err) => self.error = err,
        }
    }

    fn import(&mut self, ctx: &egui::Context, name: String, data: Result<Vec<u8>, String>) {
        let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        if ext == "lineup" {
            match data.and_then(|bytes| self.restore(ctx, &bytes)) {
                Ok(()) => self.error.clear(),
                Err(error) => self.error = error,
            }
            return;
        }
        match data.and_then(|bytes| Self::decode_item(ctx, name, ext, bytes, 0.0)) {
            Ok(item) => self.add(item),
            Err(error) => self.error = error,
        }
    }

    fn decode_item(
        ctx: &egui::Context,
        name: String,
        ext: String,
        bytes: Vec<u8>,
        angle: f32,
    ) -> Result<Item, String> {
        let (shape, height) = match ext.as_str() {
            "glb" => {
                let model = Model::from_gltf_slice(&name, &bytes).map_err(|e| e.to_string())?;
                let image = projection(&model, angle)?;
                let height = (model.bounds.max.y - model.bounds.min.y) * 100.0;
                (
                    Shape::Model {
                        model: Box::new(model),
                        angle,
                        texture: ctx.load_texture(&name, image, Default::default()),
                    },
                    height,
                )
            }
            "png" | "svg" => {
                let image = if ext == "svg" {
                    svg_image(&bytes)?
                } else {
                    let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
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
            style: Default::default(),
            name,
            height,
            shape,
            format: ext,
            source: bytes,
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn pick(&mut self, ctx: &egui::Context, project: bool) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter(
                "Lineup",
                if project {
                    &["lineup"][..]
                } else {
                    &["svg", "png", "glb"][..]
                },
            )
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
    fn pick(&mut self, ctx: &egui::Context, project: bool) {
        let pending = self.pending.clone();
        let ctx = ctx.clone();
        wasm_bindgen_futures::spawn_local(async move {
            match crate::studio::scene_files::web::pick_bytes(
                if project { ".lineup" } else { ".svg,.png,.glb" },
                !project,
            )
            .await
            {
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
        self.shortcuts(ui.ctx(), tr);
        egui::Window::new(tr.tr("lineup-shortcuts"))
            .open(&mut self.help)
            .vscroll(true)
            .show(ui.ctx(), |ui| {
                ui.label(tr.tr("lineup-keys"));
            });
        let narrow = ui.available_width() < 740.0;
        if narrow {
            let height = if self.compact_open {
                (ui.available_height() * 0.42).clamp(80.0, 340.0)
            } else {
                45.0
            };
            egui::Panel::bottom("lineup_drawer")
                .exact_size(height)
                .show(ui, |ui| self.tools(ui, tr, true));
        } else {
            egui::Panel::right("lineup_tools")
                .default_size(320.0)
                .size_range(280.0..=430.0)
                .resizable(true)
                .show(ui, |ui| self.tools(ui, tr, false));
        }
        egui::CentralPanel::default_margins().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button("F1  ?")
                    .on_hover_text(tr.tr("lineup-shortcuts"))
                    .clicked()
                {
                    self.help = !self.help;
                }
                ui.heading(tr.tr("section-lineup"));
                ui.menu_button(tr.tr("lineup-file"), |ui| {
                    if ui.button(tr.tr("lineup-open")).clicked() {
                        self.pick(ui.ctx(), true);
                        ui.close();
                    }
                    if ui.button(tr.tr("lineup-save")).clicked() {
                        self.save("lineup");
                        ui.close();
                    }
                });
                ui.menu_button(tr.tr("lineup-export"), |ui| {
                    for kind in ["PNG", "SVG", "ORA"] {
                        if ui
                            .add_enabled(!self.items.is_empty(), egui::Button::new(kind))
                            .clicked()
                        {
                            self.save(&kind.to_ascii_lowercase());
                            ui.close();
                        }
                    }
                });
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
            if !self.error.is_empty() {
                ui.colored_label(ui.visuals().error_fg_color, &self.error);
            }
            if !self.title.is_empty() {
                ui.heading(&self.title);
            }
            if !self.subtitle.is_empty() {
                ui.weak(&self.subtitle);
            }
            self.chart(ui, tr);
        });
    }

    fn tools(&mut self, ui: &mut egui::Ui, tr: &Localizer, compact: bool) {
        ui.spacing_mut().item_spacing = egui::vec2(6.0, 7.0);
        ui.horizontal(|ui| {
            for (tab, key) in [
                (ToolTab::Library, "lineup-library"),
                (ToolTab::Object, "lineup-object"),
                (ToolTab::Composition, "lineup-composition"),
            ] {
                let active = self.tab == tab && (!compact || self.compact_open);
                if ui
                    .add(
                        egui::Button::selectable(active, tr.tr(key))
                            .min_size(egui::vec2(0.0, 28.0)),
                    )
                    .clicked()
                {
                    self.tab = tab;
                    self.compact_open = !active;
                }
            }
        });
        if compact && !self.compact_open {
            return;
        }
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt(("lineup_panel", self.tab))
            .show(ui, |ui| match self.tab {
                ToolTab::Library => self.library(ui, tr),
                ToolTab::Object => self.inspector(ui, tr),
                ToolTab::Composition => {
                    ui.label(tr.tr("lineup-title"));
                    focus_edit(
                        &mut self.focus_field,
                        egui::Key::T,
                        ui.text_edit_singleline(&mut self.title),
                    );
                    ui.label(tr.tr("lineup-subtitle"));
                    focus_edit(
                        &mut self.focus_field,
                        egui::Key::Y,
                        ui.text_edit_singleline(&mut self.subtitle),
                    );
                }
            });
    }

    fn library(&mut self, ui: &mut egui::Ui, tr: &Localizer) {
        if ui
            .add_sized(
                [ui.available_width(), 32.0],
                egui::Button::new(tr.tr("lineup-import")),
            )
            .clicked()
        {
            self.pick(ui.ctx(), false);
        }
        ui.add_space(3.0);
        if self.thumbnails.is_empty() {
            for (key, _, svg) in PRESETS {
                if let Ok(image) = svg_image(svg) {
                    self.thumbnails
                        .push(ui.ctx().load_texture(*key, image, Default::default()));
                }
            }
        }
        let tile_width = ((ui.available_width() - 12.0) * 0.5).max(65.0);
        for (group, indices) in [
            ("lineup-people", &[0, 1, 2, 3][..]),
            ("lineup-nature", &[8, 9, 12][..]),
            ("lineup-props", &[4, 5, 6, 7, 10, 11][..]),
        ] {
            ui.add_space(3.0);
            ui.strong(tr.tr(group));
            egui::Grid::new(("lineup_library", group))
                .num_columns(2)
                .show(ui, |ui| {
                    for (column, &index) in indices.iter().enumerate() {
                        let (key, ..) = PRESETS[index];
                        let name = tr.tr(key);
                        let button = if let Some(texture) = self.thumbnails.get(index) {
                            let size = texture.size_vec2();
                            let icon =
                                egui::Image::new((texture.id(), size * (29.0 / size.max_elem())));
                            egui::Button::image_and_text(icon, name)
                        } else {
                            egui::Button::new(name)
                        };
                        if ui
                            .add_sized(
                                [tile_width, 42.0],
                                button.selected(index == self.preset_cursor),
                            )
                            .on_hover_text(format!("{} cm", PRESETS[index].1))
                            .clicked()
                        {
                            self.preset_cursor = index;
                            self.preset(ui.ctx(), tr, index);
                        }
                        if column % 2 == 1 {
                            ui.end_row();
                        }
                    }
                });
        }
    }

    fn inspector(&mut self, ui: &mut egui::Ui, tr: &Localizer) {
        let Some(selected) = self.items.get(self.selection) else {
            if ui.button(tr.tr("lineup-add")).clicked() {
                self.tab = ToolTab::Library;
            }
            return;
        };
        ui.label(tr.tr("lineup-objects"));
        egui::ComboBox::from_id_salt("lineup_object_picker")
            .width(ui.available_width() - 8.0)
            .selected_text(format!("{} · {} cm", selected.name, selected.height))
            .show_ui(ui, |ui| {
                for (i, item) in self.items.iter().enumerate() {
                    ui.selectable_value(
                        &mut self.selection,
                        i,
                        format!("{} · {} cm", item.name, item.height),
                    );
                }
            });
        let front = self.items.iter().map(|i| i.style.depth).max().unwrap_or(0);
        let back = self.items.iter().map(|i| i.style.depth).min().unwrap_or(0);
        if let Some(item) = self.items.get_mut(self.selection) {
            ui.separator();
            ui.label(tr.tr("lineup-name"));
            focus_edit(
                &mut self.focus_field,
                egui::Key::N,
                ui.text_edit_singleline(&mut item.name),
            );
            ui.horizontal(|ui| {
                ui.label(tr.tr("lineup-height"));
                ui.add(
                    egui::DragValue::new(&mut item.height)
                        .speed(0.1)
                        .range(0.01..=1_000_000.0),
                );
            });
            focus_edit(
                &mut self.focus_field,
                egui::Key::M,
                ui.add(
                    egui::TextEdit::singleline(&mut item.style.note)
                        .hint_text(tr.tr("lineup-note")),
                ),
            );
            if item.format == "svg" {
                egui::CollapsingHeader::new(tr.tr("lineup-paint"))
                    .default_open(true)
                    .show(ui, |ui| {
                        let mut fill = item.style.fill.unwrap_or([203, 197, 237]);
                        let mut changed = false;
                        ui.horizontal(|ui| {
                            ui.label(tr.tr("lineup-fill"));
                            if ui.color_edit_button_srgb(&mut fill).changed() {
                                item.style.fill = Some(fill);
                                changed = true;
                            }
                            if ui.small_button(tr.tr("lineup-original")).clicked() {
                                item.style.fill = None;
                                changed = true;
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label(tr.tr("lineup-stroke"));
                            changed |= ui.color_edit_button_srgb(&mut item.style.outline).changed();
                        });
                        changed |= ui
                            .add(
                                egui::Slider::new(&mut item.style.thickness, 0.0..=5.0)
                                    .suffix("%")
                                    .text(tr.tr("lineup-thickness")),
                            )
                            .changed();
                        if changed && let Err(error) = item.repaint_svg() {
                            self.error = error;
                        }
                    });
            }
            ui.separator();
            ui.strong(tr.tr("lineup-position"));
            ui.horizontal(|ui| {
                ui.label(tr.tr("lineup-offset"));
                ui.add(
                    egui::DragValue::new(&mut item.style.offset)
                        .speed(0.5)
                        .suffix(" cm")
                        .range(-1000000.0..=1000000.0),
                );
            });
            ui.horizontal_wrapped(|ui| {
                if ui.button(tr.tr("lineup-front")).clicked() {
                    item.style.depth = front.saturating_add(1);
                }
                if ui.button(tr.tr("lineup-back")).clicked() {
                    item.style.depth = back.saturating_sub(1);
                }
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
        let (slots, span) = placement(&self.items);
        let scale = ((available.y - 105.0).max(1.0) / highest)
            .min((available.x - 80.0).max(1.0) / span)
            * 1.35_f32.powi(i32::from(self.zoom_steps));
        let (captions, rows) = caption_rows(&self.items, &slots, scale, 8.0);
        let footer = 55.0 * rows as f32;
        let height = (available.y - 16.0).max(highest * scale + footer + 29.0);
        let width = (available.x - 16.0).max(58.0 + span * scale);
        egui::ScrollArea::both().show(ui, |ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
            let p = ui.painter_at(rect);
            p.rect_filled(rect, 6.0, ui.visuals().extreme_bg_color);
            let ground = rect.bottom() - footer;
            p.hline(
                rect.x_range(),
                ground,
                egui::Stroke::new(1.5, ui.visuals().weak_text_color()),
            );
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
            let mut movement = None;
            for (i, x, slot) in slots {
                let item = &self.items[i];
                let left = rect.left() + 58.0 + x * scale;
                let w = width_cm(item) * scale;
                let slot = slot * scale;
                let center = left + slot * 0.5;
                let h = item.height * scale;
                let image = egui::Rect::from_min_size(
                    egui::pos2(center - w / 2.0, ground - h),
                    egui::vec2(w, h),
                );
                let hit = egui::Rect::from_min_max(
                    egui::pos2(left, ground - h.max(20.0)),
                    egui::pos2(left + slot, ground + 1.0),
                );

                let response = ui
                    .interact(hit, ui.scope_id().with(i), egui::Sense::click_and_drag())
                    .on_hover_cursor(egui::CursorIcon::Grab);
                if response.drag_started() {
                    self.selection = i;
                }
                if response.dragged() {
                    movement = Some((i, response.drag_delta().x / scale));
                }
                if response.clicked() {
                    self.tab = ToolTab::Object;
                    self.compact_open = true;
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
                let label_y = ground + captions[i].0 as f32 * 55.0;
                let caption_rect = egui::Rect::from_center_size(
                    egui::pos2(center, label_y + 22.0),
                    egui::vec2(captions[i].1, 44.0),
                );
                if ui
                    .interact(
                        caption_rect,
                        ui.scope_id().with(("caption", i)),
                        egui::Sense::click(),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    self.selection = i;
                    self.tab = ToolTab::Object;
                    self.compact_open = true;
                }
                let labels = &p;
                if i == self.selection {
                    labels.hline(
                        center - 13.0..=center + 13.0,
                        label_y,
                        egui::Stroke::new(2.0, ui.visuals().selection.stroke.color),
                    );
                }
                labels.text(
                    egui::pos2(center, label_y + 2.0),
                    egui::Align2::CENTER_TOP,
                    &item.name,
                    egui::FontId::proportional(13.0),
                    ui.visuals().text_color(),
                );
                labels.text(
                    egui::pos2(center, label_y + 17.0),
                    egui::Align2::CENTER_TOP,
                    format!("{} cm", item.height),
                    egui::FontId::proportional(11.0),
                    ui.visuals().weak_text_color(),
                );
                labels.text(
                    egui::pos2(center, label_y + 31.0),
                    egui::Align2::CENTER_TOP,
                    &item.style.note,
                    egui::FontId::proportional(11.0),
                    ui.visuals().text_color(),
                );
            }
            if let Some((i, dx)) = movement {
                self.items[i].style.offset =
                    (self.items[i].style.offset + dx).clamp(-1000000.0, 1000000.0);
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
        let pos = label(&frame(1100.0, vec![]), "170 cm");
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
        label(&frame(1100.0, vec![]), "Adult · 170 cm");
        let pos = label(&frame(420.0, vec![]), "Composition");
        for pressed in [true, false] {
            frame(
                420.0,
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
        label(&frame(420.0, vec![]), "Project title");
        assert_eq!(lineup.items.len(), 3);
    }
}
