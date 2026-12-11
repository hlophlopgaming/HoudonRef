//! CPU inference for the packed tinyNeDO v3 model, adapted from
//! wrong-nebula/tinyNeDO (Apache-2.0, see assets/tinynedo/NOTICE).
use glam::Vec3;
use std::sync::OnceLock;

const BYTES: &[u8; 13384 * 4] =
    include_bytes!("../../../../../assets/tinynedo/tiny_nedo_v3_w32.f32.bin");
type Hidden = [f32; 32];

fn weights() -> &'static [f32] {
    static DATA: OnceLock<Vec<f32>> = OnceLock::new();
    DATA.get_or_init(|| {
        BYTES
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes(*c))
            .collect()
    })
}

// The upstream manifest stores row-major input × output matrices, with
// padded rows on the input encoder and padded columns on both output heads.
fn layer<const I: usize, const O: usize>(input: &[f32; I], matrix: usize, bias: usize) -> [f32; O] {
    let w = weights();
    let mut out: [f32; O] = w[bias..bias + O].try_into().unwrap();
    for (v, row) in input.iter().zip(w[matrix..].as_chunks::<O>().0.iter()) {
        for (o, weight) in out.iter_mut().zip(row) {
            *o += v * weight;
        }
    }
    out
}
fn norm(v: Hidden) -> Hidden {
    let mean = v.iter().sum::<f32>() / 32.;
    let inv = (v.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / 32. + 1e-5)
        .sqrt()
        .recip();
    v.map(|x| (x - mean) * inv)
}
fn silu(x: f32) -> f32 {
    x / (1. + (-x).exp())
}
fn gelu(x: f32) -> f32 {
    0.5 * x * (1. + (0.7978846 * (x + 0.044715 * x * x * x)).tanh())
}
fn add(a: Hidden, b: Hidden) -> Hidden {
    std::array::from_fn(|i| a[i] + b[i])
}

fn mean(rows: &[Hidden], ids: &[usize]) -> Hidden {
    let mut total = [0.; 32];
    for &id in ids {
        for (sum, x) in total.iter_mut().zip(rows[id]) {
            *sum += x;
        }
    }
    total.map(|v| v / ids.len() as f32)
}
struct Level {
    parent: Vec<usize>,
    members: Vec<Vec<usize>>,
    neighbors: Vec<Vec<usize>>,
}
impl Level {
    fn new(side: usize, adj: &[Vec<usize>]) -> Self {
        let width = side.div_ceil(4);
        let parent: Vec<_> = (0..side * side)
            .map(|i| (i / side / 4) * width + i % side / 4)
            .collect();
        let mut members = vec![vec![]; width * width];
        let mut neighbors = members.clone();
        for (i, &g) in parent.iter().enumerate() {
            members[g].push(i);
            for &j in &adj[i] {
                neighbors[g].push(parent[j]);
            }
        }
        for ring in &mut neighbors {
            ring.sort_unstable();
            ring.dedup();
        }
        Self {
            parent,
            members,
            neighbors,
        }
    }
    fn restrict(&self, rows: &[Hidden]) -> Vec<Hidden> {
        self.members.iter().map(|m| mean(rows, m)).collect()
    }
    fn project(&self, rows: &[Hidden], matrix: usize, bias: usize) -> Vec<Hidden> {
        self.neighbors
            .iter()
            .map(|ring| layer(&mean(rows, ring), matrix, bias))
            .collect()
    }
}

