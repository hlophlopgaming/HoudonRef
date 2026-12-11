//! Interactive cloth study with a fixed time step and distance constraints.
//! The baked mesh uses the same textured OBJ import path as artist assets.
mod neural;
use super::{Companion, Studio};
use glam::{Vec2, Vec3};
use houdon_i18n::Localizer;
use std::{fmt::Write, io::Cursor};

const N: usize = 29;
const FINE: usize = N * 2 - 1;
const DT: f32 = 1.0 / 120.0;
const SCENES: [&str; 3] = ["drape-sphere", "drape-curtain", "drape-table"];
const PATTERNS: [&str; 3] = ["drape-check", "drape-stripe", "drape-twill"];

struct Seam(usize, usize, f32, f32);

pub(super) struct Drapery {
    scene: usize,
    pattern: usize,
    positions: Vec<Vec3>,
    previous: Vec<Vec3>,
    fixed: Vec<bool>,
    seams: Vec<Seam>,
    triangles: Vec<[usize; 3]>,
    yaw: f32,
    pitch: f32,
    running: bool,
    remainder: f32,
    texture: Option<(usize, egui::TextureHandle)>,
}

fn project(scene: usize, previous: Vec3, p: &mut Vec3) {
    p.y = p.y.max(0.);
    if scene == 0 {
        let center = Vec3::Y * 0.28;
        let d = *p - center;
        if d.length_squared() < 0.28 * 0.28 {
            *p = center + d.normalize_or(Vec3::Y) * 0.28;
        }
    } else if scene == 2 && p.x.abs() < 0.3 && p.z.abs() < 0.24 && previous.y >= 0.4 {
        p.y = p.y.max(0.4);
    }
}

impl Default for Drapery {
    fn default() -> Self {
        Self::new(0, 0)
    }
}

impl Drapery {
    fn new(scene: usize, pattern: usize) -> Self {
        let mut positions = Vec::new();
        let mut fixed = Vec::new();
        let mut triangles = Vec::new();
        let mut seams = Vec::new();
        for j in 0..N {
            for i in 0..N {
                let u = i as f32 / (N - 1) as f32;
                let v = j as f32 / (N - 1) as f32;
                let k = j * N + i;
                let p = if scene == 1 {
                    Vec3::new(u - 0.5, 1.15 - v, 0.045 * (u * 32.0).cos())
                } else {
                    Vec3::new(u - 0.48, 0.78 + 0.012 * (u * 12.0 + v * 7.0).sin(), v - 0.5)
                };
                positions.push(p);
                fixed.push(scene == 1 && j == 0 && i % 7 == 0);
                if i > 0 && j > 0 {
                    triangles.extend([[k - N - 1, k - 1, k], [k - N - 1, k, k - N]]);
                }
                for (dx, dy, strength) in [
                    (-1, 0, 1.),
                    (0, -1, 1.),
                    (-1, -1, 0.8),
                    (1, -1, 0.8),
                    (-2, 0, 0.16),
                    (0, -2, 0.16),
                ] {
                    let (x, y) = (i as isize + dx, j as isize + dy);
                    if x >= 0 && x < N as isize && y >= 0 {
                        let other = y as usize * N + x as usize;
                        seams.push(Seam(k, other, p.distance(positions[other]), strength));
                    }
                }
            }
        }
        Self {
            scene,
            pattern,
            previous: positions.clone(),
            positions,
            fixed,
            seams,
            triangles,
            yaw: 0.48,
            pitch: 0.26,
            running: true,
            remainder: 0.,
            texture: None,
        }
    }

    fn step(&mut self) {
        for (i, p) in self.positions.iter_mut().enumerate() {
            if self.fixed[i] {
                continue;
            }
            let velocity = (*p - self.previous[i]) * 0.993;
            self.previous[i] = *p;
            *p += velocity - Vec3::Y * (9.81 * DT * DT);
        }
        for _ in 0..5 {
            for &Seam(a, b, rest, strength) in &self.seams {
                let delta = self.positions[b] - self.positions[a];
                let count = usize::from(!self.fixed[a]) + usize::from(!self.fixed[b]);
                if count == 0 {
                    continue;
                }
                let corr =
                    delta * ((1. - rest / delta.length().max(1e-7)) * strength / count as f32);
                if !self.fixed[a] {
                    self.positions[a] += corr;
                }
                if !self.fixed[b] {
                    self.positions[b] -= corr;
                }
            }
            for (i, p) in self.positions.iter_mut().enumerate() {
                if self.fixed[i] {
                    continue;
                }
                project(self.scene, self.previous[i], p);
            }
        }
    }

