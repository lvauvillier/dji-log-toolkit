// The scene's shaders: the terrain with its imagery, lit models, translucent curtains, lines
// widened on the screen, and the copy of the finished image into the host's frame.
//
// The scene is drawn in linear colors into an sRGB texture; vertex colors come in sRGB.

// Points are drawn from the eye, as globes draw them: `view_proj` has the eye at the origin, and
// `model` takes a draw's vertices there, from where they are measured
struct Uniforms {
    view_proj: mat4x4<f32>,
    model: mat4x4<f32>,
    // Lines: the color over the vertices', with their opacity, when its alpha isn't zero. Terrain: its color
    // without imagery. Linear.
    color: vec4<f32>,
    // The direction to the sun, and whether the terrain has imagery. Lines: their opacity, when
    // it is between 0 and 1
    light: vec4<f32>,
    // The size of the image in pixels, the width of lines in pixels, and pixels per point
    viewport: vec4<f32>,
    // The background, linear, that the land fades into toward the horizon: the sky's horizon
    // where there is one
    fog_color: vec4<f32>,
    // The camera's target from the eye, and the meters from it where the land starts to fade
    // and where it is gone
    fog: vec4<f32>,
    // A color the imagery is mixed with, linear, by its alpha
    tint: vec4<f32>,
    // The terrain: the area of it drawn, in its texture coordinates, west, north, east, south
    clip: vec4<f32>,
    // The terrain: the area of it its texture covers, the same way
    skin: vec4<f32>,
    // The frame of what is drawn, to bend it onto the globe: its place on the world's square,
    // the share of it a meter of the frame is, and 1 if it is bent; 0, already placed
    origin: vec4<f32>,
    // How far the view is on the globe, the sine and cosine of the latitude of its frame, and
    // its frame's place east on the world's square
    globe: vec4<f32>,
    // The eye in the view's frame, and the Earth's radius
    eye: vec4<f32>,
    // The air around the globe: the height of its shell, how much it shows (0 without a
    // sky), the height over which its density falls by a third; and its blue when thin
    air: vec4<f32>,
    air_color: vec4<f32>,
    // A tile of land: its width in meters, how deep its skirts hang and how far out they lean,
    // and meters of its frame for the whole world's square
    tile: vec4<f32>,
    // A tile of land: where its north-west corner is on its elevation tile and its width, in
    // shares of the elevation tile, and the cells of its grid on a side
    dem: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(1) @binding(0) var image: texture_2d<f32>;
@group(1) @binding(1) var image_sampler: sampler;
// The heights of the elevation tile of a tile of land, in meters
@group(2) @binding(0) var heights: texture_2d<f32>;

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

// Where a vertex of a draw is, from the eye: its frame's place and scale in `model`. The one
// place a vertex is projected: Web Mercator in meters at the camera's scale today; a globe
// would turn it onto its sphere here.
fn place(at: vec3<f32>) -> vec4<f32> {
    var position = at;
    if (u.origin.w < 0.5) {
        return u.model * vec4<f32>(position, 1.0);
    }
    // Past the world's square, the caps over the poles: on the globe only, out from the edge
    // of the square as the view turns into it, from half way
    var y = u.origin.y - position.y * u.origin.z;
    if (y < 0.0 || y > 1.0) {
        let edge = clamp(y, 0.0, 1.0);
        y = edge + (y - edge) * smoothstep(0.5, 1.0, u.globe.x);
        position.y = (u.origin.y - y) / u.origin.z;
    }
    let flat = u.model * vec4<f32>(position, 1.0);
    if (u.globe.x <= 0.0) {
        return flat;
    }
    // On the globe, as MapLibre's: the vertex on the world's square, then on the sphere in the
    // frame of the view, east, north and up from its place, the Earth's center under it. Its
    // latitude from `exp` alone, as `atan` and `sin` are off by hundreds of meters on some GPUs.
    let pi = 3.14159265;
    let x = u.origin.x + position.x * u.origin.z;
    let t = exp(pi - y * 2.0 * pi);
    let sin_lat = (t * t - 1.0) / (t * t + 1.0);
    let cos_lat = 2.0 * t / (t * t + 1.0);
    let dl = (x - u.globe.w) * 2.0 * pi;
    let sin0 = u.globe.y;
    let cos0 = u.globe.z;
    let east = cos_lat * sin(dl);
    let north = cos0 * sin_lat - sin0 * cos_lat * cos(dl);
    let up = cos0 * cos_lat * cos(dl) + sin0 * sin_lat;
    let radius = u.eye.w;
    let sphere = vec3<f32>(east, north, up) * (radius + position.z);
    // The far side of the globe, once it is mostly the globe: on the eye, where nothing is drawn
    let from_center = u.eye.xyz + vec3<f32>(0.0, 0.0, radius);
    if (u.globe.x > 0.5
        && dot(normalize(sphere), normalize(from_center)) < radius / length(from_center) - 1e-5) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let bent = vec3<f32>(sphere.xy, (up - 1.0) * radius + up * position.z) - u.eye.xyz;
    return vec4<f32>(mix(flat.xyz, bent, u.globe.x), 1.0);
}

// A color faded into the background by its distance from the camera's target: the land ends
// in the sky at the horizon, its edge unseen
fn fogged(rgb: vec3<f32>, world: vec3<f32>) -> vec3<f32> {
    let far = smoothstep(u.fog.z, u.fog.w, distance(world.xy, u.fog.xy));
    if (u.air.y <= 0.0) {
        return mix(rgb, u.fog_color.rgb, far);
    }
    // With the air, the land fades into the sky right behind it: each of them only where it
    // shows, as both go through the air step by step
    if (far <= 0.0) {
        return hazed(rgb, world);
    }
    if (far >= 1.0) {
        return air_sky(normalize(world));
    }
    return mix(hazed(rgb, world), air_sky(normalize(world)), far);
}

// The air around the globe: a shell over the sphere, `air.x` meters high, its density falling
// by a third every `air.z` meters. Along a way from the eye, the air it goes through, in
// meters at the land's density: little straight down, much aslant, most grazing the sphere,
// none past it into space. Its light, against black space, shows by `AIR_SKY` meters of it;
// over the land, the land fades by `AIR_LAND`, so that the land near keeps its colors; thin,
// the air is `air_color`'s deep blue, thick, `AIR_PALE`, toward the horizon.
const AIR_SKY: f32 = 4000.0;
const AIR_LAND: f32 = 60000.0;
const AIR_THICK: f32 = 150000.0;
const AIR_PALE: vec3<f32> = vec3<f32>(0.62, 0.72, 0.88);
const AIR_STEPS: i32 = 24;
// The longest step, in meters: the air's density changes little over it, so that a way to the
// land near the eye takes one or two steps, and only the long ways of the sky take them all
const AIR_STEP: f32 = 2500.0;
const AIR_SPACE: f32 = 1500000.0;

// The meters of air at the land's density along `way` from the eye, up to `far`
fn air_through(way: vec3<f32>, far: f32) -> f32 {
    let radius = u.eye.w;
    let top = radius + u.air.x;
    let from_center = u.eye.xyz + vec3<f32>(0.0, 0.0, radius);
    // The point of the way nearest the center, there the shell's chord is the most precise
    let middle = -dot(from_center, way);
    let lowest = length(from_center + way * middle);
    if (lowest >= top) {
        return 0.0;
    }
    let half = sqrt((top - lowest) * (top + lowest));
    // Not stopped by the sphere: the land drawn is flat near the eye, and under the horizon
    // the sky is that of air at the land's density, as pale as at the horizon
    let end = min(middle + half, far);
    let start = max(middle - half, 0.0);
    if (end <= start) {
        return 0.0;
    }
    let steps = clamp(i32(ceil((end - start) / AIR_STEP)), 1, AIR_STEPS);
    let step = (end - start) / f32(steps);
    var sum = 0.0;
    for (var i = 0; i < steps; i++) {
        let at = from_center + way * (start + (f32(i) + 0.5) * step);
        sum += exp(-max(length(at) - radius, 0.0) / u.air.z);
    }
    return sum * step;
}

// The air's color through that much of it: pale thick, near the land; from space, blue
// even grazing the globe, its edge no white ring, paler only half as much `AIR_SPACE` up
fn air_tint(through: f32) -> vec3<f32> {
    let height = length(u.eye.xyz + vec3<f32>(0.0, 0.0, u.eye.w)) - u.eye.w;
    let pale = (1.0 - exp(-through / AIR_THICK)) * AIR_SPACE / (AIR_SPACE + max(height, 0.0));
    return mix(u.air_color.rgb, AIR_PALE, pale);
}

// The sky along a way: the light of the air it goes through, against black space
fn air_sky(way: vec3<f32>) -> vec3<f32> {
    let through = air_through(way, 1e12);
    return air_tint(through) * (1.0 - exp(-through / AIR_SKY));
}

// The land seen through the air between it and the eye
fn hazed(rgb: vec3<f32>, world: vec3<f32>) -> vec3<f32> {
    let strength = u.air.y;
    if (strength <= 0.0) {
        return rgb;
    }
    // On the globe, a cell of a coarse tile is flat: its middle dips under the sphere, by
    // kilometers for the tiles of the first zooms, drawn while the sharper ones come, and seen
    // through so much more air its cells would show as a grid. Under the sphere, the point of
    // the land as high as the sphere instead.
    let from_center = u.eye.xyz + vec3<f32>(0.0, 0.0, u.eye.w);
    let at = from_center + world;
    let lifted = at * max(u.eye.w / length(at), 1.0) - from_center;
    let seen = mix(world, lifted, clamp(u.globe.x, 0.0, 1.0));
    let far = length(seen);
    let through = air_through(seen / far, far);
    let haze = strength * (1.0 - exp(-through / AIR_LAND));
    return mix(rgb, air_tint(through), haze);
}

// Terrain

struct TerrainOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) world: vec3<f32>,
};

