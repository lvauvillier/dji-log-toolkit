// The map's shaders: a vector tile painted into an image, flat, seen from above. Polygons are
// filled with the stencil: their fans of triangles count how often each pixel is covered, then
// a triangle over the whole image paints the pixels covered. Lines are quads around their
// segments, round at both ends, their edges smoothed.

struct Map {
    // What of the vector tile the image shows: its scale, then the x and y of its corner in
    // the tile once scaled; and the image's side in pixels
    transform: vec4<f32>,
    // The color of each paint, linear, with its opacity
    colors: array<vec4<f32>, 48>,
    // The stroke of each paint, in pixels: its width, the lengths of its dashes and of their
    // gaps, zero for a solid line
    strokes: array<vec4<f32>, 48>,
};

@group(0) @binding(0) var<uniform> m: Map;

// A point of the tile in the image, 0 to 1 from its north-west corner
fn place(p: vec2<f32>) -> vec2<f32> {
    return p * m.transform.x - m.transform.yz;
}

fn clip(p: vec2<f32>) -> vec4<f32> {
    return vec4<f32>(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0);
}

// Polygons

@vertex
fn vs_fan(@location(0) position: vec2<f32>) -> @builtin(position) vec4<f32> {
    return clip(place(position));
}

@fragment
fn fs_fan() -> @location(0) vec4<f32> {
    return vec4<f32>(0.0);
}

struct CoverOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) color: vec4<f32>,
};

@vertex
fn vs_cover(@location(0) position: vec2<f32>, @location(1) paint: u32) -> CoverOut {
    var out: CoverOut;
    out.clip = vec4<f32>(position, 0.0, 1.0);
    out.color = m.colors[paint];
    return out;
}

@fragment
fn fs_cover(in: CoverOut) -> @location(0) vec4<f32> {
    return vec4<f32>(in.color.rgb * in.color.a, in.color.a);
}

// Lines

struct StrokeOut {
    @builtin(position) clip: vec4<f32>,
    // Pixels along the segment from its start, and across it from its middle
    @location(0) at: vec2<f32>,
    // The segment's length, its line's width, and how far its start is along its line, in pixels
    @location(1) @interpolate(flat) shape: vec3<f32>,
    @location(2) @interpolate(flat) paint: u32,
};

@vertex
fn vs_stroke(
    @location(0) a: vec2<f32>,
    @location(1) b: vec2<f32>,
    @location(2) along: f32,
    @location(3) corner: vec4<u32>,
) -> StrokeOut {
    var out: StrokeOut;
    let pixels = m.transform.w;
    let width = m.strokes[corner.z].x;
    out.paint = corner.z;
    if (width <= 0.0) {
        // Not drawn at this zoom
        out.clip = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        return out;
    }
    let pa = place(a) * pixels;
    let pb = place(b) * pixels;
    let span = max(distance(pa, pb), 1e-6);
    let dir = (pb - pa) / span;
    let side = vec2<f32>(-dir.y, dir.x);
    // Half the width, and room for its smoothed edge
    let half = max(width, 1.0) * 0.5 + 0.5;
    let end = f32(corner.x);
    let across = (f32(corner.y) * 2.0 - 1.0) * half;
    let p = mix(pa, pb, end) + dir * (end * 2.0 - 1.0) * half + side * across;
    out.at = vec2<f32>(dot(p - pa, dir), across);
    out.shape = vec3<f32>(span, width, along * m.transform.x * pixels);
    out.clip = clip(p / pixels);
    return out;
}

@fragment
fn fs_stroke(in: StrokeOut) -> @location(0) vec4<f32> {
    let stroke = m.strokes[in.paint];
    let span = in.shape.x;
    let width = in.shape.y;
    // How far from the segment: round past its ends
    let past = max(max(-in.at.x, in.at.x - span), 0.0);
    let away = length(vec2<f32>(past, in.at.y));
    // A line thinner than a pixel is fainter, not thinner
    var alpha = clamp(width * 0.5 + 0.5 - away, 0.0, 1.0) * min(width, 1.0);
    if (stroke.y > 0.0) {
        let period = stroke.y + stroke.z;
        let along = in.shape.z + clamp(in.at.x, 0.0, span);
        if (along - floor(along / period) * period > stroke.y) {
            alpha = 0.0;
        }
    }
    let color = m.colors[in.paint];
    alpha = alpha * color.a;
    return vec4<f32>(color.rgb * alpha, alpha);
}
