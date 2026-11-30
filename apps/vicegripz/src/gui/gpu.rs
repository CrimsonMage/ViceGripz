//! Models drawn on the GPU inside the window: a vertex and an index
//! buffer per model, drawn once per placement in view (instanced), with
//! a depth buffer, lit by the normals, coloured by a texture where the
//! model's material names one. In the flat mode a model is its points
//! alone, each placement has one colour, and the light comes from the
//! face's own normal (taken from the screen-space slopes of its points).
//!
//! The shading (`look.rs`'s families): a part is drawn by its family —
//! paint under a clear coat, chrome, glass, lamps, rubber, decals, skin,
//! hair, eyes, cloth, jewellery, a weapon's metal, a lens — with a key,
//! a fill and a hemisphere of light, normal maps (their frame taken from
//! the screen-space slopes of the surface: the meshes' tangents are not
//! read), a specular term, a reflection of a sky gradient, two-sided;
//! glass, decals, hair and lenses blended after the solid parts, the
//! farthest first. [`STUDIO`] off is the plain path as it was.
//!
//! Everything here runs in egui's paint callback, where the window's
//! OpenGL context is current. What is to be uploaded waits in [`Gpu`]
//! until then; a frame uploads a bounded amount.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use eframe::glow::{self, HasContext as _};
use vg_content::look::{Family, Look, tint};
use vg_content::pixels::Image;
use vg_content::raster;
use vg_content::scene::Loaded;

/// Floats a vertex takes: position, normal, the texture coordinates of
/// the colour and of the second layer, the second layer's share and the
/// ambient occlusion; in the flat mode the position alone.
const VERTEX: usize = 12;
pub const FLAT_VERTEX: usize = 3;
/// Floats an instance takes: three rows of four, then its colour.
pub const INSTANCE: usize = 16;

/// The shading by families, in every view (on by default); off draws
/// the plain path as it was.
pub static STUDIO: AtomicBool = AtomicBool::new(true);

/// The switch between the families' shading and the plain path, in the
/// row above every 3D view.
pub fn shading_switch(ui: &mut eframe::egui::Ui) {
    let mut studio = STUDIO.load(Ordering::Relaxed);
    if super::kit::toggle(ui, &mut studio, super::kit::glyph::LIGHT, "Studio", "Studio shading by the materials' families (paint, glass, skin, ...); off: the plain path") {
        STUDIO.store(studio, Ordering::Relaxed);
    }
}

/// What the families' shading takes from the view: the tints by number
/// (`look::tint`), whether lamps are lit, how much grime shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Shading {
    pub tints: [[f32; 3]; tint::COUNT],
    pub lights: bool,
    pub dirt: f32,
}

impl Default for Shading {
    fn default() -> Shading {
        let mut tints = [[0.72, 0.72, 0.72]; tint::COUNT];
        tints[usize::from(tint::PRIMARY)] = [0.55, 0.05, 0.05];
        tints[usize::from(tint::SECONDARY)] = [0.12, 0.12, 0.13];
        tints[usize::from(tint::SKIN)] = [0.78, 0.57, 0.45];
        tints[usize::from(tint::HAIR)] = [0.18, 0.11, 0.07];
        tints[usize::from(tint::FINISH)] = [0.16, 0.16, 0.17];
        Shading { tints, lights: false, dirt: 0.0 }
    }
}

/// A range of a model's indices and how it is drawn; the middle of its
/// points (to draw blended parts the farthest first).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Part {
    pub first: u32,
    pub count: u32,
    pub look: Look,
    pub centre: [f32; 3],
}

impl Part {
    fn plain(first: u32, count: u32) -> Part {
        Part {
            first,
            count,
            look: Look::default(),
            centre: [0.0; 3],
        }
    }
}

/// The middle of the box about `points`.
fn centre(points: &[[f32; 3]]) -> [f32; 3] {
    let mut low = [f32::MAX; 3];
    let mut high = [f32::MIN; 3];
    for p in points {
        for a in 0..3 {
            low[a] = low[a].min(p[a]);
            high[a] = high[a].max(p[a]);
        }
    }
    if points.is_empty() { [0.0; 3] } else { std::array::from_fn(|a| (low[a] + high[a]) * 0.5) }
}

/// A model as the GPU takes it: vertices of all its meshes in one
/// buffer, indices in another, and the range of each mesh with the
/// textures it is drawn with.
pub struct CpuModel {
    pub vertices: Vec<f32>,
    pub indices: Vec<u32>,
    pub parts: Vec<Part>,
    /// Floats per vertex: [`VERTEX`], or [`FLAT_VERTEX`] for the flat mode.
    pub stride: usize,
}

impl CpuModel {
    /// `looks` gives how each of the model's parts is drawn.
    pub fn new(model: &Loaded, looks: &[Look]) -> CpuModel {
        let mut out = CpuModel {
            vertices: Vec::new(),
            indices: Vec::new(),
            parts: Vec::new(),
            stride: VERTEX,
        };
        for (n, part) in model.parts.iter().enumerate() {
            let mesh = &part.mesh;
            let look = looks.get(n).copied().unwrap_or_default();
            let base = (out.vertices.len() / VERTEX) as u32;
            let first = out.indices.len() as u32;
            let set = |s: u8| if s == 1 && !mesh.uvs2.is_empty() { &mesh.uvs2 } else { &mesh.uvs };
            let (colour_uvs, layer_uvs) = (set(look.colour_set), set(look.layer_set));
            // The first colour stream's red is the ambient occlusion on the
            // world's meshes (mostly open: 255, down to some 50); a stream
            // whose red is dark on the whole (a vehicle's: 0) means
            // something else and occludes nothing.
            let red: u64 = mesh.colours.iter().map(|c| u64::from(c[0])).sum();
            let occludes = red >= mesh.colours.len() as u64 * 64;
            for (i, p) in mesh.points.iter().enumerate() {
                let n = mesh.normals.get(i).copied().unwrap_or([0.0, 0.0, 1.0]);
                let uv = colour_uvs.get(i).copied().unwrap_or([0.0, 0.0]);
                let uv2 = layer_uvs.get(i).copied().unwrap_or(uv);
                let share = mesh.blend.get(i).map_or(0.0, |c| f32::from(c[0]) / 255.0);
                let open = mesh.colours.get(i).filter(|_| occludes).map_or(1.0, |c| f32::from(c[0]) / 255.0);
                out.vertices.extend_from_slice(&[
                    p[0], p[1], p[2], n[0], n[1], n[2], uv[0], uv[1], uv2[0], uv2[1], share, open,
                ]);
            }
            out.indices
                .extend(mesh.triangles.iter().flatten().map(|&i| i + base));
            // Without coordinates no texture is read; the family and the
            // tint stay.
            let look = if colour_uvs.is_empty() { Look { family: look.family, tint: look.tint, ..Look::default() } } else { look };
            out.parts.push(Part {
                first,
                count: mesh.triangles.len() as u32 * 3,
                look,
                centre: centre(&mesh.points),
            });
        }
        out
    }

