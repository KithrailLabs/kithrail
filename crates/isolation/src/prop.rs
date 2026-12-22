//! Package only verified, bounded vertex buffers. Never parse an arbitrary
//! scene graph, URI, shader, script or texture supplied by a work guest.
use super::*;
use kithrail_project::{Change, ChangeSet, MAX_BODY, Tree, blob_hash, prop_target};
use kithrail_protocol::prop::{Prop, SOURCE, STRIDE, Shape, TOOL};
use serde_json::json;

type Point = [f64; 3];
fn sub(a: Point, b: Point) -> Point {
    std::array::from_fn(|i| a[i] - b[i])
}
fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn glb(recipe: &Prop, source: &[u8], vertices: &[u8]) -> Result<Vec<u8>> {
    recipe.validate()?;
    let count = recipe.vertex_count();
    let size = vertices.len();
    ensure!(size == count * STRIDE, "incorrect vertex buffer length");
    let mut iter = vertices.as_chunks::<{ 3 * STRIDE }>().0.iter();
    for part in &recipe.parts {
        let mut radius = part.size_mm.map(|v| f64::from(v) * 0.0005);
        let center = part.center_mm.map(|v| f64::from(v) * 0.001);
        let mut offset = match part.shape {
            Shape::Cylinder | Shape::Box => [0.; 3],
            Shape::Roof => [0., -radius[1] / 3., 0.],
            Shape::Ramp => [radius[0] / 3., -radius[1] / 3., 0.],
        };
        for _ in 0..part.yaw {
            radius.swap(0, 2);
            (offset[0], offset[2]) = (offset[2], -offset[0]);
        }
        let inside = std::array::from_fn(|i| center[i] + offset[i]);
        for tri in iter.by_ref().take(part.vertices() / 3) {
            let mut points = [[0.; 3]; 3];
            let mut normal = [0.; 3];
            for (i, vertex) in tri.as_chunks::<STRIDE>().0.iter().enumerate() {
                let read = |k: usize| {
                    f32::from_le_bytes(
                        vertex[k * 4..k * 4 + 4]
                            .try_into()
                            .expect("fixed-size vertex"),
                    )
                };
                for j in 0..3 {
                    let v = read(j);
                    ensure!(
                        (f64::from(v) - center[j]).abs() <= radius[j] + 0.00001,
                        "out of bounds prop vertex"
                    );
                    points[i][j] = f64::from(v);
                    let n = f64::from(read(j + 3));
                    ensure!(
                        n.is_finite() && (i == 0 || n == normal[j]),
                        "invalid flat normal"
                    );
                    normal[j] = n;
                }
                ensure!(
                    vertex[24..27] == part.rgb && vertex[27] == 255,
                    "invalid prop color"
                );
            }
            let [a, b, c] = points;
            let [i, j, k] = sub(b, a);
            let [x, y, z] = sub(c, a);
            let cross = [j * z - k * y, k * x - i * z, i * y - j * x];
            let area = dot(cross, cross).sqrt();
            ensure!(
                (dot(normal, normal) - 1.).abs() < 0.000001
                    && area > 0.
                    && dot(normal, cross) >= area * 0.999999
                    && dot(normal, sub(a, inside)) > 0.,
                "invalid face orientation"
            );
        }
    }
    // One primitive per material. Explicit linear PBR factors preserve color
    // in importers that skip normalized vertex colors. Stable ordering makes
    // the GLB byte-for-byte reproducible on both architectures.
    let mut by_color: std::collections::BTreeMap<[u8; 3], Vec<&[u8]>> = Default::default();
    for vertex in vertices.as_chunks::<STRIDE>().0 {
        let color = [vertex[24], vertex[25], vertex[26]];
        by_color.entry(color).or_default().push(&vertex[..24]);
    }
    let mut data = Vec::with_capacity(count * 24);
    let mut primitives = Vec::new();
    let mut views = Vec::new();
    let mut accessors = Vec::new();
    let mut materials = Vec::new();
    for (i, ([r, g, b], vs)) in by_color.into_iter().enumerate() {
        let start = data.len();
        let count = vs.len();
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        for v in vs {
            for j in 0..3 {
                let f =
                    f32::from_le_bytes(v[4 * j..4 * j + 4].try_into().expect("verified position"));
                lo[j] = lo[j].min(f);
                hi[j] = hi[j].max(f);
            }
            data.extend_from_slice(v);
        }
        views.push(json!({"buffer":0,"byteOffset":start,"byteLength":data.len()-start,"byteStride":24,"target":34962}));
        accessors.push(json!({"bufferView":i,"byteOffset":0,"componentType":5126,"count":count,"type":"VEC3","min":lo,"max":hi}));
        accessors.push(json!({"bufferView":i,"byteOffset":12,"componentType":5126,"count":count,"type":"VEC3"}));
        let rgb = [r, g, b].map(|c| f64::from(c) / 255.);
        materials.push(json!({"name":format!("Tone {i}"),"pbrMetallicRoughness":{"baseColorFactor":[rgb[0],rgb[1],rgb[2],1.],
            "metallicFactor":0,"roughnessFactor":0.82}}));
        primitives
            .push(json!({"attributes":{"POSITION":i*2,"NORMAL":i*2+1},"mode":4,"material":i}));
    }
    let size = data.len();
    let meta = json!({
        "asset":{"version":"2.0","generator":"Kithrail prop 1","extras":{"recipe_blake3":blake3::hash(source).to_hex().as_str()}},
        "scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"name":recipe.name,"mesh":0}],
        "meshes":[{"primitives":primitives}],"materials":materials,"buffers":[{"byteLength":size}],
        "bufferViews":views,"accessors":accessors
    });
    let mut header = serde_json::to_vec(&meta)?;
    header.resize(header.len().next_multiple_of(4), b' ');
    let total = 28 + header.len() + size;
    let mut bytes = Vec::with_capacity(total);
    bytes.extend_from_slice(b"glTF");
    for n in [2, total, header.len()] {
        bytes.extend_from_slice(&(n as u32).to_le_bytes())
    }
    bytes.extend_from_slice(b"JSON");
    bytes.extend_from_slice(&header);
    bytes.extend_from_slice(&(size as u32).to_le_bytes());
    bytes.extend_from_slice(b"BIN\0");
    bytes.extend_from_slice(&data);
    Ok(bytes)
}

