//! Models and where they stand as a glTF binary (`.glb`), for other
//! programs: a mesh per model with positions, normals and texture
//! coordinates, a node per placement, the colour textures embedded as
//! PNG. glTF's y axis is up: a root node turns the world's z up into it.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use vg_content::pixels::Image;
use vg_content::scene::Loaded;

/// A model with the colour texture of each of its materials.
pub struct Model<'a> {
    pub loaded: &'a Loaded,
    pub textures: &'a [Option<u64>],
}

/// The binary part under construction: views into one buffer, and the
/// accessors over them.
#[derive(Default)]
struct Binary {
    bytes: Vec<u8>,
    views: Vec<String>,
    accessors: Vec<String>,
}

impl Binary {
    fn view(&mut self, data: &[u8], target: Option<u32>) -> usize {
        self.bytes.resize(self.bytes.len().next_multiple_of(4), 0);
        let target = target.map_or_else(String::new, |t| format!(",\"target\":{t}"));
        self.views.push(format!(
            "{{\"buffer\":0,\"byteOffset\":{},\"byteLength\":{}{target}}}",
            self.bytes.len(),
            data.len()
        ));
        self.bytes.extend_from_slice(data);
        self.views.len() - 1
    }

    /// An accessor of `count` elements of `kind` (floats, or 32-bit
    /// numbers for `SCALAR`); `bounds` for positions.
    fn accessor(&mut self, view: usize, count: usize, kind: &str, bounds: &str) -> usize {
        let component = if kind == "SCALAR" { 5125 } else { 5126 };
        self.accessors.push(format!(
            "{{\"bufferView\":{view},\"componentType\":{component},\"count\":{count},\"type\":\"{kind}\"{bounds}}}"
        ));
        self.accessors.len() - 1
    }

    fn floats<const N: usize>(&mut self, values: &[[f32; N]], kind: &str, bounds: &str) -> usize {
        let data: Vec<u8> = values.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
        let view = self.view(&data, Some(34962));
        self.accessor(view, values.len(), kind, bounds)
    }
}

fn png(image: &Image) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, image.width, image.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    if let Ok(mut writer) = encoder.write_header() {
        let _ = writer.write_image_data(&image.rgba);
    }
    out
}

/// The lowest and highest of the points, as an accessor's bounds.
fn bounds(points: &[[f32; 3]]) -> String {
    let mut low = [f32::MAX; 3];
    let mut high = [f32::MIN; 3];
    for p in points {
        for a in 0..3 {
            low[a] = low[a].min(p[a]);
            high[a] = high[a].max(p[a]);
        }
    }
    format!(",\"min\":{low:?},\"max\":{high:?}")
}