    /// The model for the flat mode: points and triangles of all its
    /// meshes as one part, no normals, no texture coordinates.
    pub fn flat(model: &Loaded) -> CpuModel {
        let mut out = CpuModel {
            vertices: Vec::new(),
            indices: Vec::new(),
            parts: Vec::new(),
            stride: FLAT_VERTEX,
        };
        for part in &model.parts {
            let base = (out.vertices.len() / FLAT_VERTEX) as u32;
            out.vertices.extend(part.mesh.points.iter().flatten());
            out.indices.extend(part.mesh.triangles.iter().flatten().map(|&i| i + base));
        }
        out.parts.push(Part::plain(0, out.indices.len() as u32));
        out
    }

    /// A marker: a diamond (two four-sided pyramids) one unit high and
    /// half a unit across, standing on its lower tip at the origin.
    pub fn marker() -> CpuModel {
        let vertices = vec![
            0.0, 0.0, 0.0, //
            0.25, 0.0, 0.5, //
            0.0, 0.25, 0.5, //
            -0.25, 0.0, 0.5, //
            0.0, -0.25, 0.5, //
            0.0, 0.0, 1.0,
        ];
        let indices = vec![0, 2, 1, 0, 3, 2, 0, 4, 3, 0, 1, 4, 5, 1, 2, 5, 2, 3, 5, 3, 4, 5, 4, 1];
        CpuModel {
            parts: vec![Part::plain(0, indices.len() as u32)],
            vertices,
            indices,
            stride: FLAT_VERTEX,
        }
    }

    pub fn bytes(&self) -> usize {
        self.vertices.len() * 4 + self.indices.len() * 4
    }

    pub fn triangles(&self) -> usize {
        self.indices.len() / 3
    }
}

struct GpuModel {
    stride: usize,
    vao: glow::VertexArray,
    vertices: glow::Buffer,
    indices: glow::Buffer,
    parts: Vec<Part>,
    bytes: usize,
}

/// What one frame draws: per model the placements in view.
#[derive(Default)]
pub struct Frame {
    /// The camera's matrix to clip space, rows first.
    pub clip: [[f32; 4]; 4],
    /// (model, first instance, instances).
    pub draws: Vec<(u64, u32, u32)>,
    /// The instances' matrices, twelve floats each.
    pub instances: Vec<f32>,
    pub wire: bool,
    pub textured: bool,
    /// One colour per instance, lit by the face's normal.
    pub flat: bool,
    /// Where the eye is (the flat mode turns faces toward it).
    pub eye: [f32; 3],
    /// 1 / log2(far + 1) for a logarithmic depth (perspective), 0 for
    /// the matrix's own depth (seen from above).
    pub log_depth: f32,
}

struct Program {
    program: glow::Program,
    studio: Option<glow::UniformLocation>,
    family: Option<glow::UniformLocation>,
    tinted: Option<glow::UniformLocation>,
    has_normal: Option<glow::UniformLocation>,
    has_specular: Option<glow::UniformLocation>,
    has_emissive: Option<glow::UniformLocation>,
    lights: Option<glow::UniformLocation>,
    dirt_level: Option<glow::UniformLocation>,
    pass: Option<glow::UniformLocation>,
    clip: Option<glow::UniformLocation>,
    sun: Option<glow::UniformLocation>,
    textured: Option<glow::UniformLocation>,
    layered: Option<glow::UniformLocation>,
    dirty: Option<glow::UniformLocation>,
    tint: Option<glow::UniformLocation>,
    flat: Option<glow::UniformLocation>,
    eye: Option<glow::UniformLocation>,
    log_depth: Option<glow::UniformLocation>,
    instances: glow::Buffer,
}

/// Bytes uploaded in one frame at most, and the time spent uploading
/// after which no more is begun, so that a frame stays short (one model
/// or texture is always taken, so a large one still gets there).
const UPLOAD_PER_FRAME: usize = 24 << 20;
const UPLOAD_TIME: std::time::Duration = std::time::Duration::from_millis(3);

/// The models and textures on the GPU, and those waiting to get there.
#[derive(Default)]
pub struct Gpu {
    program: Option<Program>,
    models: HashMap<u64, GpuModel>,
    textures: HashMap<u64, (glow::Texture, usize)>,
    waiting_models: Vec<(u64, CpuModel)>,
    waiting_textures: Vec<(u64, Image)>,
    /// Everything is to be dropped at the next frame.
    clear: bool,
    /// Models to drop at the next frame (with the textures no other
    /// model uses).
    evicted: Vec<u64>,
    /// What went wrong, if the shaders did not build.
    pub error: Option<String>,
    /// Bytes on the GPU: models, textures.
    pub model_bytes: usize,
    pub texture_bytes: usize,
    /// Triangles and instances the last frame drew.
    pub drawn: (u64, u64),
    /// The tints, lamps and grime the families' shading takes.
    pub shading: Shading,
}

