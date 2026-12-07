//! Plain geometry, as every part of the scene makes it: vertices and the triangles between them.

/// A vertex of a lit model, or of something flat with `normal` zero
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct SolidVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    /// sRGB, alpha not premultiplied
    pub color: [u8; 4],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mesh<V> {
    pub vertices: Vec<V>,
    pub indices: Vec<u32>,
}

impl<V> Default for Mesh<V> {
    fn default() -> Self {
        Mesh {
            vertices: Vec::new(),
            indices: Vec::new(),
        }
    }
}

/// The indices of quads of four vertices, two triangles each
pub fn quad_indices(quads: usize) -> Vec<u32> {
    (0..quads as u32)
        .flat_map(|q| {
            let i = q * 4;
            [i, i + 1, i + 2, i + 2, i + 1, i + 3]
        })
        .collect()
}

/// The indices of quads whose vertices go around them
pub fn ring_indices(quads: usize) -> Vec<u32> {
    (0..quads as u32)
        .flat_map(|q| {
            let i = q * 4;
            [i, i + 1, i + 2, i, i + 2, i + 3]
        })
        .collect()
}