    // Refine the frozen configuration using its elastic residual. Accept
    // only energy-reducing moves that respect the support and fixed pins.
    fn refine(&mut self) {
        let mut optimizer = neural::Optimizer::new(N, &self.triangles);
        let energy = |points: &[Vec3]| -> f32 {
            self.seams
                .iter()
                .map(|&Seam(a, b, r, k)| k * (points[a].distance(points[b]) - r).powi(2))
                .sum()
        };
        for _ in 0..3 {
            let mut gradient = vec![Vec3::ZERO; self.positions.len()];
            for &Seam(a, b, r, k) in &self.seams {
                let delta = self.positions[a] - self.positions[b];
                let force = delta.normalize_or_zero() * (2. * k * (delta.length() - r));
                gradient[a] += force;
                gradient[b] -= force;
            }
            for (g, &pinned) in gradient.iter_mut().zip(&self.fixed) {
                if pinned {
                    *g = Vec3::ZERO;
                }
            }
            let update = optimizer.propose(&gradient, &self.fixed);
            let before = energy(&self.positions);
            let mut accepted = false;
            for fraction in [1.0, 0.5, 0.25, 0.125] {
                let mut next = self.positions.clone();
                for (i, p) in next.iter_mut().enumerate() {
                    if self.fixed[i] {
                        continue;
                    }
                    *p += update[i] * fraction;
                    project(self.scene, self.previous[i], p);
                }
                if energy(&next) < before {
                    optimizer.accepted(
                        next.iter()
                            .zip(&self.positions)
                            .map(|(a, b)| *a - *b)
                            .collect(),
                    );
                    self.positions = next;
                    accepted = true;
                    break;
                }
            }
            if !accepted {
                break;
            }
        }
        self.previous.clone_from(&self.positions);
    }

    fn image(&self) -> image::RgbImage {
        image::RgbImage::from_fn(256, 256, |x, y| {
            let shade = (x / 16 + y / 16) % 2;
            image::Rgb(match self.pattern {
                0 => [[211, 187, 154], [157, 92, 86], [100, 43, 57]]
                    [((x / 16) % 2 + (y / 16) % 2) as usize],
                1 => {
                    if x / 16 % 2 == 0 {
                        [232, 220, 186]
                    } else {
                        [49, 87, 111]
                    }
                }
                _ => {
                    let rib = ((x + y) % 8) as u8 * 3 + shade as u8;
                    [39 + rib, 63 + rib, 95 + rib]
                }
            })
        })
    }

    // One tensor-product cubic subdivision pass, including the cloth hems.
    // Keeping end points interpolating preserves the four corners.
    fn surface(&self) -> (Vec<Vec3>, Vec<[usize; 3]>, Vec<Vec3>) {
        fn split(sample: impl Fn(usize) -> Vec3, fine: usize) -> Vec3 {
            let k = fine / 2;
            if fine % 2 == 1 {
                return (sample(k) + sample(k + 1)) * 0.5;
            }
            if k == 0 || k + 1 == N {
                return sample(k);
            }
            (sample(k - 1) + 6. * sample(k) + sample(k + 1)) * 0.125
        }
        let rows: Vec<_> = (0..N * FINE)
            .map(|i| split(|x| self.positions[(i / FINE) * N + x], i % FINE))
            .collect();
        let points: Vec<_> = (0..FINE * FINE)
            .map(|i| split(|y| rows[y * FINE + i % FINE], i / FINE))
            .collect();
        let mut faces = Vec::with_capacity((FINE - 1) * (FINE - 1) * 2);
        let mut normals = vec![Vec3::ZERO; points.len()];
        for y in 1..FINE {
            for x in 1..FINE {
                let i = y * FINE + x;
                for tri in [[i - FINE - 1, i - 1, i], [i - FINE - 1, i, i - FINE]] {
                    let [a, b, c] = tri;
                    let n = (points[b] - points[a]).cross(points[c] - points[a]);
                    for j in tri {
                        normals[j] += n;
                    }
                    faces.push(tri);
                }
            }
        }
        for n in &mut normals {
            *n = n.normalize_or(Vec3::Y);
        }
        (points, faces, normals)
    }