// The height of the land at a point of its tile, 0 to 1 from its north-west corner, between the
// pixels of its elevation tile, pixel centers at halves, as `Dem::height_at_world` reads them;
// past the elevation tile, at its edge
fn ground(uv: vec2<f32>) -> f32 {
    let size = vec2<i32>(textureDimensions(heights));
    let last = size - vec2<i32>(1);
    let pixel = clamp(
        (u.dem.xy + uv * u.dem.z) * vec2<f32>(size) - 0.5,
        vec2<f32>(0.0),
        vec2<f32>(last),
    );
    let c = vec2<i32>(floor(pixel));
    let f = pixel - floor(pixel);
    let d = min(c + vec2<i32>(1), last);
    let top = mix(textureLoad(heights, c, 0).r, textureLoad(heights, vec2<i32>(d.x, c.y), 0).r, f.x);
    let bottom = mix(textureLoad(heights, vec2<i32>(c.x, d.y), 0).r, textureLoad(heights, d, 0).r, f.x);
    return mix(top, bottom, f.y);
}

// A point of the grid of the tiles, as MapLibre's: on the heights of the tile drawn, in meters
// east and north of its middle; a skirt hangs under its edge and leans out of it, a cap over a
// pole goes on past the world's square
@vertex
fn vs_terrain(@location(0) grid: vec4<f32>) -> TerrainOut {
    let uv = grid.xy;
    let width = u.tile.x;
    // Its slope from the heights a cell away on each side
    let step = 1.0 / u.dem.w;
    let cell = width * step;
    let east = ground(uv + vec2<f32>(step, 0.0)) - ground(uv - vec2<f32>(step, 0.0));
    let north = ground(uv - vec2<f32>(0.0, step)) - ground(uv + vec2<f32>(0.0, step));
    let normal = normalize(cross(vec3<f32>(2.0 * cell, 0.0, east), vec3<f32>(0.0, 2.0 * cell, north)));
    var position = vec3<f32>(
        (uv.x - 0.5) * width,
        (0.5 - uv.y) * width + grid.w * u.tile.w,
        ground(uv),
    );
    if (grid.z > 0.5) {
        let side = select(vec2<f32>(0.0), vec2<f32>(-1.0), uv <= vec2<f32>(0.0))
            + select(vec2<f32>(0.0), vec2<f32>(1.0), uv >= vec2<f32>(1.0));
        position += vec3<f32>(side.x * u.tile.z, -side.y * u.tile.z, -u.tile.y);
    }
    var out: TerrainOut;
    let world = place(position);
    out.clip = u.view_proj * world;
    out.normal = normal;
    out.uv = uv;
    out.world = world.xyz;
    return out;
}