/// The `.glb` of `models`, each placed once per entry of `instances`
/// (the model's number, and three rows of four that take a point of the
/// model to the world; `origin` is taken off, so that the scene lies
/// about its middle), with `textures` by id.
pub fn glb(
    models: &[Model],
    instances: &[(usize, [[f32; 4]; 3])],
    origin: [f32; 3],
    textures: &BTreeMap<u64, Image>,
) -> Vec<u8> {
    let mut binary = Binary::default();
    // A material per texture, then one without.
    let material_of: BTreeMap<u64, usize> = textures.keys().enumerate().map(|(n, id)| (*id, n)).collect();
    let plain = material_of.len();
    let mut meshes = Vec::new();
    for model in models {
        let mut primitives = Vec::new();
        for part in &model.loaded.parts {
            let mesh = &part.mesh;
            if mesh.triangles.is_empty() {
                continue;
            }
            let position = binary.floats(&mesh.points, "VEC3", &bounds(&mesh.points));
            let normal = binary.floats(&mesh.normals, "VEC3", "");
            let mut attributes = format!("\"POSITION\":{position},\"NORMAL\":{normal}");
            if !mesh.uvs.is_empty() {
                let uv = binary.floats(&mesh.uvs, "VEC2", "");
                let _ = write!(attributes, ",\"TEXCOORD_0\":{uv}");
            }
            let data: Vec<u8> = mesh.triangles.iter().flatten().flat_map(|i| i.to_le_bytes()).collect();
            let view = binary.view(&data, Some(34963));
            let indices = binary.accessor(view, mesh.triangles.len() * 3, "SCALAR", "");
            let texture = model.textures.get(part.material).copied().flatten();
            let material = texture
                .filter(|_| !mesh.uvs.is_empty())
                .and_then(|id| material_of.get(&id).copied())
                .unwrap_or(plain);
            primitives.push(format!(
                "{{\"attributes\":{{{attributes}}},\"indices\":{indices},\"material\":{material}}}"
            ));
        }
        meshes.push(primitives);
    }
    // Node 0 turns z up into y up; the placements are its children.
    let mut nodes = Vec::new();
    // A mesh must have a primitive: models without one are left out and
    // the others numbered anew.
    let mut kept = 0;
    let numbers: Vec<Option<usize>> = meshes
        .iter()
        .map(|p| (!p.is_empty()).then(|| (kept, kept += 1).0))
        .collect();
    for (model, m) in instances {
        let Some(model) = numbers.get(*model).copied().flatten() else {
            continue;
        };
        let columns: Vec<f32> = (0..4)
            .flat_map(|column| {
                let moved = |row: usize| m[row][column] - if column == 3 { origin[row] } else { 0.0 };
                [moved(0), moved(1), moved(2), if column == 3 { 1.0 } else { 0.0 }]
            })
            .collect();
        nodes.push(format!("{{\"mesh\":{model},\"matrix\":{columns:?}}}"));
    }
    let children: Vec<String> = (1..=nodes.len()).map(|n| n.to_string()).collect();
    let root = format!(
        "{{\"children\":[{}],\"matrix\":[1,0,0,0,0,0,-1,0,0,1,0,0,0,0,0,1]}}",
        children.join(",")
    );
    let images: Vec<String> = textures
        .values()
        .map(|image| {
            let view = binary.view(&png(image), None);
            format!("{{\"bufferView\":{view},\"mimeType\":\"image/png\"}}")
        })
        .collect();
    let mut materials: Vec<String> = (0..plain)
        .map(|n| {
            format!(
                "{{\"pbrMetallicRoughness\":{{\"baseColorTexture\":{{\"index\":{n}}},\"metallicFactor\":0,\"roughnessFactor\":0.9}},\"alphaMode\":\"MASK\",\"alphaCutoff\":0.19,\"doubleSided\":true}}"
            )
        })
        .collect();
    materials.push(
        "{\"pbrMetallicRoughness\":{\"baseColorFactor\":[0.78,0.78,0.78,1],\"metallicFactor\":0,\"roughnessFactor\":0.9},\"doubleSided\":true}"
            .into(),
    );
    let texture_list: Vec<String> = (0..plain).map(|n| format!("{{\"source\":{n},\"sampler\":0}}")).collect();
    let mesh_list: Vec<String> = meshes
        .iter()
        .filter(|p| !p.is_empty())
        .map(|p| format!("{{\"primitives\":[{}]}}", p.join(",")))
        .collect();
    let mut json = format!(
        "{{\"asset\":{{\"version\":\"2.0\",\"generator\":\"vicegripz\"}},\"scene\":0,\"scenes\":[{{\"nodes\":[0]}}],\"nodes\":[{root}{}{}],\"meshes\":[{}],\"materials\":[{}],\"accessors\":[{}],\"bufferViews\":[{}],\"buffers\":[{{\"byteLength\":{}}}]",
        if nodes.is_empty() { "" } else { "," },
        nodes.join(","),
        mesh_list.join(","),
        materials.join(","),
        binary.accessors.join(","),
        binary.views.join(","),
        binary.bytes.len().next_multiple_of(4)
    );
    if plain > 0 {
        let _ = write!(
            json,
            ",\"textures\":[{}],\"images\":[{}],\"samplers\":[{{\"wrapS\":10497,\"wrapT\":10497}}]",
            texture_list.join(","),
            images.join(",")
        );
    }
    json.push('}');
    let mut json = json.into_bytes();
    json.resize(json.len().next_multiple_of(4), b' ');
    binary.bytes.resize(binary.bytes.len().next_multiple_of(4), 0);
    let total = 12 + 8 + json.len() + 8 + binary.bytes.len();
    let mut out = b"glTF".to_vec();
    for word in [2u32, total as u32, json.len() as u32, 0x4E4F_534A] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out.extend_from_slice(&json);
    out.extend_from_slice(&(binary.bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x004E_4942u32.to_le_bytes());
    out.extend_from_slice(&binary.bytes);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use vg_content::mesh::Mesh;
    use vg_content::scene::Part;

    #[test]
    fn a_placed_model_becomes_a_glb_with_its_texture() {
        let mut mesh = Mesh::plain(
            vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 2.0, 0.0]],
            vec![[0, 1, 2]],
        );
        mesh.uvs = vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]];
        let loaded = Loaded {
            parts: vec![Part { mesh, material: 0 }],
            ..Loaded::default()
        };
        let texture = Image {
            width: 1,
            height: 1,
            rgba: vec![255, 0, 0, 255],
        };
        let textures = BTreeMap::from([(7u64, texture)]);
        let model = Model {
            loaded: &loaded,
            textures: &[Some(7)],
        };
        let placed = [[1.0, 0.0, 0.0, 105.0], [0.0, 1.0, 0.0, 200.0], [0.0, 0.0, 1.0, 3.0]];
        let bytes = glb(&[model], &[(0, placed), (0, placed)], [100.0, 200.0, 0.0], &textures);
        assert_eq!(&bytes[..4], b"glTF");
        let word = |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]) as usize;
        assert_eq!(word(8), bytes.len());
        let json = std::str::from_utf8(&bytes[20..20 + word(12)]).unwrap();
        assert!(json.contains("\"TEXCOORD_0\":2") && json.contains("\"indices\":3"));
        assert!(json.contains("\"children\":[1,2]"));
        // The origin is taken off the placement.
        assert!(json.contains("5.0, 0.0, 3.0, 1.0]"), "{json}");
        assert!(json.contains("\"max\":[1.0, 2.0, 0.0]"));
        assert!(json.contains("image/png") && json.contains("\"material\":0"));
        // The binary part: its length as the JSON says, the PNG in it.
        let binary = &bytes[20 + word(12) + 8..];
        assert!(json.contains(&format!("\"byteLength\":{}}}]", binary.len())));
        assert!(binary.windows(4).any(|w| w == b"\x89PNG"));
        // Braces balance: the text is one object.
        let depth = json.bytes().fold(0i32, |d, b| d + i32::from(b == b'{') - i32::from(b == b'}'));
        assert_eq!(depth, 0);
    }
}
