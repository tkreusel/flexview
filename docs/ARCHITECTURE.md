# Architecture

## Layers

| Crate | Owns | Must not depend on |
|---|---|---|
| `flexview-core` | data model, camera, selection, atomspec, colors, bonds | anything GUI/GPU/IO |
| `flexview-io` | file formats → `Structure` | scene, GUI |
| `flexview-align` | sequence alignment, superposition | scene mutation, GUI |
| `flexview-cmd` | command language, `Session`, `Log`, `Effect` | GUI, GPU |
| `flexview-gfx` | wgpu rendering of a `Scene`: impostors, ribbons, picking, images | `cmd`, egui |
| `flexview` (app) | window, panels, input, effects | — |

The CPU-heavy parts (parsing, bonds, alignment, later ribbon meshes and
marching cubes) live in libraries with tests and can run without a window.

## Data flow

```
user input / script ──text──▶ cmd::run ──mutates──▶ Session { Scene, Log, cwd }
                                  │                        │
                                  └─ Effect ─▶ app         └─ read each frame ─▶ renderer
```

The app owns one `Session`. Each frame the renderer reads `Scene` (models,
positions, display, camera, selection). Mouse rotation/pan/zoom write the
camera or model positions directly; everything else is a command.

## Invariants

1. Atoms are contiguous per residue and residues per chain
   (`StructureBuilder` guarantees this). `atom_start` / `residue_start`
   have length `n + 1`.
2. Every per-atom `Vec` in `Atoms` and `Display` has length `atoms.len()`;
   per-residue display vectors have length `residues.len()`.
3. Bonds are `[a, b]` with `a < b`, sorted.
4. Coordinates are in the structure's own frame. Placement in the scene is
   `Model::position` only.
5. Any change to structure or display goes through `Scene::get_mut`, which
   bumps `Model::revision`. Position changes go through `Scene::set_position`
   and do not bump it.
6. Model IDs are `ModelId { top, sub }`: top-level numbers are the lowest
   free integer ≥ 1 (ChimeraX behavior); multi-model files share one top
   number with submodels 1…n. There is no stored parent model: `#n`
   matches all submodels of n. The renderer's pick buffer stores a
   per-frame draw slot, mapped back to the `ModelId` it had at pick time.

## Bonds (`core/src/connectivity.rs`, `templates.rs`)

`Structure::bonds` (sorted pairs) and `bond_order` (1/2) are computed in
`StructureBuilder::finish`: standard residues (amino acids incl. common
protonation variants, MSE, RNA/DNA nucleotides) bond by atom name from
built-in CCD templates (Kekulé orders), independent of geometry; hydrogens
attach to the nearest heavy atom of their residue; everything else
(inter-residue links, ligands, unknown names) by covalent radii + 0.4 Å;
PDB CONECT bonds are added. The distance pass uses the shared uniform grid
(`core/src/grid.rs`, counting sort, no hashing) in parallel.

## Secondary structure (`core/src/dssp.rs`)

`Residues::ss` (helix/strand/coil) and `Residues::ss_id` (element id, 0 for
coil) come from file records or from DSSP, which `StructureBuilder::finish`
runs when the file has none (so `io::read_many` computes it in parallel per
file). DSSP is linear: backbone H positions from the previous C=O, a uniform
grid of CA atoms (9 Å cells) for candidate pairs, the two lowest-energy
acceptors kept per donor (donors in parallel with rayon), then turns,
bridges, ladders and β-bulges as in Kabsch & Sander. ChimeraX's choices:
energy cutoff −0.5, minimum helix/strand length 3, α and 3₁₀ → helix.

## Renderer (M1, `crates/gfx`)

- **Device sharing.** The app passes eframe's wgpu `Device`/`Queue` to
  `flexview_gfx::Renderer::new`. `gfx` depends on `wgpu` directly at the
  same major version as eframe (bump both together). `Renderer::headless()`
  creates its own device for `--nogui` image export, tests and benchmarks.
- **Frame.** Each frame the renderer renders into its own textures and
  submits before egui paints; the app shows the result as an egui native
  texture (re-registered when the size changes, `view_generation`):
  1. scene pass, 4× MSAA: color (`Rgba8Unorm`, discarded after resolve),
     selection mask (`R8Unorm`), depth (`Depth32Float`). Ribbons, then
     sphere impostors, then cylinder impostors.
  2. post pass, full screen: silhouettes from the MSAA depth (per sample
     only on pixels near a depth step), green selection outline from the
     mask, then the sRGB-valued color goes to an `Rgba8UnormSrgb` output.
  Shading happens on sRGB values, like ChimeraX's OpenGL path.
