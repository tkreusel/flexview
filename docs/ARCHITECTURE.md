# Architecture

## Layers

| Crate | Owns | Must not depend on |
|---|---|---|
| `flexview-core` | data model, camera, selection, atomspec, colors, bonds | anything GUI/GPU/IO |
| `flexview-io` | file formats → `Structure` | scene, GUI |
| `flexview-align` | sequence alignment, superposition | scene mutation, GUI |
| `flexview-cmd` | command language, `Session`, `Log`, `Effect`, Python bridge | GUI, GPU |
| `flexview-gfx` | wgpu rendering of a `Scene`: impostors, ribbons, picking, images, SVG export | `cmd`, egui |
| `flexview-vector` | label image → planar map → Bézier paths (SVG tracing) | everything else (std + rayon only) |
| `flexview` (app) | window, menus, panels, dialogs, input, effects (§ App UI) | — |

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
7. Model data that is not display state lives on `Model` and is changed
   without bumping the revision: `shown` (`Scene::set_shown`), `rmsd`
   (last superposition), `source` (file and model index, for sessions) and
   `pae` (`Arc<Pae>`, rows = polymer residues, then ligand atoms).
8. `Structure::residue_attrs` vectors have length `residues.len()` (NaN =
   no value); `Structure::subset` carries them over. `Model::scores` are
   per-model numbers. Lookups (including built-ins) go through
   `core::attributes`. `Scene::color_key` is the palette of the last
   palette coloring, drawn by the window and by PNG/SVG export from the
   same `ColorKey::layout`. `Scene::series` is the active model series
   (`mseries`); `Scene::remove` drops closed models from it.
9. Undo (`cmd/src/undo.rs`) snapshots state around every `run_logged`
   command. Anything a command changes on the scene that should be
   undoable must either bump `Model::revision` (display, surfaces) or be
   one of the fields `SceneState` copies; add new scene-wide state there.

## App UI (`crates/app`)

Layout (the default; modeled on VS Code's "Dark Modern". `app/classic.rs` holds the
legacy arrangement, chosen by `Layout::classic` in ui-dock.json or
`ui layout classic|default`: it reuses the model list, inspector, terminal and
status bar and differs only in how they are placed, plus the old toolbar):

```
┌ title bar: menus · search box (Ctrl+P / Ctrl+Shift+P) · layout toggles ┐
├──┬──────────────┬─────────────────────────────────┬─────────────────┤
│ac│ side bar     │ editor: "Viewer" tab + actions  │ secondary side  │
│ti│  Explorer    │  3D view                        │ bar: Inspector  │
│vi│  Models      ├─────────────────────────────────┤ (Display, Look, │
│ty│              │ panel: Command line · Sequence  │  Arrange,       │
│  │              │        · Score plot             │  Analyze)       │
├──┴──────────────┴─────────────────────────────────┴─────────────────┤
│ status bar: project folder · models · atoms · selection · GPU        │
└──────────────────────────────────────────────────────────────────────┘
```

PAE plot, volume viewer, cluster RMSD map and dialogs stay floating
windows (they are square or modal; the linked plots that suit a wide,
short region are panel tabs).

| File | Owns |
|---|---|
| `app.rs` | `FlexviewApp`: region layout and state, title bar, activity bar, editor actions, panel tabs, terminal, status bar, shortcuts, effects |
| `explorer.rs` | the Explorer tree (`Explorer`), file kinds (`FileKind`), `scan_files` for Quick Open |
| `palette.rs` | Quick Open and the command palette (`Palette`, `AppAction`, `fuzzy`) |
| `icons.rs` | painter-drawn vector icons (`Icon`), icon buttons, activity buttons |
| `menus.rs` | the menubar (File, Edit, Select, Actions, Structure, Analysis, View, Tools, Help) |
| `models.rs` | model outliner, metrics table, model/group context menus, shared color/display menus |
| `inspector.rs` | secondary side bar, tabs Display / Look / Arrange / Analyze |
| `dialogs.rs` | Fetch by ID, Export image, Watch folder, Command reference |
| `viewport.rs` | 3D view, navigation, hover, ctrl-click select, right-click menu, empty state |
| `widgets.rs` | `Target`, command-joining, compact buttons, eye icon, `cmd_slider`, swatches, `dropdown_button` |
| `layout.rs` | region layout kept in `~/.flexview/ui-dock.json` |
| `plot.rs` | score plot (`plot`): model or residue attributes against each other, linked to the selection and 3D hover |
| `cluster_plot.rs` | RMSD heatmap of the last `cluster` (`Session::cluster_matrix`) |
| `theme.rs` | palette, platform fonts (Segoe UI/Consolas on Windows), metrics |
| `sequence.rs`, `pae_plot.rs`, `volume_panel.rs` | tool panels |

