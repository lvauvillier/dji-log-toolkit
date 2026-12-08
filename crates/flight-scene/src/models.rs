//! The models of the scene: the aircraft and its camera, the home point and the stem from the
//! aircraft down to the ground, made of a few plain volumes.

use crate::math::{self, Vec3};
use crate::mesh::{ring_indices, Mesh, SolidVertex};

/// The colors of the aircraft, as the attitude panel draws it
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AircraftColors {
    /// The front arms and their propellers, as the lights of a drone's front
    pub front: [u8; 4],
    /// The rear arms and their propellers
    pub rear: [u8; 4],
    pub body: [u8; 4],
    /// The sides of the body, as the outline of the attitude panel's
    pub edge: [u8; 4],
}

/// The arms of the frame, from the center to each motor, the front ones first: as in the
/// attitude panel, in its units
const MOTORS: [[f32; 2]; 4] = [[0.62, 0.62], [-0.62, 0.62], [-0.62, -0.62], [0.62, -0.62]];
const PROPELLER: f32 = 0.34;
/// The body, front first, and where the camera's lens is on it
const BODY: [[f32; 2]; 4] = [[0.2, 0.32], [-0.2, 0.32], [-0.22, -0.3], [0.22, -0.3]];
pub const LENS: Vec3 = [0.0, 0.3, 0.08];

/// The aircraft as the attitude panel draws it, nose to the north (+y), about two units wide,
/// in volumes as Rerun shows its model: an X frame of tubes with its front arms in their color,
/// motors, propellers as translucent discs in a ring, and a body over the roots of the arms with
/// the camera's gimbal under its nose
pub fn aircraft_mesh(colors: AircraftColors) -> Mesh<SolidVertex> {
    let mut mesh = Mesh::default();
    for (index, [x, y]) in MOTORS.into_iter().enumerate() {
        let color = if index < 2 { colors.front } else { colors.rear };
        // From just inside the body, so that no arm goes through it: a painter that sorts
        // triangles, with no depth, can draw it right
        add_tube(&mut mesh, [x * 0.3, y * 0.3, 0.0], [x, y, 0.0], 0.04, color);
        add_disc(&mut mesh, [x, y, 0.01], 0.07, 0.05, color);
        add_ring(&mut mesh, [x, y, 0.07], PROPELLER, 0.022, color);
    }
    // The body: its top and bottom, and its sides in the color of the outline
    let (top, bottom) = (0.1, -0.06);
    let at = |i: usize, z: f32| [BODY[i][0], BODY[i][1], z];
    for (z, normal) in [(top, [0.0, 0.0, 1.0]), (bottom, [0.0, 0.0, -1.0])] {
        let first = mesh.vertices.len() as u32;
        for i in 0..4 {
            mesh.vertices.push(SolidVertex {
                position: at(i, z),
                normal,
                color: colors.body,
            });
        }
        mesh.indices
            .extend(ring_indices(1).iter().map(|i| i + first));
    }
    for i in 0..4 {
        let j = (i + 1) % 4;
        let along = math::sub(at(j, 0.0), at(i, 0.0));
        // Out of the body, whose corners go counterclockwise
        let normal = math::normalize([along[1], -along[0], 0.0]);
        let first = mesh.vertices.len() as u32;
        for position in [at(i, bottom), at(j, bottom), at(j, top), at(i, top)] {
            mesh.vertices.push(SolidVertex {
                position,
                normal,
                color: colors.edge,
            });
        }
        mesh.indices
            .extend(ring_indices(1).iter().map(|i| i + first));
    }
    // The gimbal, a ball under the nose
    add_ball(&mut mesh, [0.0, 0.3, -0.03], 0.075, colors.edge);
    // Last, so that what they cover is drawn first: the propellers, translucent
    for (index, [x, y]) in MOTORS.into_iter().enumerate() {
        let [r, g, b, _] = if index < 2 { colors.front } else { colors.rear };
        add_flat_disc(&mut mesh, [x, y, 0.07], PROPELLER, [r, g, b, 40]);
    }
    mesh
}