- **Per-model cache** (`GpuModel`), keyed by `Model::revision` and
  `Selection::revision()` (selection changes do not bump model
  revisions). Rebuilds are built on the CPU in parallel (rayon), then
  uploaded. Ribbon meshes are reused unless `ribbon_fingerprint` (shown
  flags, secondary structure, sizes) changes; colors and selection flags
  live in a per-residue storage buffer. Per frame each model only gets a
  144-byte uniform (model-view, normal matrix, model id).
- **Impostors.** Spheres: camera-facing quads sized to the exact
  perspective silhouette, ray-cast per fragment with `frag_depth`.
  Cylinders: front faces of an oriented box, ray-cast against the uncapped
  cylinder (ends hide inside the atom spheres). Edge coverage goes to
  alpha with alpha-to-coverage, so silhouettes are antialiased under MSAA.
- **Ribbons** (`ribbon.rs`): one Catmull-Rom spline per run of connected
  polymer residues, except inside helices of 4+ residues, where the path
  turns about a local helix axis (axis points from CA bisectors at 2.3 Å,
  smoothed) so it is a circle when seen down the axis. Segments extend
  half a residue past their end CAs (helices keep curling, the rest goes
  straight) so end residues, e.g. C-terminal strand arrows, are complete.
  Frame from the C=O direction (flipped for continuity; the last residue
  copies its neighbor's because a terminal carboxylate can point anywhere;
  strands averaged with their neighbors; the pleat is removed from strand
  interiors and, mirrored, from strand ends),
  strands smoothed, ChimeraX cross-section sizes. Every residue owns its
  rings, so each vertex has exactly one residue (sharp color boundaries,
  per-residue picking). Detail per model (`Renderer::target_lods`): one
  segment per ~3 px of residue length on screen (`Lod::for_screen`),
  capped by a 300k-segment budget over the models in view; a mesh is
  rebuilt only when the target differs by more than 1.4× (hysteresis).
  Models out of view keep their mesh.
- **Picking.** On demand only: when the pointer rests over the view and
  something changed, the scene is drawn once more with `fs_pick` entry
  points into a 1×1 `Rgba16Uint` target, using the projection zoomed onto
  that pixel; the texel (model id, kind, atom/residue index) is read back
  asynchronously (`poll_pick`). No per-frame ID buffer, which matters on
  integrated GPUs.
- **Images.** `render_image` renders offscreen at `supersample`× size
  (single-sample, since supersampling already antialiases) and box-filters
  down; `save` reaches it through the `ImageSaver` trait in `cmd`, so
  images are taken in order with the surrounding commands.
- **Lighting** follows ChimeraX's model: key light (.577,−.577,−.577)
  and fill (−.2,−.2,−.959) fixed to the camera, ambient (slightly brighter
  from above), specular from the key light, all times reflectivity 0.8;
  intensities come from `Scene::graphics.lighting` / `.material`. Depth cue
  runs from the middle of the scene depth to the far plane, toward the
  background color.
- **Ambient occlusion** (when `lighting.ambient_occlusion`): two
  half-resolution passes after the scene pass. `fs_depth` copies view
  depth (sample 0) into an `R32Float` texture; `fs_main` reconstructs the
  normal from neighboring depths and tests 12 hemisphere samples within
  12 Å, writing (unoccluded², depth) to `Rg16Float`. Sample rotations repeat in a
  4×4 tile; the post pass averages 4×4 half-res texels with depth-aware
  weights (cancelling the tile pattern) while upsampling and
  multiplies the color by `mix(1, ao, 0.75)`.
- **Shadows** (`lighting.shadows`): before the scene pass, a depth-only
  pass renders the shown models into a 2048² shadow map from the key light
  (orthographic, fitted to the scene's bounding sphere in view space; the
  frame uniform's `ray` switches the impostor shaders to parallel rays, and
  ribbons need no fragment shader). Shading looks the point up through
  `shadow_mat` with a comparison sampler (3×3 PCF) and dims only the key
  light and its highlight. Passes that do not read the map bind a 1×1
  stand-in so the frame bind group layout stays the same.
- **Labels** (`labels.rs`): texts rasterized on the CPU with ab_glyph
  (egui's Ubuntu font, slightly emboldened) into a shelf-packed 2048² R8
  atlas keyed by (text, pixel size); new texts are uploaded with
  `write_texture`, a full atlas starts over. Each frame, labels of shown
  models become instanced quads (anchor in model frame + pixel offset)
  drawn after the post pass onto the output with alpha blending, using the
  model's bind group for its transform.
- **Benchmark:** `cargo run --release -p flexview --example bench [models] [w] [h]`.

## Python design (M4)

- Separate crate `flexview-py` with pyo3, interpreter initialized lazily on
  first use, so startup stays instant.
- The API is thin: `flexview.run("command")` plus array accessors. Python is
  for orchestration (loop over designs, compute a metric, color by it), never
  for per-atom inner loops.
- Plugins are plain `.py` files with `register(api)`, which can add commands
  implemented in Python.