Regions and sizes:

- **Side bar, inspector and command line panel are sized by us** (`region_sash`, `RegionSash`): each is an egui `Panel::show_collapsible` with `exact_size(layout.*)` and a custom grab zone on its edge. egui's own handle never reacted on a bottom panel here (found by driving the real layout headlessly: `app::tests::Rig` injects pointer events into `FlexviewApp::ui`), and a hidden region could not be pulled back from the window edge. The sash drags the size, hides the region when dragged below 60 % of the minimum, brings a hidden one back when dragged from the window edge (growing under the pointer, as VS Code), and resets on double-click; dragging the maximized panel leaves maximized. The edge goes accent blue while hovered or dragged. The 3D view leaves a 10 pt strip at its edges to the sashes. The group split edge still uses egui's handle.
- **Region content never resizes its region** (`contained`, `scrolling_body` in `app.rs`). egui sizes a panel by what is drawn in it and shifts one whose content outgrows it: the plot tab (minimum body 120 pt) in a short bottom panel moved the panel down under the status bar, taking its tab row and sash out of reach. Every region (side bar, inspector, bottom panel, and the classic models/inspector/log/sequence panels) now draws through `contained`, a child `Ui` with the region's rectangle as `max_rect` and as clip; the Sequence and Plot tabs additionally sit in a vertical `ScrollArea` with a finite body size so they scroll in a short panel. New regions must do the same. `app::tests::no_configuration_of_the_regions_breaks_the_layout` checks every region's real rectangle (recorded per frame in `FlexviewApp::regions`) in all combinations of window size (down to the 800 x 520 minimum), side bar view, inspector tab, bottom panel tab, height (0 to 1000) and maximized; `the_classic_layout_does_not_break_either` and `a_short_plot_panel_can_still_be_switched_and_resized` cover the classic layout and the reported case.
- The Explorer root is the working folder (`Session::cwd`): Open Folder
  (Ctrl+Shift+O, a dropped folder, the Explorer's recent list) runs `cd`,
  and a `cd` typed in the command line moves the Explorer too
  (`FlexviewApp::last_cwd`). Without files on the command line the window
  restores the last project folder and what was expanded in it; with files
  it keeps the folder it was started in, which their relative paths need.
- Explorer: lazy folder reads (expanded folders are re-read every 2 s while
  the window is in front, so a pipeline's new designs appear), only files
  `open` understands unless "show all files", natural sort (design_2 before
  design_10), virtualized rows. Double-click or Enter runs one `open` with
  every selected file (parallel read); a folder's context menu opens all
  its structures with one glob per extension (`[` escaped as `[[]`). A dot
  marks files already open (matched by file name = model name).
- Side by side: `Tabs` has up to two groups, the session holds the scene of the
  *focused* group's active tab and the other group's scene is drawn from its
  parked state (`Tabs::parked_scene_mut`). Every structural change is park ->
  edit -> load, never a partial swap. Each group has its own `Viewport` that
  draws into its own target of the renderer (`Renderer::render_in(view, …)`,
  `VIEWS` = 2; picks are tagged with their view). A press inside the other
  group focuses it before anything is drawn (`group_rects` of the last frame),
  so what the press does acts on that viewer. Linked cameras copy the
  focused camera after each frame (`sync_linked_cameras`).
- Viewer tabs (`tabs.rs`): the session always holds the scene of the showing
  tab (so commands and panels need no idea of tabs); other tabs park their
  `Scene`, undo stack and cluster map in `Tabs` and are swapped in on switch.
  `Scene::uid` keys the renderer's GPU caches (`Renderer::activate` parks
  one scene's buffers when another is drawn, `forget_scene` drops a closed
  one), and the sequence view's and pick caches. Closed viewers are kept
  (8) for Ctrl+Shift+T. `ui viewer` is an `Effect::Viewer`, applied after
  the command line ends (after each `--cmd` at startup). New viewers copy
  `Scene::graphics`.
- Palette: Ctrl+P lists project files (scanned on a thread), `>` or
  Ctrl+Shift+P lists app actions and every command; text that is in no list
  can be run as a command ("Run: …"), which is the command line when the
  panel is closed. Commands whose usage takes no arguments run at once,
  others are put on the command line.

Rules:

- **Every feature has a widget, and every widget runs a command.** A new
  command gets a menu entry (with its command as tooltip), and an
  inspector control when it has options. The `gui_command_forms` and
  `explorer_command_forms` tests in `cmd/tests/workflow.rs` run the command
  strings the widgets build; add new forms there.
- **Target**: actions on atoms (editor actions, Actions menu, Display and
  Analyze tabs) apply to `sel` when something is selected, else to
  everything (`widgets::Target`); the inspector shows which.
- Widgets collect command strings into one `Vec` per frame; the app runs
  them after the UI pass, in order. Dialog results are `DialogAction::Run`
  (a command) or `Insert` (text for the command line); the Explorer's are
  `explorer::Event`s, the palette's `Pick`s.
- Sliders (`widgets::cmd_slider`) keep their own value while dragged and
  run one command on release. Look-tab sliders also preview by changing a
  copy of `Scene::graphics` that is written back after the panel is drawn;
  that is the only direct state change besides camera dragging, the volume
  level drag and sequence/PAE drag previews.
- The editor's actions (Fit, Reset, Superpose, Tile, Prev, Next, the color
  shortcuts, Color and Display menus, Export) are a list measured each
  frame; those that do not fit go into the "···" menu from the end.
  Overlays on the 3D view: the color key (`viewport.rs`) and the
  model-series bar (`app.rs`, an `egui::Area` over `Viewport::rect`).
