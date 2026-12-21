//! Deterministic, bounded geometry generation inside the task VM.
//! A vertex contains only position, flat normal and linear RGBA. Packaging,
//! provenance and the permitted output path belong to the external broker.
use anyhow::{Result, ensure};
use kithrail_protocol::prop::{Part, Prop, STRIDE, Shape};
type V = [f64; 3];

const QUAD: &[[f64; 2]] = &[[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]];
const GABLE: &[[f64; 2]] = &[[-1., -1.], [1., -1.], [0., 1.]];
const SLOPE: &[[f64; 2]] = &[[-1., -1.], [1., -1.], [1., 1.]];
const A: f64 = 0.9238795325112867;
const B: f64 = 0.3826834323650898;
const C: f64 = std::f64::consts::FRAC_1_SQRT_2;
const RING: &[[f64; 2]] = &[
    [1., 0.],
    [A, B],
    [C, C],
    [B, A],
    [0., 1.],
    [-B, A],
    [-C, C],
    [-A, B],
    [-1., 0.],
    [-A, -B],
    [-C, -C],
    [-B, -A],
    [0., -1.],
    [B, -A],
    [C, -C],
    [A, -B],
];

fn transform(part: &Part, xyz: V) -> V {
    let [mut x, y, mut z] = std::array::from_fn(|i| xyz[i] * f64::from(part.size_mm[i]) / 2.);
    for _ in 0..part.yaw {
        (x, z) = (z, -x);
    }
    // Compute normals on the exact positions that will be stored.
    std::array::from_fn(|i| {
        f64::from((([x, y, z][i] + f64::from(part.center_mm[i])) / 1000.) as f32)
    })
}

fn sub(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] - b[i])
}
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn triangle(bytes: &mut Vec<u8>, rgb: [u8; 3], inside: V, a: V, mut b: V, mut c: V) -> Result<()> {
    let [i, j, k] = sub(b, a);
    let [x, y, z] = sub(c, a);
    let mut n = [j * z - k * y, k * x - i * z, i * y - j * x];
    let len = dot(n, n).sqrt();
    ensure!(len.is_finite() && len > 0., "degenerate prop triangle");
    if dot(n, sub(a, inside)) < 0. {
        std::mem::swap(&mut b, &mut c);
        n = n.map(|v| -v);
    }
    n = n.map(|v| v / len);
    for pos in [a, b, c] {
        for value in pos.into_iter().chain(n) {
            bytes.extend_from_slice(&(if value == 0. { 0f32 } else { value as f32 }).to_le_bytes());
        }
        bytes.extend_from_slice(&rgb);
        bytes.push(255);
    }
    Ok(())
}

pub fn compile(recipe: &Prop) -> Result<Vec<u8>> {
    recipe.validate()?;
    let mut bytes = Vec::with_capacity(recipe.vertex_count() * STRIDE);
    for part in &recipe.parts {
        let poly = match part.shape {
            Shape::Box => QUAD,
            Shape::Roof => GABLE,
            Shape::Ramp => SLOPE,
            Shape::Cylinder => RING,
        };
        let side = |w| {
            poly.iter()
                .map(|&[x, y]| {
                    transform(
                        part,
                        if matches!(part.shape, Shape::Cylinder) {
                            [x, w, y]
                        } else {
                            [x, y, w]
                        },
                    )
                })
                .collect::<Vec<_>>()
        };
        let front = side(-1.);
        let back = side(1.);
        let inside = std::array::from_fn(|i| {
            front.iter().chain(&back).map(|p| p[i]).sum::<f64>() / (2 * poly.len()) as f64
        });
        let mut push = |a, b, c| triangle(&mut bytes, part.rgb, inside, a, b, c);
        for cap in [&front, &back] {
            for i in 1..poly.len() - 1 {
                push(cap[0], cap[i], cap[i + 1])?;
            }
        }
        for i in 0..poly.len() {
            let j = (i + 1) % poly.len();
            push(front[i], back[i], back[j])?;
            push(front[i], back[j], front[j])?;
        }
    }
    ensure!(
        bytes.len() == recipe.vertex_count() * STRIDE,
        "unexpected vertex count"
    );
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn closed_solids_have_outward_normals_and_positive_volume() {
        for shape in [Shape::Box, Shape::Cylinder, Shape::Roof, Shape::Ramp] {
            for yaw in 0..4 {
                let part = Part {
                    shape,
                    center_mm: [1000, -2000, 3000],
                    size_mm: [600, 1000, 500],
                    rgb: [44, 122, 199],
                    yaw,
                };
                let p = Prop {
                    version: 1,
                    name: "Shelter".into(),
                    parts: vec![part],
                };
                let bytes = compile(&p).unwrap();
                assert_eq!(compile(&p).unwrap(), bytes);
                let mut six_volume = 0.;
                for triangle in bytes.as_chunks::<{ 3 * STRIDE }>().0 {
                    let read = |vertex: usize, index: usize| {
                        let off = vertex * STRIDE + index * 4;
                        f64::from(f32::from_le_bytes(
                            triangle[off..off + 4].try_into().unwrap(),
                        ))
                    };
                    let [a, b, c]: [V; 3] =
                        std::array::from_fn(|i| std::array::from_fn(|j| read(i, j)));
                    let normal = std::array::from_fn(|i| read(0, i + 3));
                    let [i, j, k] = sub(b, a);
                    let [x, y, z] = sub(c, a);
                    let cross = [j * z - k * y, k * x - i * z, i * y - j * x];
                    assert!(dot(normal, cross) > 0.);
                    assert!((dot(normal, normal) - 1.).abs() < 0.00001);
                    six_volume += dot(a, cross);
                    for v in triangle.as_chunks::<STRIDE>().0 {
                        assert_eq!(&v[24..], &[44, 122, 199, 255])
                    }
                }
                let factor = match shape {
                    Shape::Box => 1.,
                    Shape::Roof | Shape::Ramp => 0.5,
                    Shape::Cylinder => 2. * B,
                };
                assert!((six_volume / 6. - 0.3 * factor).abs() < 1e-6);
            }
        }
    }
    #[test]
    fn minimum_dimension_at_limits_does_not_degenerate() {
        let p = Prop {
            version: 1,
            name: "Pin".into(),
            parts: vec![Part {
                shape: Shape::Cylinder,
                center_mm: [-100000, 100000, 100000],
                size_mm: [2, 2, 2],
                rgb: [1, 2, 3],
                yaw: 3,
            }],
        };
        assert_eq!(compile(&p).unwrap().len(), 180 * STRIDE);
    }
}