const VERTEX_SHADER: &str = r"#version 330
uniform mat4 u_clip;
layout(location = 0) in vec3 a_position;
layout(location = 1) in vec3 a_normal;
layout(location = 2) in vec2 a_uv;
layout(location = 7) in vec2 a_uv2;
layout(location = 8) in vec2 a_shade;
layout(location = 3) in vec4 a_row0;
layout(location = 4) in vec4 a_row1;
layout(location = 5) in vec4 a_row2;
layout(location = 6) in vec4 a_colour;
out vec3 v_normal;
out vec2 v_uv;
out vec2 v_uv2;
out vec2 v_shade;
out vec3 v_world;
out vec4 v_colour;
out float v_depth;
void main() {
    vec4 p = vec4(a_position, 1.0);
    vec3 world = vec3(dot(a_row0, p), dot(a_row1, p), dot(a_row2, p));
    v_normal = vec3(dot(a_row0.xyz, a_normal), dot(a_row1.xyz, a_normal), dot(a_row2.xyz, a_normal));
    v_uv = a_uv;
    v_uv2 = a_uv2;
    v_shade = a_shade;
    v_world = world;
    v_colour = a_colour;
    vec4 clip = u_clip * vec4(world, 1.0);
    v_depth = clip.w;
    // The matrix gives depth 0 to 1; OpenGL wants -1 to 1.
    gl_Position = vec4(clip.xy, 2.0 * clip.z - clip.w, clip.w);
}
";

const FRAGMENT_SHADER: &str = r"#version 330
uniform sampler2D u_texture;
uniform sampler2D u_layer;
uniform sampler2D u_dirt;
uniform sampler2D u_normal;
uniform sampler2D u_specular;
uniform sampler2D u_emissive;
uniform int u_textured;
uniform int u_layered;
uniform int u_dirty;
uniform vec3 u_tint;
uniform vec3 u_sun;
uniform int u_flat;
uniform vec3 u_eye;
uniform float u_log_depth;
uniform int u_studio;
uniform int u_family;
uniform int u_tinted;
uniform int u_has_normal;
uniform int u_has_specular;
uniform int u_has_emissive;
uniform int u_lights;
uniform float u_dirt_level;
uniform int u_pass;
in float v_depth;
in vec3 v_normal;
in vec2 v_uv;
in vec2 v_uv2;
in vec2 v_shade;
in vec3 v_world;
in vec4 v_colour;
out vec4 o_colour;

const int PLAIN = 0;
const int PAINT = 1;
const int CHROME = 2;
const int GLASS = 3;
const int LAMP = 4;
const int RUBBER = 5;
const int DECAL = 6;
const int SKIN = 7;
const int HAIR = 8;
const int EYE = 9;
const int CLOTH = 10;
const int JEWEL = 11;
const int GUN = 12;
const int LENS = 13;

// A sky gradient for reflections: ground below, a bright zenith.
vec3 sky(vec3 d) {
    float t = clamp(d.z * 0.5 + 0.5, 0.0, 1.0);
    vec3 c = mix(vec3(0.20, 0.18, 0.16), vec3(0.62, 0.74, 0.92), smoothstep(0.35, 0.65, t));
    return c + vec3(0.9) * pow(max(d.z, 0.0), 12.0);
}

