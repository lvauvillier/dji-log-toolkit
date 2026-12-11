//! The little linear algebra of the scene: vectors and 4×4 matrices in columns, as WGSL reads
//! them. Right-handed, x to the east, y to the north, z up.

pub type Vec3 = [f32; 3];
/// A point of the scene in full precision: hundreds of kilometers from where its frame is, a
/// `Vec3` is a few centimeters off, and what is drawn there shakes
pub type DVec3 = [f64; 3];

/// A point of the scene in full precision
pub fn wide(a: Vec3) -> DVec3 {
    a.map(f64::from)
}

/// From `from` to `to`, near enough to each other to need no more than a `Vec3`
pub fn between(from: DVec3, to: DVec3) -> Vec3 {
    [0, 1, 2].map(|k| (to[k] - from[k]) as f32)
}

pub fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn scale(a: Vec3, s: f32) -> Vec3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

pub fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub fn length(a: Vec3) -> f32 {
    dot(a, a).sqrt()
}

pub fn normalize(a: Vec3) -> Vec3 {
    let l = length(a);
    if l > 0.0 {
        scale(a, 1.0 / l)
    } else {
        a
    }
}

/// A 4×4 matrix, column by column
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mat4(pub [[f32; 4]; 4]);

impl Mat4 {
    pub const IDENTITY: Mat4 = Mat4([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]);

    pub fn mul(&self, other: &Mat4) -> Mat4 {
        let mut out = [[0.0; 4]; 4];
        for (c, column) in out.iter_mut().enumerate() {
            for (r, value) in column.iter_mut().enumerate() {
                *value = (0..4).map(|k| self.0[k][r] * other.0[c][k]).sum();
            }
        }
        Mat4(out)
    }

    /// The point transformed, in homogeneous coordinates
    pub fn transform(&self, p: Vec3) -> [f32; 4] {
        let m = &self.0;
        let mut out = [0.0; 4];
        for (r, value) in out.iter_mut().enumerate() {
            *value = m[0][r] * p[0] + m[1][r] * p[1] + m[2][r] * p[2] + m[3][r];
        }
        out
    }

    pub fn translation(t: Vec3) -> Mat4 {
        let mut m = Mat4::IDENTITY;
        m.0[3] = [t[0], t[1], t[2], 1.0];
        m
    }

    pub fn scaling(s: Vec3) -> Mat4 {
        let mut m = Mat4::IDENTITY;
        m.0[0][0] = s[0];
        m.0[1][1] = s[1];
        m.0[2][2] = s[2];
        m
    }

    /// Turned by `angle` radians about the x axis, counterclockwise looking from +x
    pub fn rotation_x(angle: f32) -> Mat4 {
        let (s, c) = angle.sin_cos();
        let mut m = Mat4::IDENTITY;
        m.0[1] = [0.0, c, s, 0.0];
        m.0[2] = [0.0, -s, c, 0.0];
        m
    }

    pub fn rotation_y(angle: f32) -> Mat4 {
        let (s, c) = angle.sin_cos();
        let mut m = Mat4::IDENTITY;
        m.0[0] = [c, 0.0, -s, 0.0];
        m.0[2] = [s, 0.0, c, 0.0];
        m
    }

    pub fn rotation_z(angle: f32) -> Mat4 {
        let (s, c) = angle.sin_cos();
        let mut m = Mat4::IDENTITY;
        m.0[0] = [c, s, 0.0, 0.0];
        m.0[1] = [-s, c, 0.0, 0.0];
        m
    }

    /// A camera at `eye` looking at `target`, `up` above it
    pub fn look_at(eye: Vec3, target: Vec3, up: Vec3) -> Mat4 {
        let f = normalize(sub(target, eye));
        let s = normalize(cross(f, up));
        let u = cross(s, f);
        Mat4([
            [s[0], u[0], -f[0], 0.0],
            [s[1], u[1], -f[1], 0.0],
            [s[2], u[2], -f[2], 0.0],
            [-dot(s, eye), -dot(u, eye), dot(f, eye), 1.0],
        ])
    }

    /// A perspective with depths from 0 at `near` to 1 at `far`, as wgpu has them
    pub fn perspective(fov_y: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
        let f = 1.0 / (fov_y / 2.0).tan();
        let range = far / (near - far);
        Mat4([
            [f / aspect, 0.0, 0.0, 0.0],
            [0.0, f, 0.0, 0.0],
            [0.0, 0.0, range, -1.0],
            [0.0, 0.0, range * near, 0.0],
        ])
    }

    pub fn to_cols_array(&self) -> [[f32; 4]; 4] {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 4], b: [f32; 4]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5)
    }

    #[test]
    fn rotations_turn_counterclockwise() {
        // A quarter turn about z takes the east to the north
        let p = Mat4::rotation_z(std::f32::consts::FRAC_PI_2).transform([1.0, 0.0, 0.0]);
        assert!(close(p, [0.0, 1.0, 0.0, 1.0]));
        // About x, the north goes up
        let p = Mat4::rotation_x(std::f32::consts::FRAC_PI_2).transform([0.0, 1.0, 0.0]);
        assert!(close(p, [0.0, 0.0, 1.0, 1.0]));
        // About y, up goes east
        let p = Mat4::rotation_y(std::f32::consts::FRAC_PI_2).transform([0.0, 0.0, 1.0]);
        assert!(close(p, [1.0, 0.0, 0.0, 1.0]));
        let m = Mat4::translation([1.0, 2.0, 3.0]).mul(&Mat4::scaling([2.0, 2.0, 2.0]));
        assert!(close(m.transform([1.0, 1.0, 1.0]), [3.0, 4.0, 5.0, 1.0]));
    }

    #[test]
    fn the_camera_sees_its_target_in_the_middle() {
        let view = Mat4::look_at([0.0, -10.0, 10.0], [0.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let projection = Mat4::perspective(1.0, 1.5, 1.0, 100.0);
        let clip = projection.mul(&view).transform([0.0, 0.0, 0.0]);
        let (x, y, z) = (clip[0] / clip[3], clip[1] / clip[3], clip[2] / clip[3]);
        assert!(x.abs() < 1e-5 && y.abs() < 1e-5);
        assert!((0.0..1.0).contains(&z));
        // Nearer is lower in depth
        let near = projection.mul(&view).transform([0.0, -5.0, 5.0]);
        assert!(near[2] / near[3] < z);
    }
}