/// The camera as a pinhole, as the attitude panel draws it: a pyramid from the lens at the
/// origin to a picture in 16:9 `depth` ahead (+y), its top up (+z) marked by a triangle. Flat
/// colors, unlit.
pub fn camera_mesh(color: [u8; 4], depth: f32) -> Mesh<SolidVertex> {
    let mut mesh = Mesh::default();
    let (w, h) = (depth * 0.5, depth * 0.5 * 9.0 / 16.0);
    let corner = |r: f32, u: f32| [r, depth, u];
    let picture = [corner(-w, h), corner(w, h), corner(w, -h), corner(-w, -h)];
    let [r, g, b, _] = color;
    // The picture, translucent
    let first = mesh.vertices.len() as u32;
    for position in picture {
        mesh.vertices.push(SolidVertex {
            position,
            normal: [0.0; 3],
            color: [r, g, b, 46],
        });
    }
    mesh.indices
        .extend(ring_indices(1).iter().map(|i| i + first));
    // Its top, as Rerun marks it
    let first = mesh.vertices.len() as u32;
    for position in [
        corner(-w * 0.3, h),
        corner(w * 0.3, h),
        corner(0.0, h * 1.5),
    ] {
        mesh.vertices.push(SolidVertex {
            position,
            normal: [0.0; 3],
            color: [r, g, b, 128],
        });
    }
    mesh.indices.extend([first, first + 1, first + 2]);
    // The edges: from the lens to each corner, and around the picture
    let thin = depth * 0.012;
    for (i, &p) in picture.iter().enumerate() {
        add_flat_beam(&mut mesh, [0.0; 3], p, thin, color);
        add_flat_beam(&mut mesh, p, picture[(i + 1) % 4], thin, color);
    }
    mesh
}

/// The home point: a pole with a ball on top, about a meter high
pub fn home_mesh(color: [u8; 4]) -> Mesh<SolidVertex> {
    let mut mesh = Mesh::default();
    add_box(&mut mesh, [0.0, 0.0, 0.4], [0.03, 0.03, 0.4], color);
    add_ball(&mut mesh, [0.0, 0.0, 0.92], 0.13, color);
    add_disc(&mut mesh, [0.0, 0.0, 0.005], 0.18, 0.005, color);
    mesh
}

/// Where the arcs of the obstacles are from the aircraft's middle, in units of its model, and
/// how far each spans either side of its direction, in radians
pub const ARC_RADIUS: f32 = 1.8;
pub const ARC_SPAN: f32 = 0.7;

/// An arc in front of the aircraft, in its plane, for an obstacle on that side: white, its
/// opacity a narrow band with a soft glow either side, fading out toward its ends; the scene
/// tints it and turns it to its side
pub fn arc_mesh() -> Mesh<SolidVertex> {
    // Across it, from the inside out: how far from the middle, and how opaque
    let profile = [
        (-0.3, 0.0),
        (-0.09, 0.22),
        (-0.07, 1.0),
        (0.07, 1.0),
        (0.09, 0.22),
        (0.3, 0.0),
    ];
    let steps = 48;
    let mut mesh = Mesh::default();
    for i in 0..=steps {
        let s = i as f32 / steps as f32 * 2.0 - 1.0;
        let angle = s * ARC_SPAN;
        let fade = (1.0 - s.powi(4)).max(0.0);
        for (offset, opacity) in profile {
            let r = ARC_RADIUS + offset;
            mesh.vertices.push(SolidVertex {
                position: [angle.sin() * r, angle.cos() * r, 0.0],
                normal: [0.0; 3],
                color: [255, 255, 255, (opacity * fade * 255.0).round() as u8],
            });
        }
        if i > 0 {
            let n = profile.len() as u32;
            let (a, b) = ((i as u32 - 1) * n, i as u32 * n);
            for j in 0..n - 1 {
                mesh.indices
                    .extend([a + j, a + j + 1, b + j, a + j + 1, b + j + 1, b + j]);
            }
        }
    }
    mesh
}

/// A column one high from its base at the origin, for the line from the aircraft to the ground
pub fn stem_mesh(color: [u8; 4]) -> Mesh<SolidVertex> {
    let mut mesh = Mesh::default();
    add_box(&mut mesh, [0.0, 0.0, 0.5], [0.5, 0.5, 0.5], color);
    mesh
}

/// A beam of square section from `a` to `b`, in its flat color
fn add_flat_beam(mesh: &mut Mesh<SolidVertex>, a: Vec3, b: Vec3, radius: f32, color: [u8; 4]) {
    beam(mesh, a, b, radius, color, false);
}