void main() {
    // A logarithmic depth: a 24-bit buffer over a near plane of a tenth
    // of a metre and a far of kilometres holds a centimetre at a hundred
    // metres and decimetres at the horizon only this way. With the
    // matrix's depth the road over the ground, a sign on a wall and the
    // layers of a building fought, and flickered as the eye moved.
    gl_FragDepth = u_log_depth > 0.0 ? log2(1.0 + max(v_depth, 0.0)) * u_log_depth : gl_FragCoord.z;
    if (u_flat != 0) {
        // The face's own normal, turned toward the eye.
        vec3 n = normalize(cross(dFdx(v_world), dFdy(v_world)));
        if (dot(n, u_eye - v_world) < 0.0) n = -n;
        float lit = dot(n, u_sun);
        float light = AMBIENT + (1.0 - AMBIENT) * max(lit, 0.0) + 0.12 * max(-lit, 0.0);
        o_colour = vec4(v_colour.rgb * light, 1.0);
        return;
    }
    vec4 colour = vec4(u_tinted != 0 ? u_tint : vec3(0.78), 1.0);
    if (u_textured != 0) {
        colour = texture(u_texture, v_uv);
        // A texel that is nearly clear is a hole (leaves, fences); hair
        // is cut at half in its solid pass and blended below that after.
        bool soft = u_studio != 0 && (u_family == HAIR || u_family == DECAL);
        if (!soft && colour.a < 0.19) discard;
        if (u_studio != 0 && u_family == HAIR && (u_pass == 0) != (colour.a >= 0.5)) discard;
        // The second layer by the mesh's blend stream, the grime
        // multiplied in (look.rs).
        if (u_layered != 0) colour.rgb = mix(colour.rgb, texture(u_layer, v_uv2).rgb, v_shade.x);
        if (u_dirty != 0) colour.rgb *= mix(vec3(1.0), texture(u_dirt, v_uv).rgb, u_studio != 0 && u_family == PAINT ? u_dirt_level : 1.0);
        if (u_tinted != 0 && u_studio != 0 && (u_family == HAIR || u_family == CLOTH || u_family == GUN)) colour.rgb *= u_tint * 1.6;
    }
    if (u_studio == 0) {
        float direct = dot(normalize(v_normal), u_sun);
        // The mesh's ambient occlusion darkens the ambient light only.
        float light = AMBIENT * v_shade.y + (1.0 - AMBIENT) * max(direct, 0.0) + 0.12 * max(-direct, 0.0);
        o_colour = vec4(colour.rgb * light, 1.0);
        return;
    }
    int f = u_family;
    vec3 view = normalize(u_eye - v_world);
    vec3 n = normalize(v_normal);
    // Two-sided: a face seen from behind is lit as its back.
    if (!gl_FrontFacing) n = -n;
    if (u_has_normal != 0) {
        // The normal map's frame from the slopes of the surface and of
        // its coordinates across the screen.
        vec3 dp1 = dFdx(v_world), dp2 = dFdy(v_world);
        vec2 duv1 = dFdx(v_uv), duv2 = dFdy(v_uv);
        vec3 dp2perp = cross(dp2, n), dp1perp = cross(n, dp1);
        vec3 t = dp2perp * duv1.x + dp1perp * duv2.x;
        vec3 b = dp2perp * duv1.y + dp1perp * duv2.y;
        float scale = inversesqrt(max(max(dot(t, t), dot(b, b)), 1e-20));
        vec2 xy = texture(u_normal, v_uv).rg * 2.0 - 1.0;
        float z = sqrt(max(1.0 - dot(xy, xy), 0.0));
        vec3 bent = normalize(t * scale * xy.x - b * scale * xy.y + n * z);
        // At part strength: the frame from the slopes is rough where the
        // coordinates are stretched. Skin, whose colour maps are not on
        // disk, takes its map nearly whole: its relief is all the detail
        // it shows.
        if (dot(bent, bent) > 0.5) n = normalize(mix(n, bent, f == SKIN ? 0.9 : 0.6));
    }
    float cavity = 1.0;
    float glossy = 1.0;
    if (u_has_specular != 0) {
        // What a specular map holds differs by shader: on cloth and on
        // a weapon's body its red reads as the cavities; elsewhere its
        // green is taken for the gloss, and on skin it is left alone.
        vec4 s = texture(u_specular, v_uv);
        if (u_family == CLOTH || u_family == GUN) cavity = mix(0.55, 1.0, s.r);
        else if (u_family != SKIN && u_family != EYE && u_family != HAIR) glossy = mix(0.5, 1.3, s.g);
    }
    vec3 albedo = colour.rgb;
    if (f == RUBBER) albedo = u_textured != 0 ? colour.rgb * 0.55 : vec3(0.05);
    if (f == CHROME) albedo = u_textured != 0 ? colour.rgb : vec3(0.75);
    if (f == JEWEL && u_textured == 0) albedo = vec3(0.8, 0.7, 0.45);
    if ((f == CLOTH || f == GUN) && u_textured == 0) albedo = (u_tinted != 0 ? u_tint : vec3(0.5)) * cavity;
    // Exponent and strength of the highlight; how much of the sky shows.
    float power = 32.0, strength = 0.12, mirror = 0.0;
    if (f == PAINT) { power = 140.0; strength = 0.7; mirror = 0.06; }
    else if (f == CHROME) { power = 220.0; strength = 1.0; mirror = 0.8; }
    else if (f == GLASS || f == LENS) { power = 180.0; strength = 0.9; mirror = 0.15; }
    else if (f == LAMP) { power = 120.0; strength = 0.6; mirror = 0.1; }
    else if (f == RUBBER) { power = 10.0; strength = 0.05; }
    else if (f == SKIN) { power = 22.0; strength = 0.16; }
    else if (f == HAIR) { power = 40.0; strength = 0.2; }
    else if (f == EYE) { power = 400.0; strength = 1.4; mirror = 0.1; }
    else if (f == CLOTH) { power = 8.0; strength = 0.05; }
    else if (f == JEWEL) { power = 160.0; strength = 1.0; mirror = 0.55; }
    else if (f == GUN) { power = 70.0; strength = 0.4; mirror = 0.08; }
    float fresnel = pow(1.0 - max(dot(n, view), 0.0), 5.0);
    vec3 key = normalize(u_sun);
    vec3 fill = normalize(vec3(-key.x, -key.y, 0.35));
    float ndl = dot(n, key);
    // Skin and hair take the light softly round their edge.
    float wrap = (f == SKIN || f == HAIR) ? 0.45 : 0.0;
    float diffuse = max((ndl + wrap) / (1.0 + wrap), 0.0);
    vec3 hemisphere = mix(vec3(0.30, 0.27, 0.24), vec3(0.55, 0.62, 0.72), n.z * 0.5 + 0.5);
    vec3 light = hemisphere * (0.55 + 0.45 * v_shade.y) + vec3(1.0, 0.97, 0.9) * diffuse * 0.85 + vec3(0.55, 0.62, 0.75) * max(dot(n, fill), 0.0) * 0.3;
    if (f == SKIN) light += vec3(0.25, 0.06, 0.03) * max(1.0 - abs(ndl) * 2.0, 0.0) * 0.5;
    vec3 half_way = normalize(key + view);
    float highlight = pow(max(dot(n, half_way), 0.0), power * glossy) * strength * glossy * (ndl > 0.0 ? 1.0 : 0.0);
    // A rim from behind the model, to read its outline.
    float rim = pow(1.0 - max(dot(n, view), 0.0), 3.0) * 0.18;
    vec3 reflected = sky(reflect(-view, n));
    vec3 lit = albedo * light * cavity + vec3(highlight) + vec3(rim);
    if (f == CHROME) lit = mix(lit, albedo * reflected * 1.2 + vec3(highlight), mirror);
    else if (mirror > 0.0) lit += reflected * (mirror + 0.5 * fresnel * (f == PAINT ? 1.0 : 0.6));
    if (f == LAMP && u_lights != 0) lit += (u_has_emissive != 0 ? texture(u_emissive, v_uv).rgb : albedo) * 1.6 + vec3(0.15);
    else if (u_has_emissive != 0 && (f == GUN || f == LENS)) lit += texture(u_emissive, v_uv).rgb;
    float alpha = 1.0;
    if (f == GLASS) { alpha = clamp(0.28 + 0.6 * fresnel, 0.0, 0.92); lit = mix(lit, lit * vec3(0.55, 0.62, 0.66), 0.5); }
    else if (f == LENS) alpha = clamp(0.35 + 0.5 * fresnel, 0.0, 0.92);
    else if (f == DECAL) alpha = u_textured != 0 ? colour.a : 0.0;
    else if (f == HAIR) alpha = u_pass == 0 ? 1.0 : colour.a;
    if (alpha < 0.01) discard;
    o_colour = vec4(lit, alpha);
}
";

impl Gpu {
    /// Has the model `key` drawn from the next frame on.
    pub fn add_model(&mut self, key: u64, model: CpuModel) {
        self.waiting_models.push((key, model));
    }

    pub fn add_texture(&mut self, id: u64, image: Image) {
        self.waiting_textures.push((id, image));
    }

    /// Drops every model and texture (at the next frame).
    pub fn clear(&mut self) {
        self.waiting_models.clear();
        self.waiting_textures.clear();
        self.clear = true;
    }

    /// Whether everything given is on the GPU.
    pub fn settled(&self) -> bool {
        self.waiting_models.is_empty() && self.waiting_textures.is_empty()
    }

    /// Whether the model `key` is on the GPU (and not about to be
    /// dropped with everything).
    pub fn has_model(&self, key: u64) -> bool {
        !self.clear && self.models.contains_key(&key)
    }

    /// Whether the model `key` is on the GPU or on the way there.
    pub fn has_or_waits(&self, key: u64) -> bool {
        self.has_model(key) || self.waiting_models.iter().any(|(k, _)| *k == key)
    }