// A tile of land with its texture, over the area of it drawn: out of it, another tile is
@fragment
fn fs_terrain(in: TerrainOut) -> @location(0) vec4<f32> {
    // Sampled before leaving, in uniform control flow for its mipmaps
    let st = (in.uv - u.skin.xy) / (u.skin.zw - u.skin.xy);
    let sampled = mix(textureSample(image, image_sampler, st).rgb, u.tint.rgb, u.tint.a);
    // A pixel past its edge: the next part starts there, and no crack shows between them
    let pad = fwidth(in.uv);
    if (any(in.uv < u.clip.xy - pad) || any(in.uv > u.clip.zw + pad)) {
        discard;
    }
    let base = mix(u.color.rgb, sampled, u.light.w);
    // Imagery has its own shadows: a light touch of shading shows the relief on it
    let lambert = max(dot(normalize(in.normal), u.light.xyz), 0.0);
    let shade = mix(0.45 + 0.55 * lambert, 0.8 + 0.3 * lambert, u.light.w);
    return vec4<f32>(fogged(base * shade, in.world), 1.0);
}

// Models and curtains

struct SolidOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) color: vec4<f32>,
    @location(2) world: vec3<f32>,
};

@vertex
fn vs_solid(
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
) -> SolidOut {
    var out: SolidOut;
    let world = place(position);
    out.clip = u.view_proj * world;
    out.world = world.xyz;
    out.normal = (u.model * vec4<f32>(normal, 0.0)).xyz;
    out.color = vec4<f32>(linear(color.rgb), color.a);
    return out;
}

