// The scene's shaders: the terrain with its imagery, lit models, translucent curtains, lines
// widened on the screen, and the copy of the finished image into the host's frame.
//
// The scene is drawn in linear colors into an sRGB texture; vertex colors come in sRGB.

struct Uniforms {
    view_proj: mat4x4<f32>,
    model: mat4x4<f32>,
    // Lines: the color over the vertices', with their opacity, when its alpha isn't zero. Terrain: its color
    // without imagery. Linear.
    color: vec4<f32>,
    // The direction to the sun, and whether the terrain has imagery
    light: vec4<f32>,
    // The size of the image in pixels, the width of lines in pixels, and pixels per point
    viewport: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(1) @binding(0) var image: texture_2d<f32>;
@group(1) @binding(1) var image_sampler: sampler;

fn linear(srgb: vec3<f32>) -> vec3<f32> {
    let low = srgb / 12.92;
    let high = pow((srgb + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(high, low, srgb <= vec3<f32>(0.04045));
}

fn gamma(rgb: vec3<f32>) -> vec3<f32> {
    let low = rgb * 12.92;
    let high = 1.055 * pow(rgb, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(high, low, rgb <= vec3<f32>(0.0031308));
}

// Terrain

struct TerrainOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
};

@vertex
fn vs_terrain(
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
) -> TerrainOut {
    var out: TerrainOut;
    out.clip = u.view_proj * vec4<f32>(position, 1.0);
    out.normal = normal;
    out.uv = uv;
    return out;
}

@fragment
fn fs_terrain(in: TerrainOut) -> @location(0) vec4<f32> {
    let sampled = textureSample(image, image_sampler, in.uv).rgb;
    let base = mix(u.color.rgb, sampled, u.light.w);
    // Imagery has its own shadows: a light touch of shading shows the relief on it
    let lambert = max(dot(normalize(in.normal), u.light.xyz), 0.0);
    let shade = mix(0.45 + 0.55 * lambert, 0.8 + 0.3 * lambert, u.light.w);
    return vec4<f32>(base * shade, 1.0);
}

// Models and curtains

struct SolidOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) color: vec4<f32>,
};

@vertex
fn vs_solid(
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
) -> SolidOut {
    var out: SolidOut;
    out.clip = u.view_proj * u.model * vec4<f32>(position, 1.0);
    out.normal = (u.model * vec4<f32>(normal, 0.0)).xyz;
    out.color = vec4<f32>(linear(color.rgb), color.a);
    return out;
}

@fragment
fn fs_solid(in: SolidOut) -> @location(0) vec4<f32> {
    var rgb = in.color.rgb;
    if (dot(in.normal, in.normal) > 0.0) {
        let lambert = max(dot(normalize(in.normal), u.light.xyz), 0.0);
        rgb = rgb * (0.5 + 0.6 * lambert);
    }
    // Premultiplied, as egui blends
    return vec4<f32>(rgb * in.color.a, in.color.a);
}

// Lines widened on the screen

struct LineOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
    // Pixels from the segment's start on the screen, for the dashes; below zero, solid
    @location(1) @interpolate(linear) along: f32,
};

// Moves a point behind the camera's near plane along its segment, onto the plane
fn clip_to_near(p: vec4<f32>, q: vec4<f32>) -> vec4<f32> {
    let near = 1e-4;
    if (p.w >= near) {
        return p;
    }
    let t = (near - p.w) / (q.w - p.w);
    return mix(p, q, t);
}

@vertex
fn vs_line(
    @location(0) a: vec3<f32>,
    @location(1) b: vec3<f32>,
    @location(2) corner: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) dashed: f32,
) -> LineOut {
    var out: LineOut;
    out.along = -1.0;
    var ca = u.view_proj * vec4<f32>(a, 1.0);
    var cb = u.view_proj * vec4<f32>(b, 1.0);
    if (ca.w < 1e-4 && cb.w < 1e-4) {
        out.clip = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        out.color = vec4<f32>(0.0);
        return out;
    }
    let pa = clip_to_near(ca, cb);
    let pb = clip_to_near(cb, ca);
    let size = u.viewport.xy;
    let sa = pa.xy / pa.w * size * 0.5;
    let sb = pb.xy / pb.w * size * 0.5;
    if (dashed > 0.5) {
        out.along = corner.x * length(sb - sa);
    }
    var along = sb - sa;
    if (dot(along, along) < 1e-8) {
        along = vec2<f32>(1.0, 0.0);
    }
    along = normalize(along);
    let side = vec2<f32>(-along.y, along.x);
    let half_width = u.viewport.z * 0.5;
    // Past each end by half the width, so that segments overlap at their joints
    let offset = side * corner.y * half_width + along * (corner.x * 2.0 - 1.0) * half_width;
    var p = select(pa, pb, corner.x > 0.5);
    p = vec4<f32>(p.xy + offset / (size * 0.5) * p.w, p.z, p.w);
    out.clip = p;
    if (u.color.a > 0.0) {
        // The casing, as transparent as the line over it
        out.color = vec4<f32>(u.color.rgb, u.color.a * color.a);
    } else {
        out.color = vec4<f32>(linear(color.rgb), color.a);
    }
    return out;
}

@fragment
fn fs_line(in: LineOut) -> @location(0) vec4<f32> {
    if (in.color.a <= 0.0) {
        discard;
    }
    // Dashes of 6 points and gaps of 4, as on the 2D map
    if (in.along >= 0.0 && fract(in.along / (10.0 * u.viewport.w)) > 0.6) {
        discard;
    }
    return vec4<f32>(in.color.rgb * in.color.a, in.color.a);
}

// The finished image into the host's frame

struct BlitOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_blit(@builtin(vertex_index) index: u32) -> BlitOut {
    // One triangle over the whole viewport
    let x = f32((index << 1u) & 2u);
    let y = f32(index & 2u);
    var out: BlitOut;
    out.clip = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    out.uv = vec2<f32>(x, y);
    return out;
}

@fragment
fn fs_blit_linear(in: BlitOut) -> @location(0) vec4<f32> {
    return textureSample(image, image_sampler, in.uv);
}

@fragment
fn fs_blit_gamma(in: BlitOut) -> @location(0) vec4<f32> {
    let c = textureSample(image, image_sampler, in.uv);
    return vec4<f32>(gamma(c.rgb), c.a);
}