fn beam(mesh: &mut Mesh<SolidVertex>, a: Vec3, b: Vec3, radius: f32, color: [u8; 4], lit: bool) {
    let along = math::normalize(math::sub(b, a));
    // Any direction across it
    let other = if along[2].abs() < 0.9 {
        [0.0, 0.0, 1.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let u = math::scale(math::normalize(math::cross(along, other)), radius);
    let v = math::scale(math::normalize(math::cross(along, u)), radius);
    let sides = [
        (u, v),
        (v, math::scale(u, -1.0)),
        (math::scale(u, -1.0), math::scale(v, -1.0)),
        (math::scale(v, -1.0), u),
    ];
    for (p, q) in sides {
        let normal = if lit {
            math::normalize(math::add(p, q))
        } else {
            [0.0; 3]
        };
        let first = mesh.vertices.len() as u32;
        for position in [
            math::add(a, p),
            math::add(b, p),
            math::add(b, q),
            math::add(a, q),
        ] {
            mesh.vertices.push(SolidVertex {
                position,
                normal,
                color,
            });
        }
        mesh.indices
            .extend(ring_indices(1).iter().map(|i| i + first));
    }
}

/// A flat disc facing up, unlit
fn add_flat_disc(mesh: &mut Mesh<SolidVertex>, center: Vec3, radius: f32, color: [u8; 4]) {
    let sides = 32;
    let middle = mesh.vertices.len() as u32;
    mesh.vertices.push(SolidVertex {
        position: center,
        normal: [0.0; 3],
        color,
    });
    for i in 0..sides {
        let a = i as f32 / sides as f32 * std::f32::consts::TAU;
        mesh.vertices.push(SolidVertex {
            position: [
                center[0] + radius * a.cos(),
                center[1] + radius * a.sin(),
                center[2],
            ],
            normal: [0.0; 3],
            color,
        });
    }
    for i in 0..sides as u32 {
        mesh.indices
            .extend([middle, middle + 1 + i, middle + 1 + (i + 1) % sides as u32]);
    }
}

/// A round tube from `a` to `b`, lit, its sides smooth
fn add_tube(mesh: &mut Mesh<SolidVertex>, a: Vec3, b: Vec3, radius: f32, color: [u8; 4]) {
    let sides = 10;
    let along = math::normalize(math::sub(b, a));
    let other = if along[2].abs() < 0.9 {
        [0.0, 0.0, 1.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let u = math::normalize(math::cross(along, other));
    let v = math::cross(along, u);
    let first = mesh.vertices.len() as u32;
    for i in 0..sides {
        let angle = i as f32 / sides as f32 * std::f32::consts::TAU;
        let normal = math::add(math::scale(u, angle.cos()), math::scale(v, angle.sin()));
        for end in [a, b] {
            mesh.vertices.push(SolidVertex {
                position: math::add(end, math::scale(normal, radius)),
                normal,
                color,
            });
        }
    }
    for i in 0..sides as u32 {
        let (p, q) = (first + 2 * i, first + 2 * ((i + 1) % sides as u32));
        mesh.indices.extend([p, p + 1, q, q, p + 1, q + 1]);
    }
}

/// A ring lying flat, of round section `thickness` thick: the edge of a propeller, lit
fn add_ring(
    mesh: &mut Mesh<SolidVertex>,
    center: Vec3,
    radius: f32,
    thickness: f32,
    color: [u8; 4],
) {
    let (around, section) = (32, 8);
    let first = mesh.vertices.len() as u32;
    for i in 0..around {
        let a = i as f32 / around as f32 * std::f32::consts::TAU;
        let out = [a.cos(), a.sin(), 0.0];
        for j in 0..section {
            let b = j as f32 / section as f32 * std::f32::consts::TAU;
            let normal = math::add(math::scale(out, b.cos()), [0.0, 0.0, b.sin()]);
            mesh.vertices.push(SolidVertex {
                position: math::add(
                    math::add(center, math::scale(out, radius)),
                    math::scale(normal, thickness),
                ),
                normal,
                color,
            });
        }
    }
    for i in 0..around as u32 {
        for j in 0..section as u32 {
            let next_i = (i + 1) % around as u32;
            let next_j = (j + 1) % section as u32;
            let at = |i: u32, j: u32| first + i * section as u32 + j;
            mesh.indices.extend([
                at(i, j),
                at(next_i, j),
                at(i, next_j),
                at(i, next_j),
                at(next_i, j),
                at(next_i, next_j),
            ]);
        }
    }
}

/// A box around a center, `half` its half sizes
fn add_box(mesh: &mut Mesh<SolidVertex>, center: Vec3, half: Vec3, color: [u8; 4]) {
    let faces: [(Vec3, Vec3, Vec3); 6] = [
        ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        ([-1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]),
        ([0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ([0.0, 0.0, -1.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    ];
    for (normal, u, v) in faces {
        let first = mesh.vertices.len() as u32;
        let c = math::add(center, mul(normal, half));
        for (su, sv) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let p = math::add(
                c,
                math::add(math::scale(mul(u, half), su), math::scale(mul(v, half), sv)),
            );
            mesh.vertices.push(SolidVertex {
                position: p,
                normal,
                color,
            });
        }
        mesh.indices
            .extend(ring_indices(1).iter().map(|i| i + first));
    }
}

fn mul(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
}

/// A flat cylinder about a vertical axis
fn add_disc(mesh: &mut Mesh<SolidVertex>, center: Vec3, radius: f32, half: f32, color: [u8; 4]) {
    let sides = 16;
    let point = |i: usize, z: f32| {
        let a = i as f32 / sides as f32 * std::f32::consts::TAU;
        [
            center[0] + radius * a.cos(),
            center[1] + radius * a.sin(),
            center[2] + z,
        ]
    };
    for (z, normal) in [(half, [0.0, 0.0, 1.0]), (-half, [0.0, 0.0, -1.0])] {
        let middle = mesh.vertices.len() as u32;
        mesh.vertices.push(SolidVertex {
            position: [center[0], center[1], center[2] + z],
            normal,
            color,
        });
        for i in 0..sides {
            mesh.vertices.push(SolidVertex {
                position: point(i, z),
                normal,
                color,
            });
        }
        for i in 0..sides as u32 {
            let (a, b) = (middle + 1 + i, middle + 1 + (i + 1) % sides as u32);
            if z > 0.0 {
                mesh.indices.extend([middle, a, b]);
            } else {
                mesh.indices.extend([middle, b, a]);
            }
        }
    }
    for i in 0..sides {
        let first = mesh.vertices.len() as u32;
        let a = i as f32 / sides as f32 * std::f32::consts::TAU;
        let normal = [a.cos(), a.sin(), 0.0];
        for p in [
            point(i, -half),
            point(i + 1, -half),
            point(i + 1, half),
            point(i, half),
        ] {
            mesh.vertices.push(SolidVertex {
                position: p,
                normal,
                color,
            });
        }
        mesh.indices
            .extend(ring_indices(1).iter().map(|i| i + first));
    }
}

/// A ball, as an octahedron split twice
fn add_ball(mesh: &mut Mesh<SolidVertex>, center: Vec3, radius: f32, color: [u8; 4]) {
    let axes: [Vec3; 6] = [
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [-1.0, 0.0, 0.0],
        [0.0, -1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, -1.0],
    ];
    let mut triangles: Vec<[Vec3; 3]> = Vec::new();
    for i in 0..4 {
        let (a, b) = (axes[i], axes[(i + 1) % 4]);
        triangles.push([a, b, axes[4]]);
        triangles.push([b, a, axes[5]]);
    }
    for _ in 0..2 {
        triangles = triangles
            .into_iter()
            .flat_map(|[a, b, c]| {
                let mid = |p: Vec3, q: Vec3| math::normalize(math::scale(math::add(p, q), 0.5));
                let (ab, bc, ca) = (mid(a, b), mid(b, c), mid(c, a));
                [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]]
            })
            .collect();
    }
    for triangle in triangles {
        let first = mesh.vertices.len() as u32;
        for p in triangle {
            mesh.vertices.push(SolidVertex {
                position: math::add(center, math::scale(p, radius)),
                normal: p,
                color,
            });
        }
        mesh.indices.extend([first, first + 1, first + 2]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sides_of_the_body_face_out() {
        let edge = [200, 201, 202, 255];
        let mesh = aircraft_mesh(AircraftColors {
            front: [255, 0, 0, 255],
            rear: [128; 4],
            body: [40; 4],
            edge,
        });
        // The top corners of the sides: the gimbal under the nose doesn't reach so high
        let sides: Vec<_> = mesh
            .vertices
            .iter()
            .filter(|v| v.color == edge && v.normal[2] == 0.0 && v.position[2] == 0.1)
            .collect();
        assert_eq!(sides.len(), 8);
        assert!(sides.iter().all(|v| math::dot(v.normal, v.position) > 0.0));
    }

    #[test]
    fn the_models_are_closed_meshes() {
        for mesh in [
            aircraft_mesh(AircraftColors {
                front: [255, 0, 0, 255],
                rear: [128; 4],
                body: [40; 4],
                edge: [200; 4],
            }),
            camera_mesh([0, 0, 255, 255], 1.0),
            home_mesh([255; 4]),
            stem_mesh([255; 4]),
            arc_mesh(),
        ] {
            assert_eq!(mesh.indices.len() % 3, 0);
            assert!(mesh
                .indices
                .iter()
                .all(|&i| (i as usize) < mesh.vertices.len()));
        }
    }
}