// Buildings rising from the ground they stand on, by the light's last value: 0 flat on it, 1
// at their heights
@vertex
fn vs_building(
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
    @location(3) floor: f32,
) -> SolidOut {
    let risen = vec3<f32>(position.xy, floor + (position.z - floor) * u.light.w);
    var out: SolidOut;
    let world = place(risen);
    out.clip = u.view_proj * world;
    out.world = world.xyz;
    out.normal = normal;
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
    rgb = fogged(rgb, in.world);
    // Premultiplied, as egui blends
    return vec4<f32>(rgb * in.color.a, in.color.a);
}

// A white shape in the uniform color, linear, its opacity the vertices' times the color's:
// unlit, as a mark on the scene
@fragment
fn fs_tint(in: SolidOut) -> @location(0) vec4<f32> {
    let alpha = in.color.a * u.color.a;
    return vec4<f32>(u.color.rgb * alpha, alpha);
}

// The curtain under the track, faint by the color's last value: gone seen from the top
@fragment
fn fs_curtain(in: SolidOut) -> @location(0) vec4<f32> {
    let alpha = in.color.a * u.color.a;
    return vec4<f32>(fogged(in.color.rgb, in.world) * alpha, alpha);
}

// The aircraft as a ghost, where the log lost it: lit as a model, paler, and faint by the
// light's last value
@fragment
fn fs_ghost(in: SolidOut) -> @location(0) vec4<f32> {
    var rgb = in.color.rgb;
    if (dot(in.normal, in.normal) > 0.0) {
        let lambert = max(dot(normalize(in.normal), u.light.xyz), 0.0);
        rgb = rgb * (0.5 + 0.6 * lambert);
    }
    rgb = mix(rgb, vec3<f32>(dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722))), 0.6);
    let alpha = in.color.a * u.light.w;
    return vec4<f32>(rgb * alpha, alpha);
}

// Buildings, as MapLibre lights `fill-extrusion`: `light.xy` is the direction to a light that
// turns with the view, high in the sky. Roofs in their full color; walls darker, from under half the
// color away from the light to near the full color facing it, with a little of a fill light
// turned 100 degrees from it, so that two walls the light sees alike still differ.
@fragment
fn fs_building(in: SolidOut) -> @location(0) vec4<f32> {
    let n = normalize(in.normal);
    var shade = 1.0;
    if (abs(n.z) < 0.5) {
        let key = normalize(u.light.xy);
        let turn = 1.7453293;
        let fill = vec2<f32>(
            cos(turn) * key.x - sin(turn) * key.y,
            sin(turn) * key.x + cos(turn) * key.y,
        );
        // The light 30 degrees from the zenith: what of it a wall gets
        let lit = max(dot(n.xy, key), 0.0) * 0.6;
        let half_fill = dot(n.xy, fill) * 0.5 + 0.5;
        shade = 0.45 + 0.6 * lit + 0.1 * half_fill;
    }
    // The shade applies to the color as seen, as MapLibre's does: in linear light it would look
    // much flatter
    // On a map, in the color of its buildings: the uniform's, by its alpha
    let base = mix(in.color.rgb, u.color.rgb, u.color.a);
    let rgb = fogged(base * pow(shade, 2.2), in.world);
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
    var ca = u.view_proj * place(a);
    var cb = u.view_proj * place(b);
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
    // Lines take their opacity from the light's last value, below one: the track where it is
    // hidden
    if (u.light.w > 0.0 && u.light.w < 1.0) {
        out.color.a = out.color.a * u.light.w;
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

// The sky: from each pixel, the way it looks from the eye, its height above the horizon giving
// its color. `model` holds the camera's right and up, scaled to the edges of the view, and its
// forward; `color` the zenith, `fog_color` the horizon

struct SkyOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

@vertex
fn vs_sky(@builtin(vertex_index) index: u32) -> SkyOut {
    let x = f32((index << 1u) & 2u);
    let y = f32(index & 2u);
    var out: SkyOut;
    out.ndc = vec2<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0);
    out.clip = vec4<f32>(out.ndc, 1.0, 1.0);
    return out;
}

@fragment
fn fs_sky(in: SkyOut) -> @location(0) vec4<f32> {
    let way = normalize(
        u.model[2].xyz + in.ndc.x * u.model[0].xyz + in.ndc.y * u.model[1].xyz
    );
    // The light of the air the way goes through, against black space
    let rgb = air_sky(way);
    return vec4<f32>(rgb, 1.0);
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