impl Session {
    pub(super) async fn compile_prop(&mut self, source: &[u8]) -> Result<Vec<u8>> {
        let recipe = Prop::parse(source)?;
        let size = recipe.vertex_count() * STRIDE;
        let charge = (serde_json::to_vec(&recipe)?.len() + size) as u64;
        ensure!(
            charge <= self.transfers.remaining(),
            "no remaining transfer allowance for a prop"
        );
        self.transfers.charge(charge, None)?;
        let Reply::Vertices { data } = self
            .send(Request::CompileProp {
                recipe: recipe.clone(),
            })
            .await?
        else {
            bail!("missing prop geometry")
        };
        ensure!(data.len() == 4 * size.div_ceil(3), "unexpected prop output");
        glb(&recipe, source, &unb64(&data)?)
    }

    pub(super) async fn props(&mut self, tree: &Tree, cs: &ChangeSet) -> Result<Vec<Change>> {
        if !tree.spec.tools.iter().any(|t| t == TOOL) {
            return Ok(vec![]);
        }
        let mut changes = Vec::new();
        let mut reader = tree.reader();
        let mut remaining = MAX_BODY;
        let edits: std::collections::BTreeSet<_> = cs
            .changes
            .iter()
            .filter(|c| c.producer.is_none())
            .map(Change::destination)
            .collect();
        for src in cs
            .changes
            .iter()
            .filter(|c| c.producer.is_none() && c.path.rsplit('/').next() == Some(SOURCE))
        {
            let repo = tree
                .spec
                .repos
                .iter()
                .find(|r| r.name == src.repo)
                .context("missing source repository")?;
            let target = prop_target(&tree.spec, repo, &src.path)
                .context("no authorized asset.glb for this recipe")?;
            let key = format!("{}/{target}", src.repo);
            let folder = key
                .rsplit_once('/')
                .context("invalid prop path")?
                .0
                .to_owned()
                + "/";
            for name in tree
                .files
                .range(folder.clone()..)
                .map(|(name, _)| name)
                .take_while(|name| name.starts_with(&folder))
                .chain(
                    edits
                        .range(folder.clone()..)
                        .take_while(|name| name.starts_with(&folder)),
                )
            {
                if let Some(other) = name.strip_prefix(&folder) {
                    let other = other.to_ascii_lowercase();
                    ensure!(
                        name == &key
                            || (!other.starts_with("asset.")
                                && !other.ends_with(".blend")
                                && !other.ends_with(".glb")
                                && !other.ends_with(".gltf")),
                        "existing artwork in this directory"
                    );
                }
            }
            let before = tree.files.get(&key);
            if let Some(file) = before {
                ensure!(
                    !file.executable
                        && src.before.is_some()
                        && tree.files[&src.destination()].size
                            <= kithrail_protocol::prop::MAX_SOURCE as u64,
                    "refusing to replace an existing model without provenance"
                );
                let old = reader.read(&src.destination()).await?;
                ensure!(
                    blob_hash(&self.compile_prop(&old).await?) == file.oid,
                    "existing model differs from its recipe"
                );
            }
            let payload = self
                .compile_prop(&src.bytes()?.context("missing prop description")?)
                .await?;
            remaining = remaining
                .checked_sub(payload.len())
                .context("prop data exceeds review limit")?;
            ensure!(
                before.is_none_or(|f| blob_hash(&payload) != f.oid),
                "unchanged prop"
            );
            self.seed(&key, &payload, false).await?;
            ensure!(
                self.read(&key, payload.len()).await? == payload,
                "staged prop differs"
            );
            changes.push(Change {
                repo: src.repo.clone(),
                path: target,
                before: before.map(|f| f.oid.clone()),
                executable: false,
                data: Some(b64(&payload)),
                producer: Some(TOOL.into()),
            });
        }
        Ok(changes)
    }
}