    /// The models on the GPU: their keys and bytes.
    pub fn models(&self) -> impl Iterator<Item = (u64, usize)> + '_ {
        self.models.iter().filter(|_| !self.clear).map(|(k, m)| (*k, m.bytes))
    }

    /// The textures on the GPU or on the way there.
    pub fn texture_ids(&self) -> impl Iterator<Item = u64> + '_ {
        let kept = self.textures.keys().filter(|_| !self.clear);
        kept.chain(self.waiting_textures.iter().map(|(id, _)| id)).copied()
    }

    /// Drops the models `keys` at the next frame, and with them the
    /// textures no model left uses.
    pub fn evict(&mut self, keys: impl IntoIterator<Item = u64>) {
        self.evicted.extend(keys);
    }

    pub fn textures(&self) -> usize {
        self.textures.len()
    }

    fn build_program(gl: &glow::Context) -> Result<Program, String> {
        // SAFETY: the calls below are plain OpenGL on the context that is
        // current in the paint callback; every object passed was made by
        // this context.
        unsafe {
            let program = gl.create_program()?;
            let fragment = FRAGMENT_SHADER.replace("AMBIENT", &format!("{:.3}", raster::AMBIENT));
            for (kind, source) in [
                (glow::VERTEX_SHADER, VERTEX_SHADER),
                (glow::FRAGMENT_SHADER, fragment.as_str()),
            ] {
                let shader = gl.create_shader(kind)?;
                gl.shader_source(shader, source);
                gl.compile_shader(shader);
                if !gl.get_shader_compile_status(shader) {
                    return Err(gl.get_shader_info_log(shader));
                }
                gl.attach_shader(program, shader);
                gl.delete_shader(shader);
            }
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                return Err(gl.get_program_info_log(program));
            }
            gl.use_program(Some(program));
            for (name, unit) in [("u_texture", 0), ("u_layer", 1), ("u_dirt", 2), ("u_normal", 3), ("u_specular", 4), ("u_emissive", 5)] {
                gl.uniform_1_i32(gl.get_uniform_location(program, name).as_ref(), unit);
            }
            gl.use_program(None);
            Ok(Program {
                studio: gl.get_uniform_location(program, "u_studio"),
                family: gl.get_uniform_location(program, "u_family"),
                tinted: gl.get_uniform_location(program, "u_tinted"),
                has_normal: gl.get_uniform_location(program, "u_has_normal"),
                has_specular: gl.get_uniform_location(program, "u_has_specular"),
                has_emissive: gl.get_uniform_location(program, "u_has_emissive"),
                lights: gl.get_uniform_location(program, "u_lights"),
                dirt_level: gl.get_uniform_location(program, "u_dirt_level"),
                pass: gl.get_uniform_location(program, "u_pass"),
                clip: gl.get_uniform_location(program, "u_clip"),
                sun: gl.get_uniform_location(program, "u_sun"),
                textured: gl.get_uniform_location(program, "u_textured"),
                layered: gl.get_uniform_location(program, "u_layered"),
                dirty: gl.get_uniform_location(program, "u_dirty"),
                tint: gl.get_uniform_location(program, "u_tint"),
                flat: gl.get_uniform_location(program, "u_flat"),
                eye: gl.get_uniform_location(program, "u_eye"),
                log_depth: gl.get_uniform_location(program, "u_log_depth"),
                instances: gl.create_buffer()?,
                program,
            })
        }
    }

    fn upload_model(gl: &glow::Context, model: &CpuModel) -> Result<GpuModel, String> {
        // SAFETY: as in `build_program`; the slices outlive the calls.
        unsafe {
            let vao = gl.create_vertex_array()?;
            gl.bind_vertex_array(Some(vao));
            let vertices = gl.create_buffer()?;
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vertices));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes_of(&model.vertices), glow::STATIC_DRAW);
            let stride = (model.stride * 4) as i32;
            let attributes: &[(u32, i32, i32)] = if model.stride == VERTEX {
                &[(0, 3, 0), (1, 3, 12), (2, 2, 24), (7, 2, 32), (8, 2, 40)]
            } else {
                &[(0, 3, 0)]
            };
            for &(location, size, offset) in attributes {
                gl.enable_vertex_attrib_array(location);
                gl.vertex_attrib_pointer_f32(location, size, glow::FLOAT, false, stride, offset);
            }
            let indices = gl.create_buffer()?;
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(indices));
            gl.buffer_data_u8_slice(
                glow::ELEMENT_ARRAY_BUFFER,
                bytes_of(&model.indices),
                glow::STATIC_DRAW,
            );
            gl.bind_vertex_array(None);
            Ok(GpuModel {
                stride: model.stride,
                vao,
                vertices,
                indices,
                parts: model.parts.clone(),
                bytes: model.bytes(),
            })
        }
    }

    fn upload_texture(gl: &glow::Context, image: &Image) -> Result<glow::Texture, String> {
        // SAFETY: as in `build_program`; the picture holds four bytes a
        // texel for its width and height.
        unsafe {
            let texture = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            let level = |n: i32, image: &Image| {
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    n,
                    glow::RGBA8 as i32,
                    image.width as i32,
                    image.height as i32,
                    0,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(Some(&image.rgba)),
                );
            };
            level(0, image);
            if cuts_holes(image) {
                for (n, mip) in coverage_mips(image).iter().enumerate() {
                    level(n as i32 + 1, mip);
                }
            } else {
                gl.generate_mipmap(glow::TEXTURE_2D);
            }
            for (name, value) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR_MIPMAP_LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::REPEAT),
                (glow::TEXTURE_WRAP_T, glow::REPEAT),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, name, value as i32);
            }
            Ok(texture)
        }
    }

    fn drop_all(&mut self, gl: &glow::Context) {
        // SAFETY: the objects were made by this context and are not used
        // after this.
        unsafe {
            for (_, model) in self.models.drain() {
                gl.delete_vertex_array(model.vao);
                gl.delete_buffer(model.vertices);
                gl.delete_buffer(model.indices);
            }
            for (_, (texture, _)) in self.textures.drain() {
                gl.delete_texture(texture);
            }
        }
        (self.model_bytes, self.texture_bytes) = (0, 0);
        self.clear = false;
    }

    fn drop_evicted(&mut self, gl: &glow::Context) {
        if self.evicted.is_empty() {
            return;
        }
        let keys = std::mem::take(&mut self.evicted);
        // SAFETY: as in `drop_all`.
        unsafe {
            for key in keys {
                if let Some(model) = self.models.remove(&key) {
                    gl.delete_vertex_array(model.vao);
                    gl.delete_buffer(model.vertices);
                    gl.delete_buffer(model.indices);
                    self.model_bytes -= model.bytes;
                }
            }
            let used: std::collections::HashSet<u64> = self
                .models
                .values()
                .flat_map(|m| m.parts.iter().flat_map(|p| p.look.ids()))
                .chain(self.waiting_models.iter().flat_map(|(_, m)| m.parts.iter().flat_map(|p| p.look.ids())))
                .collect();
            let unused: Vec<u64> = self.textures.keys().filter(|id| !used.contains(id)).copied().collect();
            for id in unused {
                if let Some((texture, bytes)) = self.textures.remove(&id) {
                    gl.delete_texture(texture);
                    self.texture_bytes -= bytes;
                }
            }
        }
    }

    /// Moves waiting models and textures to the GPU, a bounded amount.
    fn upload(&mut self, gl: &glow::Context) {
        let mut budget = UPLOAD_PER_FRAME as isize;
        let started = std::time::Instant::now();
        let time_left = || started.elapsed() < UPLOAD_TIME;
        while budget > 0 && time_left() && !self.waiting_textures.is_empty() {
            let (id, image) = self.waiting_textures.remove(0);
            let bytes = image.rgba.len() * 4 / 3;
            budget -= bytes as isize;
            super::frames::uploaded(bytes);
            match Self::upload_texture(gl, &image) {
                Ok(texture) => {
                    self.texture_bytes += bytes;
                    self.textures.insert(id, (texture, bytes));
                }
                Err(e) => self.error = Some(e),
            }
        }
        while budget > 0 && time_left() && !self.waiting_models.is_empty() {
            let (key, model) = self.waiting_models.remove(0);
            budget -= model.bytes() as isize;
            super::frames::uploaded(model.bytes());
            match Self::upload_model(gl, &model) {
                Ok(model) => {
                    self.model_bytes += model.bytes;
                    self.models.insert(key, model);
                }
                Err(e) => self.error = Some(e),
            }
        }
    }

    /// Points the program's instance attributes at the `first` instance
    /// of the frame and binds the model's buffers.
    ///
    /// # Safety
    /// The context must be current, with the program in use and the
    /// frame's instances in the program's instance buffer.
    unsafe fn bind_model(&self, gl: &glow::Context, program: &Program, model: &GpuModel, first: u32) {
        // SAFETY: plain OpenGL on the current context with objects it
        // made; the offsets lie in the instance buffer the frame filled.
        unsafe {
            gl.bind_vertex_array(Some(model.vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(program.instances));
            // Three rows of the matrix, then the colour.
            for row in 0..4u32 {
                let offset = (first as usize * INSTANCE + row as usize * 4) * 4;
                gl.enable_vertex_attrib_array(3 + row);
                gl.vertex_attrib_pointer_f32(3 + row, 4, glow::FLOAT, false, (INSTANCE * 4) as i32, offset as i32);
                gl.vertex_attrib_divisor(3 + row, 1);
            }
        }
    }

    /// Draws one part of a bound model for `count` instances; the
    /// triangles drawn.
    ///
    /// # Safety
    /// As [`Self::bind_model`], the model bound.
    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_part(&self, gl: &glow::Context, program: &Program, frame: &Frame, model: &GpuModel, part: &Part, count: u32, studio: bool) -> u64 {
        // SAFETY: as in `bind_model`.
        unsafe {
            // A model of points alone has no normals: always drawn flat.
            let flat = (frame.flat || model.stride == FLAT_VERTEX) && !frame.wire;
            gl.uniform_1_i32(program.flat.as_ref(), i32::from(flat));
            let on = |id: Option<u64>| id.filter(|_| frame.textured && !frame.wire).and_then(|id| self.textures.get(&id)).map(|t| t.0);
            let look = &part.look;
            let texture = on(look.colour);
            let (layer, dirt) = if texture.is_some() { (on(look.layer), on(look.dirt)) } else { (None, None) };
            let (normal, specular, emissive) = if studio { (on(look.normal), on(look.specular), on(look.emissive)) } else { (None, None, None) };
            gl.uniform_1_i32(program.textured.as_ref(), i32::from(texture.is_some()));
            gl.uniform_1_i32(program.layered.as_ref(), i32::from(layer.is_some()));
            gl.uniform_1_i32(program.dirty.as_ref(), i32::from(dirt.is_some()));
            gl.uniform_1_i32(program.has_normal.as_ref(), i32::from(normal.is_some()));
            gl.uniform_1_i32(program.has_specular.as_ref(), i32::from(specular.is_some()));
            gl.uniform_1_i32(program.has_emissive.as_ref(), i32::from(emissive.is_some()));
            gl.uniform_1_i32(program.family.as_ref(), look.family as i32);
            for (unit, bound) in [
                (glow::TEXTURE1, layer),
                (glow::TEXTURE2, dirt),
                (glow::TEXTURE3, normal),
                (glow::TEXTURE4, specular),
                (glow::TEXTURE5, emissive),
                (glow::TEXTURE0, texture),
            ] {
                if bound.is_some() {
                    gl.active_texture(unit);
                    gl.bind_texture(glow::TEXTURE_2D, bound);
                }
            }
            let tinted = look.tint != tint::NONE && !frame.wire;
            gl.uniform_1_i32(program.tinted.as_ref(), i32::from(tinted));
            if tinted {
                let [r, g, b] = self.shading.tints[usize::from(look.tint).min(tint::COUNT - 1)];
                gl.uniform_3_f32(program.tint.as_ref(), r, g, b);
            } else if texture.is_none() {
                let tint = if frame.wire { 0.12 } else { 0.78 };
                gl.uniform_3_f32(program.tint.as_ref(), tint, tint, tint);
            }
            gl.draw_elements_instanced(glow::TRIANGLES, part.count as i32, glow::UNSIGNED_INT, (part.first * 4) as i32, count as i32);
        }
        u64::from(part.count / 3) * u64::from(count)
    }

    /// Sets the state a frame is drawn in and draws its models; the
    /// triangles and instances drawn.
    fn draw(&self, gl: &glow::Context, program: &Program, frame: &Frame) -> (u64, u64) {
        let clip: Vec<f32> = (0..4)
            .flat_map(|column| (0..4).map(move |row| (row, column)))
            .map(|(row, column)| frame.clip[row][column])
            .collect();
        let sun = raster::SUN;
        let length = (sun[0] * sun[0] + sun[1] * sun[1] + sun[2] * sun[2]).sqrt();
        let mut drawn = (0u64, 0u64);
        // SAFETY: as in `build_program`. The state changed here (depth
        // test, program, buffers) is set again by egui's painter after
        // the callback.
        unsafe {
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LESS);
            gl.depth_mask(true);
            gl.disable(glow::BLEND);
            gl.disable(glow::CULL_FACE);
            gl.clear_depth_f32(1.0);
            gl.clear(glow::DEPTH_BUFFER_BIT);
            gl.use_program(Some(program.program));
            gl.uniform_matrix_4_f32_slice(program.clip.as_ref(), false, &clip);
            gl.uniform_3_f32(program.sun.as_ref(), sun[0] / length, sun[1] / length, sun[2] / length);
            gl.uniform_3_f32(program.eye.as_ref(), frame.eye[0], frame.eye[1], frame.eye[2]);
            gl.uniform_1_f32(program.log_depth.as_ref(), frame.log_depth);
            let studio = STUDIO.load(Ordering::Relaxed) && !frame.flat && !frame.wire;
            gl.uniform_1_i32(program.studio.as_ref(), i32::from(studio));
            gl.uniform_1_i32(program.lights.as_ref(), i32::from(self.shading.lights));
            gl.uniform_1_f32(program.dirt_level.as_ref(), self.shading.dirt);
            gl.uniform_1_i32(program.pass.as_ref(), 0);
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(program.instances));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes_of(&frame.instances), glow::STREAM_DRAW);
            gl.active_texture(glow::TEXTURE0);
            let mode = if frame.wire { glow::LINE } else { glow::FILL };
            gl.polygon_mode(glow::FRONT_AND_BACK, mode);
            // The solid parts; the blended ones (and hair's soft edge)
            // kept for after, with their distance from the eye.
            let mut blended: Vec<(f32, u64, usize, u32, u32)> = Vec::new();
            for &(key, first, count) in &frame.draws {
                let Some(model) = self.models.get(&key) else {
                    continue;
                };
                self.bind_model(gl, program, model, first);
                for (n, part) in model.parts.iter().enumerate() {
                    let family = part.look.family;
                    if studio && family.blended() {
                        let row = |r: usize| &frame.instances[first as usize * INSTANCE + r * 4..][..4];
                        let at: [f32; 3] = std::array::from_fn(|r| {
                            let m = row(r);
                            m[0] * part.centre[0] + m[1] * part.centre[1] + m[2] * part.centre[2] + m[3]
                        });
                        let away = (0..3).map(|i| (at[i] - frame.eye[i]).powi(2)).sum::<f32>();
                        blended.push((away, key, n, first, count));
                        if family != Family::Hair {
                            continue;
                        }
                    }
                    drawn.0 += self.draw_part(gl, program, frame, model, part, count, studio);
                }
                drawn.1 += u64::from(count);
            }
            if !blended.is_empty() {
                // The farthest first; a long list is drawn as it comes
                // (sorting it each frame would cost more than it shows).
                if blended.len() <= 4096 {
                    blended.sort_by(|a, b| b.0.total_cmp(&a.0));
                }
                gl.enable(glow::BLEND);
                gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
                gl.depth_mask(false);
                gl.uniform_1_i32(program.pass.as_ref(), 1);
                for &(_, key, n, first, count) in &blended {
                    if let Some(model) = self.models.get(&key) {
                        self.bind_model(gl, program, model, first);
                        drawn.0 += self.draw_part(gl, program, frame, model, &model.parts[n], count, studio);
                    }
                }
                gl.depth_mask(true);
                gl.disable(glow::BLEND);
            }
            gl.polygon_mode(glow::FRONT_AND_BACK, glow::FILL);
            gl.bind_vertex_array(None);
            gl.use_program(None);
            gl.disable(glow::DEPTH_TEST);
        }
        drawn
    }

    /// Draws `frame` into the viewport that is set. Called in the paint
    /// callback.
    pub fn paint(&mut self, gl: &glow::Context, frame: &Frame) {
        // `VG_SHADING=simple` starts with the plain path (to measure it).
        static FROM_ENV: std::sync::Once = std::sync::Once::new();
        FROM_ENV.call_once(|| {
            if std::env::var("VG_SHADING").is_ok_and(|v| v == "simple") {
                STUDIO.store(false, Ordering::Relaxed);
            }
        });
        if self.clear {
            self.drop_all(gl);
        }
        if self.program.is_none() && self.error.is_none() {
            match Self::build_program(gl) {
                Ok(program) => self.program = Some(program),
                Err(e) => self.error = Some(e),
            }
        }
        let started = std::time::Instant::now();
        self.drop_evicted(gl);
        self.upload(gl);
        super::frames::note(super::frames::Part::Upload, started);
        let started = std::time::Instant::now();
        if let Some(program) = &self.program {
            self.drawn = self.draw(gl, program, frame);
        }
        super::frames::note(super::frames::Part::Draw, started);
    }
}