    fn preview(&mut self, ui: &mut egui::Ui) {
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 250.), egui::Sense::drag());
        if response.dragged() {
            let d = response.drag_delta();
            self.yaw += d.x * 0.01;
            self.pitch = (self.pitch + d.y * 0.01).clamp(-1.3, 1.3);
        }
        if self.texture.as_ref().map(|t| t.0) != Some(self.pattern) {
            let img = self.image();
            self.texture = Some((
                self.pattern,
                ui.ctx().load_texture(
                    "drapery",
                    egui::ColorImage::from_rgb([256, 256], img.as_raw()),
                    egui::TextureOptions::LINEAR,
                ),
            ));
        }
        let right = Vec3::new(self.yaw.cos(), 0., -self.yaw.sin());
        let front = Vec3::new(
            self.yaw.sin() * self.pitch.cos(),
            self.pitch.sin(),
            self.yaw.cos() * self.pitch.cos(),
        );
        let up = front.cross(right);
        let (points, mut order, normals) = self.surface();
        let center = points.iter().copied().sum::<Vec3>() / points.len() as f32;
        let scale = rect.width().min(rect.height()) * 0.8;
        order.sort_by_cached_key(|tri| {
            ((points[tri[0]] + points[tri[1]] + points[tri[2]]).dot(front) * 100000.) as i32
        });
        let mut mesh = egui::Mesh::with_texture(self.texture.as_ref().unwrap().1.id());
        for (i, &p) in points.iter().enumerate() {
            let d = p - center;
            let n = normals[i].normalize_or_zero();
            let light = (130. + 110. * n.dot(Vec3::new(-0.4, 0.8, 0.45)).abs()) as u8;
            mesh.vertices.push(egui::epaint::Vertex {
                pos: rect.center() + egui::vec2(d.dot(right), -d.dot(up)) * scale,
                uv: egui::pos2(
                    (i % FINE) as f32 / (FINE - 1) as f32,
                    (i / FINE) as f32 / (FINE - 1) as f32,
                ),
                color: egui::Color32::from_gray(light),
            });
        }
        mesh.indices
            .extend(order.into_iter().flatten().map(|i| i as u32));
        ui.painter_at(rect).add(egui::Shape::mesh(mesh));
    }

    fn bake(&self) -> Result<(Vec<u8>, Vec<Companion>), image::ImageError> {
        let (points, faces, normals) = self.surface();
        let mut obj = String::from("mtllib drapery.mtl\nusemtl fabric\ns 1\n");
        for (i, p) in points.iter().enumerate() {
            writeln!(obj, "v {} {} {}", p.x, p.y, p.z).unwrap();
            let n = normals[i];
            writeln!(obj, "vn {} {} {}", n.x, n.y, n.z).unwrap();
            let uv = Vec2::new((i % FINE) as f32, (i / FINE) as f32) / (FINE - 1) as f32;
            writeln!(obj, "vt {} {}", uv.x, 1. - uv.y).unwrap();
        }
        for tri in &faces {
            let [a, b, c] = tri.map(|i| i + 1);
            writeln!(obj, "f {a}/{a}/{a} {b}/{b}/{b} {c}/{c}/{c}").unwrap();
        }
        let mut png = Cursor::new(Vec::new());
        self.image().write_to(&mut png, image::ImageFormat::Png)?;
        Ok((
            obj.into_bytes(),
            vec![
                (
                    "drapery.mtl".into(),
                    b"newmtl fabric\nKd 1 1 1\nmap_Kd fabric.png\n".to_vec(),
                ),
                ("fabric.png".into(), png.into_inner()),
            ],
        ))
    }
}

impl Studio {
    pub(super) fn drapery_window(&mut self, ctx: &egui::Context, tr: &Localizer) {
        let mut open = true;
        let mut bake = false;
        let Some(d) = self.drapery.as_mut() else {
            return;
        };
        egui::Window::new(tr.tr("drape-title"))
            .open(&mut open)
            .default_width(400.)
            .show(ctx, |ui| {
                let mut scene = d.scene;
                ui.horizontal_wrapped(|ui| {
                    for (i, key) in SCENES.iter().enumerate() {
                        ui.selectable_value(&mut scene, i, tr.tr(key));
                    }
                });
                if scene != d.scene {
                    *d = Drapery::new(scene, d.pattern);
                }
                ui.horizontal_wrapped(|ui| {
                    for (i, key) in PATTERNS.iter().enumerate() {
                        ui.selectable_value(&mut d.pattern, i, tr.tr(key));
                    }
                });
                if d.running {
                    d.remainder += ctx.input(|i| i.stable_dt).min(0.05);
                    while d.remainder >= DT {
                        d.step();
                        d.remainder -= DT;
                    }
                    ctx.request_repaint();
                }
                d.preview(ui);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .button(tr.tr(if d.running {
                            "drape-pause"
                        } else {
                            "drape-play"
                        }))
                        .clicked()
                    {
                        d.running = !d.running;
                    }
                    if ui.button(tr.tr("drape-reset")).clicked() {
                        *d = Drapery::new(d.scene, d.pattern);
                    }
                    if ui.button(tr.tr("drape-refine")).clicked() {
                        d.running = false;
                        d.refine();
                    }
                    bake = ui.button(tr.tr("drape-bake")).clicked();
                });
            });
        if bake {
            match d.bake() {
                Ok((obj, files)) => self.load_model_file("drapery.obj", None, obj, &files, tr),
                Err(e) => self.message = Some(e.to_string()),
            }
        }
        if !open || bake {
            self.drapery = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::ModelAsset;
    #[test]
    fn frozen_studies_import_with_texture_and_finite_geometry() {
        for scene in 0..3 {
            let mut d = Drapery::new(scene, scene);
            let start = d.positions.clone();
            for _ in 0..100 {
                d.step();
            }
            d.refine();
            for (i, p) in d.positions.iter().enumerate() {
                assert!(p.is_finite() && p.y >= -1e-5);
                if d.fixed[i] {
                    assert_eq!(*p, start[i]);
                }
            }
            let (obj, companions) = d.bake().unwrap();
            let (source, missing) = ModelAsset::imported(None, obj, &companions);
            assert!(missing.is_empty());
            let model = source.load("cloth").unwrap();
            assert_eq!(model.indices.len(), 6 * (FINE - 1) * (FINE - 1));
            assert_eq!(model.textures.len(), 1);
        }
    }
}
