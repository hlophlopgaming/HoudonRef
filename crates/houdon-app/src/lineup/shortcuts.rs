use super::{Lineup, PRESETS, Shape, ToolTab, projection};
use egui::{Context, Event, Key};
use houdon_i18n::Localizer;

const COLORS: [[u8; 3]; 7] = [
    [203, 197, 237],
    [113, 188, 231],
    [239, 153, 124],
    [249, 208, 122],
    [232, 128, 165],
    [246, 246, 250],
    [49, 45, 65],
];

fn next_color(current: [u8; 3]) -> [u8; 3] {
    COLORS[COLORS
        .iter()
        .position(|&c| c == current)
        .map_or(0, |i| (i + 1) % COLORS.len())]
}

impl Lineup {
    pub(super) fn shortcuts(&mut self, ctx: &Context, tr: &Localizer) {
        if ctx.egui_wants_keyboard_input() || egui::Popup::is_any_open(ctx) {
            return;
        }
        let Some((key, shift, repeat)) = ctx.input(|input| {
            input.events.iter().find_map(|event| {
                if let Event::Key {
                    key,
                    physical_key,
                    pressed: true,
                    modifiers,
                    repeat,
                    ..
                } = event
                    && !modifiers.alt
                    && !modifiers.command
                    && !modifiers.ctrl
                {
                    Some((physical_key.unwrap_or(*key), modifiers.shift, *repeat))
                } else {
                    None
                }
            })
        }) else {
            return;
        };
        if key == Key::F1 && !repeat {
            self.help = !self.help;
            return;
        }
        if self.help {
            if key == Key::Escape {
                self.help = false;
            }
            return;
        }
        if repeat
            && !matches!(
                key,
                Key::ArrowLeft
                    | Key::ArrowRight
                    | Key::ArrowUp
                    | Key::ArrowDown
                    | Key::Minus
                    | Key::Equals
                    | Key::Plus
            )
        {
            return;
        }
        match key {
            Key::Num1 | Key::Num2 | Key::Num3 => {
                self.tab = match key {
                    Key::Num1 => ToolTab::Library,
                    Key::Num2 => ToolTab::Object,
                    _ => ToolTab::Composition,
                };
                self.compact_open = true;
            }
            Key::Escape => self.compact_open = false,
            Key::S => self.save("lineup"),
            Key::O => self.pick(ctx, true),
            Key::I => self.pick(ctx, false),
            Key::P | Key::V | Key::R if !self.items.is_empty() => self.save(match key {
                Key::P => "png",
                Key::V => "svg",
                _ => "ora",
            }),
            Key::Plus | Key::Equals => self.zoom_steps = (self.zoom_steps + 1).min(12),
            Key::Minus => self.zoom_steps = (self.zoom_steps - 1).max(-6),
            Key::Num0 => self.zoom_steps = 0,
            Key::A => {
                self.preset(ctx, tr, self.preset_cursor);
                self.tab = ToolTab::Object;
                self.compact_open = true;
            }
            Key::Comma | Key::Period => {
                self.preset_cursor = (self.preset_cursor
                    + if key == Key::Comma {
                        PRESETS.len() - 1
                    } else {
                        1
                    })
                    % PRESETS.len();
                self.tab = ToolTab::Library;
                self.compact_open = true;
            }
            Key::T | Key::Y | Key::N | Key::M => {
                self.tab = if matches!(key, Key::T | Key::Y) {
                    ToolTab::Composition
                } else {
                    ToolTab::Object
                };
                self.compact_open = true;
                self.focus_field = Some(key);
                ctx.input_mut(|input| input.events.retain(|e| !matches!(e, Event::Text(_))));
                ctx.request_repaint();
            }
            _ if !self.items.is_empty() => self.edit_key(key, shift),
            _ => {}
        }
    }

    fn edit_key(&mut self, key: Key, shift: bool) {
        let index = self.selection;
        let step = if shift { 10.0 } else { 1.0 };
        let item = &mut self.items[index];
        match key {
            Key::Delete => {
                self.items.remove(index);
                self.selection = index.min(self.items.len().saturating_sub(1));
            }
            Key::OpenBracket | Key::CloseBracket => {
                let delta = if key == Key::OpenBracket { -1 } else { 1 };
                let next = index.saturating_add_signed(delta).min(self.items.len() - 1);
                if shift {
                    self.items.swap(index, next);
                }
                self.selection = next;
                self.tab = ToolTab::Object;
            }
            Key::ArrowLeft | Key::ArrowRight => {
                let delta = if key == Key::ArrowLeft { -step } else { step };
                item.style.offset = (item.style.offset + delta).clamp(-1_000_000.0, 1_000_000.0);
            }
            Key::ArrowUp | Key::ArrowDown => {
                let delta = if key == Key::ArrowDown { -step } else { step };
                item.height = (item.height + delta).clamp(0.01, 1_000_000.0);
            }
            Key::PageUp | Key::PageDown => {
                self.items[index].style.depth = if key == Key::PageUp {
                    self.items
                        .iter()
                        .map(|i| i.style.depth)
                        .max()
                        .unwrap_or_default()
                        .saturating_add(1)
                } else {
                    self.items
                        .iter()
                        .map(|i| i.style.depth)
                        .min()
                        .unwrap_or_default()
                        .saturating_sub(1)
                };
            }
            Key::Q | Key::E => {
                if let Shape::Model {
                    model,
                    angle,
                    texture,
                } = &mut item.shape
                {
                    let turn = if key == Key::Q { -step } else { step };
                    let next = (*angle + turn + 180.0).rem_euclid(360.0) - 180.0;
                    match projection(model, next) {
                        Ok(image) => {
                            *angle = next;
                            texture.set(image, Default::default());
                        }
                        Err(error) => self.error = error,
                    }
                }
            }
            Key::F | Key::B | Key::J | Key::K if item.format == "svg" => {
                let style = &mut item.style;
                match key {
                    Key::F if shift => style.fill = None,
                    Key::F => style.fill = Some(next_color(style.fill.unwrap_or(COLORS[0]))),
                    Key::B => {
                        style.outline = next_color(style.outline);
                        if style.thickness == 0.0 {
                            style.thickness = 0.5;
                        }
                    }
                    Key::J => style.thickness = (style.thickness - 0.25).max(0.0),
                    _ => style.thickness = (style.thickness + 0.25).min(5.0),
                }
                if let Err(error) = item.repaint_svg() {
                    self.error = error;
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_focus_protects_objects_from_hotkeys() {
        let mut lineup = Lineup::default();
        let ctx = Context::default();
        let tr = Localizer::new(houdon_i18n::Language::Russian);
        assert!(tr.tr("lineup-keys").contains("GLB"));
        let mut frame = |key| {
            let mut input = egui::RawInput::default();
            if let Some(key) = key {
                input.events.push(Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                });
            }
            let mut out = ctx.run_ui(input, |ui| lineup.ui(ui, &tr));
            out.textures_delta.clear();
        };
        frame(None);
        frame(Some(Key::ArrowUp));
        frame(Some(Key::N));
        frame(Some(Key::Delete));
        assert_eq!(lineup.items.len(), 2);
        assert_eq!(lineup.items[1].height, 201.0);
    }
}