/// Alpha under this (of 255) is a hole (the fragment shader's cut).
const CUT: u8 = 48;

/// Whether a picture's alpha cuts holes: a twentieth of its texels or
/// more under the cut and as many solid.
fn cuts_holes(image: &Image) -> bool {
    let alpha = image.rgba.chunks_exact(4).map(|p| p[3]);
    let (holes, solid) = alpha.fold((0usize, 0usize), |(h, s), a| (h + usize::from(a < CUT), s + usize::from(a > 127)));
    let n = image.rgba.len() / 4;
    holes * 20 >= n && solid * 20 >= n
}

/// The picture at half the size, each texel the mean of four.
fn halved(image: &Image) -> Image {
    let (width, height) = ((image.width / 2).max(1), (image.height / 2).max(1));
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            for c in 0..4 {
                let at = |dx: u32, dy: u32| {
                    let (sx, sy) = ((2 * x + dx).min(image.width - 1), (2 * y + dy).min(image.height - 1));
                    u32::from(image.rgba[((sy * image.width + sx) * 4 + c) as usize])
                };
                rgba.push(((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1) + 2) / 4) as u8);
            }
        }
    }
    Image { width, height, rgba }
}

/// The share of a picture's texels the cut keeps with alpha scaled by
/// `scale`.
fn kept(image: &Image, scale: f32) -> f32 {
    let n = image.rgba.len() / 4;
    let kept = image.rgba.chunks_exact(4).filter(|p| f32::from(p[3]) * scale >= f32::from(CUT)).count();
    kept as f32 / n.max(1) as f32
}