- Look: VS Code Dark Modern (near-black surfaces `#181818`/`#1f1f1f`, one
  blue accent, flat controls, 3 px radii), semibold small-caps view titles,
  no decoration, painter-drawn icons (the fonts have no symbols; `▸ ▾ ◀`
  render as emoji or off-baseline). Status information lives in the status
  bar, not over the 3D view.

## Bonds (`core/src/connectivity.rs`, `templates.rs`)

`Structure::bonds` (sorted pairs) and `bond_order` (1/2) are computed in
`StructureBuilder::finish`: standard residues (amino acids incl. common
protonation variants, MSE, RNA/DNA nucleotides) bond by atom name from
built-in CCD templates (Kekulé orders), independent of geometry; hydrogens
attach to the nearest heavy atom of their residue; everything else
(inter-residue links, ligands, unknown names) by covalent radii + 0.4 Å;
PDB CONECT bonds are added. The distance pass uses the shared uniform grid
(`core/src/grid.rs`, counting sort, no hashing) in parallel. The same grid
serves SASA (`sasa.rs`), contacts and clashes (`contacts.rs`) and zone
specifiers (`atomspec.rs`); new neighbor searches should use it too.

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

## SVG export (M2b, `crates/vector` + `gfx/src/svg.rs`)

`save x.svg` writes real vector graphics by tracing a high-resolution ID
render, never by exporting triangles. The GPU depth test decides
visibility, so intersections and hidden surfaces need no vector geometry,
and file size follows the visible boundary length (a 138-residue protein
is about 300 KB; 60 tiled copies about 5 MB).

1. **Trace images** (`Renderer::render_trace`) at `traceScale`× the output
   size (default 3). Beyond 16 M trace pixels the frame is traced in tiles
   at full scale: `Renderer::frame_region` crops the projection to one
   tile (plus an 8×scale-pixel margin for blur, specks and occlusion,
   cropped off before tracing); band thresholds and colors, object depths
   (depth cue) and transparent-surface depths come once from an overview
   at the largest scale that fits (`Globals`), so tiles match; each tile
   returns finished path strings (`TileOut`) placed at its offset, and
   `assemble` sorts all of them into one model › chain › residue tree.
   The pick
   pipelines draw IDs (model, kind, residue/atom) over the whole frame and
   the depth is read back; for shade bands, a normal scene + post pass with
   `PassOptions { white: true }` draws every surface mid gray without
   specular or depth cue, so its value is the lighting factor × ambient
   occlusion. Outlines and the selection outline are off in both.
