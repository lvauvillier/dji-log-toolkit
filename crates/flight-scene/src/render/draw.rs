//! A frame of a view: the uniforms of each draw, then the draws.

use std::f32::consts::FRAC_PI_2;

use super::frame::{Frame, TrackShown};
use super::gpu::Slot;
use super::map::linear;
use super::view::View;
use super::{Renderer, Uniforms};
use crate::geo::{Local, Placement, EARTH_RADIUS};
use crate::globe::Globe;
use crate::math::{self, Mat4, Vec3};
use crate::models;
use crate::tiles::Draped;
use wgpu::util::DeviceExt as _;

/// The opacity of the track where something hides it
const HIDDEN_OPACITY: f32 = 0.35;
/// The opacity of the aircraft as a ghost
const GHOST_OPACITY: f32 = 0.45;

/// Toward the sun: from the south-west, high
const SUN: Vec3 = [-0.45, -0.55, 0.7];
/// The air around the globe: the height of its shell, how much it shows (none without a sky),
/// and the height over which its density falls by a third
const AIR: [f32; 4] = [150_000.0, 1.0, 10_000.0, 0.0];
/// The deep blue of thin air, seen from space against black or over the land straight down
const HAZE: [u8; 4] = [0x2a, 0x5c, 0xd8, 0xff];