/// The smaller mips of a picture whose alpha cuts holes, down to one
/// texel. Averaged as they are, a fine mesh's wires and holes become a
/// grey alpha that the cut keeps or drops whole, so a wire fence reads
/// solid from a few metres off; each mip's alpha is scaled instead so
/// that the cut keeps the share of texels it keeps of the picture itself.
fn coverage_mips(image: &Image) -> Vec<Image> {
    let wanted = kept(image, 1.0);
    let mut out = Vec::new();
    let mut last = image.clone();
    while last.width > 1 || last.height > 1 {
        let mut mip = halved(&last);
        last = mip.clone();
        let (mut low, mut high) = (0.0f32, 8.0f32);
        for _ in 0..16 {
            let middle = (low + high) * 0.5;
            if kept(&mip, middle) < wanted { low = middle } else { high = middle }
        }
        for p in mip.rgba.chunks_exact_mut(4) {
            p[3] = (f32::from(p[3]) * high).min(255.0) as u8;
        }
        out.push(mip);
    }
    out
}

/// The bytes of a slice of plain numbers.
fn bytes_of<T: Copy>(values: &[T]) -> &[u8] {
    // SAFETY: `T` is `f32` or `u32` here: no padding, every bit pattern
    // valid as bytes; the length is the slice's size in bytes.
    unsafe { std::slice::from_raw_parts(values.as_ptr().cast::<u8>(), std::mem::size_of_val(values)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vg_content::mesh::Mesh;
    use vg_content::scene::Part;

    #[test]
    fn a_mesh_of_holes_keeps_its_holes_in_its_mips() {
        // Wires one texel wide every four texels: a quarter solid.
        let side = 64u32;
        let mut rgba = Vec::new();
        for y in 0..side {
            for x in 0..side {
                let wire = x % 4 == 0 || y % 4 == 0;
                rgba.extend_from_slice(&[90, 90, 90, if wire { 255 } else { 0 }]);
            }
        }
        let fence = Image { width: side, height: side, rgba };
        assert!(cuts_holes(&fence));
        let wanted = kept(&fence, 1.0);
        let mips = coverage_mips(&fence);
        assert_eq!(mips.len(), 6);
        assert_eq!((mips[5].width, mips[5].height), (1, 1));
        // Each mip keeps at least the picture's share, and the first still
        // has holes; where the wires are finer than a texel every texel is
        // alike and no scale brings holes back.
        for mip in &mips {
            assert!(kept(mip, 1.0) + 0.01 >= wanted);
        }
        assert!(kept(&mips[0], 1.0) < 1.0);
        // A mip whose alpha averaged under the cut is not dropped whole.
        let faint = Image { width: 2, height: 2, rgba: [[90, 90, 90, 40]; 4].concat() };
        let mut thin = faint.clone();
        thin.rgba[3] = 255;
        assert!(kept(&coverage_mips(&thin)[0], 1.0) > 0.0);
        // A picture without holes is left to the driver's mips.
        let solid = Image { width: 2, height: 2, rgba: vec![255; 16] };
        assert!(!cuts_holes(&solid));
    }

    #[test]
    fn a_model_becomes_one_vertex_and_one_index_buffer() {
        let mut first = Mesh::plain(
            vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            vec![[0, 1, 2]],
        );
        first.uvs = vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]];
        let second = Mesh::plain(
            vec![[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [0.0, 1.0, 1.0], [1.0, 1.0, 1.0]],
            vec![[0, 1, 2], [2, 1, 3]],
        );
        let model = Loaded {
            parts: vec![
                Part {
                    mesh: first,
                    material: 1,
                },
                Part {
                    mesh: second,
                    material: 1,
                },
            ],
            ..Loaded::default()
        };
        let textured = Look {
            colour: Some(7),
            dirt: Some(8),
            ..Look::default()
        };
        let cpu = CpuModel::new(&model, &[textured, textured]);
        assert_eq!(cpu.vertices.len(), 7 * VERTEX);
        assert_eq!(cpu.indices, [0, 1, 2, 3, 4, 5, 5, 4, 6]);
        // The second mesh has no texture coordinates: drawn plain.
        assert_eq!(cpu.parts, [
            super::Part { first: 0, count: 3, look: textured, centre: [0.5, 0.5, 0.0] },
            super::Part { centre: [0.5, 0.5, 1.0], ..super::Part::plain(3, 6) }
        ]);
        assert_eq!((cpu.triangles(), cpu.bytes()), (3, 7 * 48 + 9 * 4));
        // Position, normal, both sets (the second the first's here), no
        // second layer, open to the sky.
        assert_eq!(
            &cpu.vertices[VERTEX..2 * VERTEX],
            &[1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0]
        );
        assert_eq!(bytes_of(&[1u32, 2]), [1, 0, 0, 0, 2, 0, 0, 0]);
        // The flat mode's: points only, all meshes as one part.
        let flat = CpuModel::flat(&model);
        assert_eq!((flat.stride, flat.vertices.len()), (FLAT_VERTEX, 7 * FLAT_VERTEX));
        assert_eq!(flat.indices, [0, 1, 2, 3, 4, 5, 5, 4, 6]);
        assert_eq!(flat.parts, [super::Part::plain(0, 9)]);
        assert_eq!(&flat.vertices[3..6], &[1.0, 0.0, 0.0]);
        let marker = CpuModel::marker();
        assert_eq!(marker.triangles(), 8);
        assert!(marker.indices.iter().all(|&i| (i as usize) < marker.vertices.len() / FLAT_VERTEX));

        let mut gpu = Gpu::default();
        assert!(gpu.settled());
        gpu.add_model(1, cpu);
        assert!(!gpu.settled() && !gpu.has_model(1));
        gpu.clear();
        assert!(gpu.settled());
    }
}