pub(super) struct Optimizer {
    fine: Vec<Vec<usize>>,
    coarse: Level,
    super_level: Level,
    last_grad: Vec<Vec3>,
    last_update: Vec<Vec3>,
    log_scale: Vec3,
}
impl Optimizer {
    pub(super) fn new(side: usize, triangles: &[[usize; 3]]) -> Self {
        let n = side * side;
        let mut fine: Vec<Vec<usize>> = (0..n).map(|i| vec![i]).collect();
        for tri in triangles {
            for &i in tri {
                fine[i].extend(tri);
            }
        }
        for ring in &mut fine {
            ring.sort_unstable();
            ring.dedup();
        }
        let coarse = Level::new(side, &fine);
        let super_level = Level::new(side.div_ceil(4), &coarse.neighbors);
        Self {
            fine,
            coarse,
            super_level,
            last_grad: vec![Vec3::ZERO; n],
            last_update: vec![Vec3::ZERO; n],
            log_scale: Vec3::splat(1e-4_f32.ln()),
        }
    }
    pub(super) fn propose(&mut self, grad: &[Vec3], fixed: &[bool]) -> Vec<Vec3> {
        let free = fixed.iter().filter(|p| !**p).count().max(1);
        let rms = (grad.iter().map(|g| g.length_squared()).sum::<f32>() / (3 * free) as f32)
            .sqrt()
            .max(1e-12);
        let scale = self.log_scale.exp();
        let mut hidden = Vec::with_capacity(grad.len());
        for (i, g) in grad.iter().enumerate() {
            let mut x = [0.; 9];
            for (dst, v) in x.as_chunks_mut::<3>().0.iter_mut().zip([
                *g / rms,
                self.last_grad[i] / rms,
                self.last_update[i] / scale,
            ]) {
                dst.copy_from_slice(&v.to_array().map(|f| 10. * (0.1 * f).tanh()));
            }
            let h: Hidden = layer(&x, 0, 384);
            hidden.push(layer(&h.map(silu), 416, 1440));
        }
        let w = weights();
        let normalized: Vec<Hidden> = hidden
            .iter()
            .map(|h| {
                let n = norm(*h);
                std::array::from_fn(|j| n[j] * w[1472 + j] + w[1504 + j])
            })
            .collect();
        let coarse = &self.coarse;
        let upper = &self.super_level;
        let mut c = coarse.project(&coarse.restrict(&normalized), 9160, 10184);
        for h in &mut c {
            *h = h.map(silu);
        }
        let mut s = upper.project(&upper.restrict(&c), 11272, 12296);
        for h in &mut s {
            *h = h.map(silu);
        }
        let s = upper.project(&s, 12328, 13352);
        for (i, h) in c.iter_mut().enumerate() {
            *h = add(*h, s[upper.parent[i]]);
        }
        let c = coarse.project(&c, 10216, 11240);
        for (i, h) in hidden.iter_mut().enumerate() {
            *h = add(
                add(*h, layer(&mean(&normalized, &self.fine[i]), 1536, 2560)),
                c[coarse.parent[i]],
            );
            let wide: [f32; 64] = layer(&norm(*h), 2592, 4640);
            *h = norm(add(*h, layer(&wide.map(gelu), 4704, 6752)));
        }
        let pooled = mean(&hidden, &(0..hidden.len()).collect::<Vec<_>>());
        let scale_hidden: Hidden = layer(&pooled, 7972, 8996);
        let ctrl: [f32; 4] = layer(&scale_hidden.map(silu), 9028, 9156);
        for j in 0..3 {
            self.log_scale[j] =
                (self.log_scale[j] + 2. * (ctrl[j] * 0.5).tanh() - 1.).clamp(-11.5, 0.5);
        }
        let size = self.log_scale.exp();
        self.last_grad.copy_from_slice(grad);
        hidden
            .iter()
            .enumerate()
            .map(|(i, h)| {
                let mid: Hidden = layer(h, 6784, 7808);
                let dir: [f32; 4] = layer(&mid.map(silu), 7840, 7968);
                if fixed[i] {
                    Vec3::ZERO
                } else {
                    Vec3::new(dir[0].tanh(), dir[1].tanh(), dir[2].tanh()) * size
                }
            })
            .collect()
    }
    pub(super) fn accepted(&mut self, update: Vec<Vec3>) {
        self.last_update = update;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packed_v3_matches_dense_reference() {
        // Independent FP64 matrix evaluation of the three-level network on
        // a 9x9 grid, one pinned corner, zero history, and scale 1e-4.
        let mut faces = vec![];
        for y in 1..9 {
            for x in 1..9 {
                let k = y * 9 + x;
                faces.extend([[k - 10, k - 1, k], [k - 10, k, k - 9]]);
            }
        }
        let mut fixed = vec![false; 81];
        fixed[0] = true;
        let mut gradient: Vec<_> = (0..81)
            .map(|i| {
                Vec3::new(
                    (i % 7) as f32 - 3.,
                    (i % 5) as f32 - 2.,
                    (i % 3) as f32 - 1.,
                )
            })
            .collect();
        gradient[0] = Vec3::ZERO;
        let out = Optimizer::new(9, &faces).propose(&gradient, &fixed);
        assert_eq!(out[0], Vec3::ZERO);
        for (i, expected) in [
            (1, [0.0002593545, 0.0002707161, -0.0000637494]),
            (39, [-0.00012955, -0.00027132, 0.00013275]),
            (80, [0.00014692, 0.00027002, -0.00016429]),
        ] {
            assert!(
                out[i].distance(Vec3::from(expected)) < 2e-8,
                "{i}: {:?}",
                out[i]
            );
        }
    }
}