2. **Labels** (`svg.rs`): one per (object, band). Objects are ribbon
   residues, atoms, and the bond halves of one atom. The lighting is blurred
   (radius 2 output px) within one surface (a model's ribbon, or one atom)
   and not across depth jumps, then cut into `bands` equal steps between
   its 2nd and 98th percentile. Components smaller than ~1 output px² (any
   label) or ~4 px² (shade bands) merge into a neighbor.
3. **Planar map** (`flexview_vector::trace`): boundaries run along pixel
   cracks; chains go from node to node (3+ labels meet, or the outline class
   changes), so each chain separates exactly two labels and both regions
   use the same fitted curve: no gaps or overlaps. Region loops keep the
   region on their left and turn left first at diagonal pinches. Chains are
   corner-cut, Laplacian-smoothed, simplified (Douglas–Peucker) and fitted
   with cubic Béziers; shade-band boundaries are smoothed harder than
   object outlines.
4. **Document**: `<g id="model-1">` › `<g id="m1-A">` › `<g id="m1-A-23">` ›
   paths. Fill = display color × the band's mean lighting factor (one value
   per band for the whole picture, so bands run on smoothly across
   residues); `flat` uses the display color. Each fill also gets a 0.5 px
   stroke in its own color against antialiasing seams. Silhouettes are
   chains with a depth jump > `depthJump` (or against the background),
   stroked in one `<path>` per model (the nearer side's model) inside
   `<g id="outlines">`, drawn last. `raster` embeds a PNG of the render
   under the vector outlines.

5. **Also exported**: surfaces (map and molecular) pick as their own kind
   (4) and get `m{n}-map` / `m{n}-surface` groups; transparent surfaces
   are drawn in a second ID pass over the opaque depth and traced as their
   own planar map (one label per model and color), written with
   `fill-opacity` before the outlines. Depth cue fades each label's fill
   by its mean depth with the viewer's ramp and fog color. Labels are
   `<text>` at the projected anchor (raster style renders its image
   without labels). Specular highlights are not exported; mesh-style maps
   are reported in `SvgSummary::notes`.

## Maps and surfaces (M5)

- A map is a `Model` with an empty `Structure` and `volume:
  Some(Volume)`: `Grid` (x-fastest f32 data, origin, voxel size; shared
  `Arc`), `MapStats` (min/max/mean/SD/RMS, 10 000-bin histogram with
  per-bin value sums) and `VolumeDisplay` (level, color with alpha,
  style, step). Atom specs match atom-less models only at model level
  (`Spec::whole_model`); `Selection` holds an empty mask for them.
- Contours (`core/src/isosurface.rs`): surface nets, parallel over z
  layers; vertices projected onto the trilinear contour, normals from the
  interpolated gradient. `contour()` (what is drawn) resamples grids
  coarser than ~1 Å within the 16 M-voxel budget and applies two Taubin
  smoothing rounds; mesh style skips the resampling.
- The renderer computes map surfaces itself: `sync_surfaces` keys them by
  grid, level, step and style; in the window a background thread per map
  (one at a time, previous surface kept, `Renderer::busy` asks for
  repaints), for images in place. Surfaces use the ribbon shader through
  the `surface` (two-sided), `transparent` (blended, no depth write, after
  opaque) and `mesh` (lines, no depth write, drawn last so lines cause no
  ambient occlusion) pipelines; a map's color is its single "residue"
  color.
- Molecular surfaces (`core/src/molsurf.rs`, `Model::surface`) are
  computed by the `surface` command (chains in parallel): SES as the
  contour of (distance to outside the SAS − probe), via an exact
  separable distance transform, maxed with the exact atom depth near the
  atoms; or Gaussian with `resolution`. Each vertex carries its nearest
  atom's residue, so the per-residue color buffer colors it. Surface
  opacity travels in the model uniform (`id.y`, f32 bits).

## Python (M4, `cmd/src/python/`)

- Python runs in a **helper process**, not linked into flexview: the
  interpreter (`python::find_python`: `$FLEXVIEW_PYTHON`, `python.txt`,
  conda env `flexview`, PATH) starts on first use with
  `cmd/src/python/flexview.py` (embedded, written to a temp folder named by
  its hash) as the `flexview` module. See DECISIONS.md.
- Protocol: one JSON object per line on the child's stdin/stdout.
  flexview sends `exec` (`py` line or script), `call` (plugin command) or
  `plugins`; while it runs, Python sends `run`, `models`, `get`, `set`,
  `register`, `log`, and flexview answers each with `reply`/`error` until
  `done`. Requests nest: a `run()` that runs Python sends a new `exec`,
  which both sides finish before answering the outer `run`. The script's
  stdout/stderr are redirected into the log; fds 0/1 are moved away so
  stray writes cannot corrupt the protocol.
- Arrays are little-endian bytes in base64 with numpy dtype and shape;
  they are copies (no shared memory).
- `Session::python` holds an `Rc<Bridge>`; it is restarted if the process
  died. Plugin commands live in `Session::plugin_commands` and are tried
  when a command name is not built in (loading plugins on first miss).
- `py …` and `for …` take the rest of the command line (semicolons
  included), handled in `run_depth` before `;` splitting, like `alias`.
- Python never runs per atom or per frame: no per-frame callbacks exist.