impl Renderer {
    /// Writes the uniforms of the frame's draws, then draws it into the view's image
    pub(super) fn draw(
        &self,
        view: &View,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        frame: &Frame,
        size: [u32; 2],
    ) {
        let style = &frame.style;
        let camera = &frame.camera;
        let aspect = size[0] as f32 / size[1] as f32;
        // From the eye: each draw moved by the way from the eye to where its vertices are
        // from, worked out here in full precision, and widened from the scale of its own frame
        // to the camera's
        let view_proj = camera.view_projection(aspect);
        let eye = camera.eye();
        let placed = |placement: Placement| {
            let [x, y] = placement.offset;
            let k = placement.scale as f32;
            Mat4::translation(math::between(eye, [x, y, 0.0])).mul(&Mat4::scaling([k, k, 1.0]))
        };
        let from_eye = |origin: &Local| placed(frame.local.place(origin));
        // On the globe as far as the view has turned into it: what has a frame of its own is
        // bent in the shaders, the aircraft and the home point here
        let globe = Globe {
            local: frame.local,
            transition: frame.globe,
            at: [camera.target[0], camera.target[1]],
        };
        let bent = |origin: &Local| {
            let [x, y] = frame.local.nearest(origin.world());
            [x as f32, y as f32, (1.0 / origin.meters()) as f32, 1.0]
        };
        // The flight, in the frame of its track: the aircraft and the home point moved into
        // the camera's
        let layer = frame.flight.as_ref();
        let flown = layer.map_or(Mat4::IDENTITY, |layer| from_eye(&layer.track.origin));
        let into_view = |layer: &super::frame::FlightLayer, at: Vec3| {
            frame.local.place(&layer.track.origin).apply(at)
        };
        let aircraft = layer.and_then(|layer| {
            let mut pose = layer.aircraft?;
            let at = into_view(layer, pose.position);
            if !globe.faces(camera, math::wide(at)) {
                return None;
            }
            pose.position = globe.bend_f32(at);
            // The stem down to the land under it, as bent
            let ground = globe.bend_f32([at[0], at[1], pose.floor]);
            pose.floor = ground[2] + (pose.position[2] - at[2]);
            Some(pose)
        });
        let home = layer.and_then(|layer| {
            let at = into_view(layer, layer.home?);
            globe
                .faces(camera, math::wide(at))
                .then(|| globe.bend_f32(at))
        });
        // Meters per pixel at a distance, so that a model keeps its size on the screen
        let per_pixel = |at: Vec3| {
            let distance = math::length(camera.from_eye(at)).max(0.1);
            2.0 * distance * (crate::camera::FOV_Y / 2.0).tan() / size[1] as f32
        };
        let sun = math::normalize(SUN);
        let land = frame.map.map_or(style.ground, |palette| palette.land());
        // From the camera's target, seen from the eye; none: so far that nothing fades
        let middle = math::between(eye, camera.target);
        let fog = match frame.fog {
            Some([start, end]) => [middle[0], middle[1], start, end.max(start + 1.0)],
            None => [middle[0], middle[1], 1e30, 2e30],
        };
        let uniforms = |model: Mat4, color: [f32; 4], width: f32| Uniforms {
            view_proj: view_proj.to_cols_array(),
            model: model.to_cols_array(),
            color,
            light: [sun[0], sun[1], sun[2], 0.0],
            // The track's width at one point per pixel is 3.5: the dashes scale with it
            viewport: [
                size[0] as f32,
                size[1] as f32,
                width,
                style.line_width / 3.5,
            ],
            fog_color: linear(style.sky.map_or(style.background, |sky| sky.horizon)),
            fog,
            tint: linear(style.imagery_tint),
            clip: [0.0, 0.0, 1.0, 1.0],
            skin: [0.0, 0.0, 1.0, 1.0],
            origin: [0.0; 4],
            globe: globe.uniform(),
            eye: {
                let eye = globe.eye_from_touch(eye);
                [
                    eye[0] as f32,
                    eye[1] as f32,
                    eye[2] as f32,
                    EARTH_RADIUS as f32,
                ]
            },
            air: [
                AIR[0],
                if style.sky.is_some() { AIR[1] } else { 0.0 },
                AIR[2],
                0.0,
            ],
            air_color: linear(HAZE),
            tile: [0.0; 4],
            dem: [0.0; 4],
        };
        // Gathered, then sent at once: a write of its own each would ask a buffer of its own
        let writes = std::cell::RefCell::new(Vec::new());
        let write = |slot: &Slot, u: Uniforms| {
            writes.borrow_mut().push((slot.buffer.clone(), u));
        };
        let slots = &view.slots;
        let none = [0.0; 4];
        // Each part of the land, with its texture: the map has its own colors
        for (piece, slot) in frame.land.iter().zip(&view.pieces) {
            let mut u = uniforms(from_eye(&piece.terrain.origin), linear(land), 0.0);
            if let Some(skin) = &piece.skin {
                u.light[3] = 1.0;
                if matches!(skin, Draped::Map(_)) {
                    u.tint = [0.0; 4];
                }
            }
            u.clip = piece.rect();
            u.skin = piece.skin_rect();
            u.origin = bent(&piece.terrain.origin);
            let terrain = &piece.terrain;
            let (depth, out) = terrain.skirt();
            u.tile = [
                terrain.width() as f32,
                depth as f32,
                out as f32,
                terrain.origin.meters() as f32,
            ];
            let [x, y, scale] = terrain.on_dem();
            u.dem = [x as f32, y as f32, scale as f32, terrain.cells as f32];
            write(slot, u);
        }
        // The track's, bent from its frame
        let track_origin = layer.map_or([0.0; 4], |layer| bent(&layer.track.origin));
        let track_uniforms = |color: [f32; 4], width: f32| {
            let mut u = uniforms(flown, color, width);
            u.origin = track_origin;
            u
        };
        write(
            &slots.curtain,
            track_uniforms([0.0, 0.0, 0.0, style.curtain_shown], 0.0),
        );
        // Lines take their opacity from the light's last value, below one
        let faded = |mut u: Uniforms, opacity: f32| {
            if opacity < 1.0 {
                u.light[3] = opacity.max(1e-3);
            }
            u
        };
        let shown = style.track_shown.clamp(0.0, 1.0);
        write(
            &slots.casing,
            faded(
                track_uniforms(linear(style.casing), style.line_width + 3.0),
                shown,
            ),
        );
        write(
            &slots.line,
            faded(track_uniforms(none, style.line_width), shown),
        );
        let mut hidden = track_uniforms(none, style.line_width * 0.7);
        hidden.light = [0.0, 0.0, 0.0, HIDDEN_OPACITY * shown.max(1e-3)];
        write(&slots.hidden, hidden);
        // The buildings' light turns with the view: from behind the viewer, on the left
        let (sy, cy) = frame.camera.yaw.sin_cos();
        let (back, left) = ([-sy, -cy], [-cy, sy]);
        let (s35, c35) = 0.6f32.sin_cos();
        // How far each set has risen, in the light's last value
        for (gpu, (buildings, risen)) in view.buildings.iter().zip(&frame.buildings) {
            // On a map, in its color
            let walls = frame.map.map_or(none, |palette| linear(palette.walls()));
            let mut lit = uniforms(from_eye(&buildings.origin), walls, 0.0);
            lit.origin = bent(&buildings.origin);
            lit.light = [
                back[0] * c35 + left[0] * s35,
                back[1] * c35 + left[1] * s35,
                0.0,
                risen.clamp(0.0, 1.0),
            ];
            write(&gpu.slot, lit);
        }
        let mut draw_aircraft = None;
        if let Some(pose) = aircraft {
            let on_screen = per_pixel(pose.position) * style.model_pixels;
            // The model is about two units wide
            let k = style
                .model_meters
                .map_or(on_screen, |meters| (meters / 2.0).max(on_screen / 6.0));
            let model = Mat4::translation(camera.from_eye(pose.position))
                .mul(&Mat4::rotation_z(-pose.yaw))
                .mul(&Mat4::rotation_x(pose.pitch))
                .mul(&Mat4::rotation_y(pose.roll))
                .mul(&Mat4::scaling([k, k, k]));
            // A ghost takes its opacity from the light's last value
            let ghostly = |mut u: Uniforms| {
                if pose.ghost {
                    u.light[3] = GHOST_OPACITY;
                }
                u
            };
            write(&slots.aircraft, ghostly(uniforms(model, none, 0.0)));
            // Each arc turned to its side, clockwise from the nose
            for (side, (slot, color)) in slots.obstacles.iter().zip(pose.obstacles).enumerate() {
                if let Some(color) = color {
                    let turned = model.mul(&Mat4::rotation_z(-(side as f32) * FRAC_PI_2));
                    write(slot, uniforms(turned, linear(color), 0.0));
                }
            }
            if let Some((pitch, heading)) = pose.gimbal {
                // On the aircraft, but turned by the gimbal alone
                let lens = model.transform(models::LENS);
                let camera = Mat4::translation([lens[0], lens[1], lens[2]])
                    .mul(&Mat4::rotation_z(-heading))
                    .mul(&Mat4::rotation_x(pitch.clamp(-1.6, 1.6)))
                    .mul(&Mat4::scaling([k, k, k]));
                write(&slots.camera, ghostly(uniforms(camera, none, 0.0)));
            }
            let floor = pose.floor;
            let height = pose.position[2] - floor;
            if height > 0.5 && !pose.ghost {
                let w = per_pixel(pose.position) * 1.5;
                let stem =
                    Mat4::translation(camera.from_eye([pose.position[0], pose.position[1], floor]))
                        .mul(&Mat4::scaling([w, w, height]));
                write(&slots.stem, uniforms(stem, none, 0.0));
                draw_aircraft = Some(true);
            } else {
                draw_aircraft = Some(false);
            }
        }
        if let Some(home) = home {
            let k = per_pixel(home) * style.model_pixels * 1.6;
            let model = Mat4::translation(camera.from_eye(home)).mul(&Mat4::scaling([k, k, k]));
            write(&slots.home, uniforms(model, none, 0.0));
        }

        // The sky: the camera's right and up, to the edges of the view, and its forward
        if let Some(sky) = style.sky {
            let forward = math::normalize(math::between(eye, camera.target));
            let right = math::cross(forward, [0.0, 0.0, 1.0]);
            // Straight down, the right of its heading
            let right = if math::length(right) < 1e-4 {
                [camera.yaw.cos(), -camera.yaw.sin(), 0.0]
            } else {
                math::normalize(right)
            };
            let up = math::cross(right, forward);
            let half = (crate::camera::FOV_Y / 2.0).tan();
            let basis = Mat4([
                [
                    right[0] * half * aspect,
                    right[1] * half * aspect,
                    right[2] * half * aspect,
                    0.0,
                ],
                [up[0] * half, up[1] * half, up[2] * half, 0.0],
                [forward[0], forward[1], forward[2], 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ]);
            write(&slots.sky, uniforms(basis, linear(sky.zenith), 0.0));
        }

        send(device, encoder, &writes.into_inner());

        let (Some(target), Some(models)) = (&view.target, &view.models) else {
            return;
        };
        let [r, g, b, a] = linear(style.background);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("flight-scene"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.color,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: f64::from(r),
                        g: f64::from(g),
                        b: f64::from(b),
                        a: f64::from(a),
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &target.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });

        if style.sky.is_some() {
            pass.set_pipeline(&self.sky);
            pass.set_bind_group(0, &slots.sky.group, &[]);
            pass.draw(0..3, 0..1);
        }

        pass.set_pipeline(&self.terrain);
        for (piece, slot) in frame.land.iter().zip(&view.pieces) {
            let terrain = &piece.terrain;
            let (north, south) = terrain.caps();
            let key = (terrain.cells, north, south);
            let Some((_, grid)) = view.grids.iter().find(|(k, _)| *k == key) else {
                continue;
            };
            let heights = match &terrain.dem {
                Some(dem) => {
                    let Some(gpu) = view
                        .dems
                        .iter()
                        .find(|d| std::sync::Arc::ptr_eq(&d.of, dem))
                    else {
                        continue;
                    };
                    &gpu.heights
                }
                None => &self.sea_level,
            };
            let skin = piece
                .skin
                .as_ref()
                .and_then(|skin| view.skins.iter().find(|s| s.of.same(skin)));
            pass.set_bind_group(0, &slot.group, &[]);
            pass.set_bind_group(1, skin.map_or(&self.blank, |s| &s.image), &[]);
            pass.set_bind_group(2, heights, &[]);
            grid.draw(&mut pass, u32::MAX);
        }

        let shown = layer
            .zip(view.track.as_ref())
            .and_then(|(layer, track)| match layer.shown {
                TrackShown::All => Some((track, u32::MAX)),
                TrackShown::Until(t) => Some((track, track.of.segments_until(Some(t)) as u32)),
                TrackShown::Trail { .. } => view.trail.as_ref().map(|t| (&t.gpu, u32::MAX)),
                TrackShown::Hidden => None,
            });
        if let Some((track, segments)) = shown {
            let count = segments.saturating_mul(6);
            pass.set_pipeline(&self.casing);
            pass.set_bind_group(0, &slots.casing.group, &[]);
            track.line.draw(&mut pass, count);
            pass.set_pipeline(&self.line);
            pass.set_bind_group(0, &slots.line.group, &[]);
            track.line.draw(&mut pass, count);
        }

        pass.set_pipeline(&self.solid);
        if home.is_some() {
            pass.set_bind_group(0, &slots.home.group, &[]);
            models.home.draw(&mut pass, u32::MAX);
        }
        if draw_aircraft == Some(true) {
            pass.set_bind_group(0, &slots.stem.group, &[]);
            models.stem.draw(&mut pass, u32::MAX);
        }

        pass.set_pipeline(&self.buildings);
        for (gpu, (_, risen)) in view.buildings.iter().zip(&frame.buildings) {
            if *risen > 0.0 {
                pass.set_bind_group(0, &gpu.slot.group, &[]);
                gpu.mesh.draw(&mut pass, u32::MAX);
            }
        }
        // The track where the buildings or the terrain hide it
        if let Some((track, segments)) = shown {
            pass.set_pipeline(&self.hidden);
            pass.set_bind_group(0, &slots.hidden.group, &[]);
            track.line.draw(&mut pass, segments.saturating_mul(6));
        }

        // Over everything opaque
        if let Some((track, segments)) = shown.filter(|_| style.curtain_shown > 0.0) {
            pass.set_pipeline(&self.curtain);
            pass.set_bind_group(0, &slots.curtain.group, &[]);
            track.curtain.draw(&mut pass, segments.saturating_mul(6));
        }
        drop(pass);

        // The aircraft and its camera last, over the whole scene: on a depth of their own, so
        // that neither the track nor the terrain hides them
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("flight-scene aircraft"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.color,
                depth_slice: None,
                resolve_target: Some(&target.resolved),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Discard,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &target.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        if let (Some(pose), true) = (aircraft, draw_aircraft.is_some()) {
            let pipelines = if pose.ghost {
                vec![&self.ghost_depth, &self.ghost]
            } else {
                vec![&self.solid]
            };
            for pipeline in pipelines {
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, &slots.aircraft.group, &[]);
                models.aircraft.draw(&mut pass, u32::MAX);
                if pose.gimbal.is_some() {
                    pass.set_bind_group(0, &slots.camera.group, &[]);
                    models.camera.draw(&mut pass, u32::MAX);
                }
            }
            // The arcs of the obstacles after it, so that it hides them where it is nearer
            pass.set_pipeline(&self.tinted);
            for (slot, color) in slots.obstacles.iter().zip(pose.obstacles) {
                if color.is_some() {
                    pass.set_bind_group(0, &slot.group, &[]);
                    models.arc.draw(&mut pass, u32::MAX);
                }
            }
        }
    }
}

/// Sends the uniforms of a frame into their buffers: all in one buffer, then copied from it
fn send(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    writes: &[(wgpu::Buffer, Uniforms)],
) {
    if writes.is_empty() {
        return;
    }
    let all: Vec<Uniforms> = writes.iter().map(|(_, u)| *u).collect();
    let upload = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("flight-scene uniforms upload"),
        contents: bytemuck::cast_slice(&all),
        usage: wgpu::BufferUsages::COPY_SRC,
    });
    let size = std::mem::size_of::<Uniforms>() as u64;
    for (index, (buffer, _)) in writes.iter().enumerate() {
        encoder.copy_buffer_to_buffer(&upload, index as u64 * size, buffer, 0, size);
    }
}
