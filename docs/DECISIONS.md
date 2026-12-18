# Decisions

Append-only. Newest last. Each entry: what was decided, why, alternatives.

## 2026-11-03: Rust host application, Python embedded later

The slowness of ChimeraX comes mostly from Python sitting in the hot path
(startup, per-frame work, tool refreshes) and from an older OpenGL renderer,
not from C++. A compiled host gives instant startup and smooth interaction.
Python stays available for scripting (M4) but is never in hot loops.
Alternative considered: Python host with Rust extensions (ChimeraX with C++
swapped for Rust). Rejected because it keeps the startup and per-frame overhead.

## 2026-11-03: eframe/egui + wgpu

Immediate-mode UI fits a tool with a few panels, a log and a command line.
eframe ships a wgpu backend, so the 3D view and UI share one device.
Alternatives: Qt (heavy, C++ bindings), Tauri/web (two languages, IPC for
large arrays).

## 2026-11-03: ChimeraX command language as the primary interface

The user knows it, it is scriptable, and it keeps the GUI thin. GUI actions
issue commands. Behavior and log wording follow ChimeraX. Code is written
from scratch (ChimeraX license).

## 2026-11-03: Struct-of-arrays data model with index ranges

Cache-friendly, cheap to upload to the GPU, and easy to expose to numpy later.
Residues and chains are contiguous index ranges instead of object graphs.

## 2026-11-03: Distance-based bonds for now

Design models have clean geometry, so covalent radii + 0.4 Å reproduces
template bonding. CCD templates are on the roadmap for bond orders and
messy experimental structures.

## 2026-11-03: glam for graphics math, nalgebra only for SVD

glam is the standard f32 math crate for wgpu work. nalgebra is used only in
`align` for the 3×3 SVD in f64.

## 2026-11-03: Temporary CPU preview viewport

The full workflow can be used and checked visually before the GPU renderer
exists. It will be deleted in M1.

## 2026-11-03: Natural sort for globbed `open`

Design pipelines number outputs without zero padding. ChimeraX sorts
lexicographically. This is a deliberate difference.

## 2026-11-03: Render to our own textures, not an egui paint callback

The 3D view renders into renderer-owned textures with eframe's device and
egui shows the result as a native texture. A paint callback would draw
into egui's render pass, which has no depth buffer or MSAA of our choosing
and cannot host the extra passes (post-processing, picking, offscreen
images). With our own targets, the window and `save` share one code path.

## 2026-11-03: On-demand 1-pixel pick pass instead of a per-frame ID buffer

A multisampled ID target cost several ms per frame on the user's Intel
Iris Xe at 1080p (bandwidth). Picks now redraw the scene into a 1×1 target
through a projection zoomed onto the pixel, only when the pointer rests and
something changed. The selection outline uses a 1-byte mask instead.

## 2026-11-03: Silhouettes on by default

They make tiled ribbons much easier to read, especially on white
backgrounds. ChimeraX defaults to off; `graphics silhouettes false` restores
that. Documented as a difference in COMMANDS.md.

## 2026-11-03: Ribbon LOD from the total residue count

Simple and predictable: 12 segments per residue for normal scenes, 2 (and
6-sided tubes) at 100 designs of 1000 residues, where a residue covers a
pixel or two. A screen-space LOD would be better when zooming into one of
many models; it is on the roadmap.

## 2026-11-03: Matte, occluded default look; thicker helices

The user found the ChimeraX-default look too shiny ("metallic") and the
helices too flat, and pointed to ChimeraX's nicer presets and Mol* as the
target. Both get their look from matte materials and ambient occlusion
(Mol*: roughness 1, SSAO on by default; ChimeraX: `lighting soft/full`
multishadow). flexview now defaults to specular 0.06, a softer key light,
screen-space AO, and cartoon sizes helix 2.0 × 0.8 (ChimeraX 2.0 × 0.4; reverted below),
strand thickness 0.5, coil radius 0.25. `lighting simple` + `material
default specular 0.3 exponent 30` restore ChimeraX's default. AO uses a
separate half-resolution linear-depth pass because sampling the MSAA
depth directly doubled the frame time on the Iris Xe.

## 2026-11-03: Helices follow their axis, not a spline through the CAs

Seen down the axis, a Catmull-Rom spline through CAs 100° apart is a
rounded triangle (midway between CAs it sits 1.7 Å from the axis instead of
2.3 Å), which the user found dated (NGL-like). Inside helices the path now
rotates the radial vector about a local axis between consecutive CAs
(cylindrical interpolation), so helices are round from every direction.
Short helices (< 4 residues) keep the spline.

## 2026-11-03: SVG export by tracing an ID render

The user wanted true vector export, which ChimeraX, PyMOL and Mol* lack.
Exporting the triangles was rejected: millions of mostly hidden polygons,
painter's-algorithm failures where ribbons interpenetrate, hairline seams,
and no smooth shading in SVG anyway. Instead the renderer's pick pass draws
the whole frame at 3× and the result is traced into a planar map of shared
boundary curves (the GPU resolves visibility). Geometry is accurate to about
a third of an output pixel, invisible in print. Smooth shading becomes a few
flat bands (a deliberate illustration style); `raster` keeps the
photographic look as an embedded image under vector outlines. Band colors
are display color × one lighting level per band for the whole picture,
because per-region mean colors made visible steps at residue boundaries.
The tracer lives in its own crate (`flexview-vector`), free of GPU code,
so it is unit tested on small label images.

## 2026-11-03: Thin helices again (ChimeraX thickness)

With the round, axis-following helix path in place, the 0.8 Å thick
helices looked "sausagey". The user prefers thin ribbon helices as in
ChimeraX, PyMOL and Mol*, so helices are back to 2.0 × 0.4 Å. The earlier
"too flat" impression came from the polygonal path, not the thickness.

## 2026-11-03: Sessions reference files instead of embedding them

ChimeraX sessions embed every atom. flexview's design-review sessions hold
up to hundreds of models whose files sit next to the session anyway, so a
`.fvs` stores each model's source file and model index, and only state
that commands change: positions, display arrays (run-length encoded, so a
whole-model color is one run), secondary structure, labels, camera,
graphics and aliases. Opening re-reads the files in parallel, which is as
fast as opening them. The cost: a session breaks if its files are deleted
or edited (an atom count check catches edits). JSON via `serde_json`,
written by hand rather than with derive macros, keeps `core` free of serde.

## 2026-11-03: PAE reading and domain clustering

PAE JSON is read by a small scanner straight into `Vec<f32>` instead of
through `serde_json::Value`: a 2700-residue matrix has 7 million numbers,
which as JSON values would take hundreds of MB. Domains use the same
method as ChimeraX (greedy modularity, Clauset–Newman–Moore, on 1/PAE
edges below `connectMaxPae`, resolution `cluster`), implemented on a dense
weight matrix with a lazy max-heap of all pair gains: a merge only changes
the survivor's pairs. 50 ms for 1000 residues, 0.7 s for 2700. Ties may
break differently from networkx, so a borderline residue can land in
another domain. Domain colors come from a fixed palette of distinct colors
and residues outside domains turn light gray (ChimeraX: random colors,
others unchanged), so re-coloring after a parameter change never leaves
stale colors.

## 2026-11-03: Python as a helper process instead of pyo3

The plan was an embedded interpreter via pyo3. Linking Python makes the
flexview executable depend on `python3xx.dll` at load time: without that
exact Python on the DLL path flexview would not start at all, and Windows
delay-loading cannot help because pyo3 imports data symbols. Instead
flexview starts the configured interpreter (the conda env `flexview` by
default) as a child process and talks JSON lines over pipes. Benefits:
flexview starts and works without Python; the environment can be switched
(`python use`) without rebuilding; no Python headers at build time; a
crashing or misbehaving script cannot corrupt the session; the user's own
packages (pandas, their design tools) are importable. Costs: arrays are
copied (112k atoms' coordinates: ~30 ms), a `run()` round trip is ~0.06
ms, and first use takes ~0.3 s to start Python. The roadmap's "zero-copy
views later" is dropped; shared memory could be added if copies ever
matter.

## 2026-11-03: `for` loops in the command language

Most per-design scripts in ChimeraX only loop over model numbers to run a
command. `for i in 2-100: mm #{i} to #1` covers that without Python, works
without a Python install, and is faster. Values use ChimeraX-style ranges
(`1-100`, inclusive) plus Python's `range()`; substitution uses Python
f-string braces (`{i+1}`, `{i:03}`) rather than alias-style `$1`, because
arithmetic and zero padding are what loops need (file names, offsets).
The body takes the rest of the line, as alias definitions do.

## 2026-11-04: Density maps — surface nets, no mmap, background contours

- Contours use surface nets rather than marching cubes: no 256-case
  tables to get wrong, watertight by construction, half the triangles,
  and its quads are the square mesh ChimeraX shows in mesh style. Accuracy
  comes from projecting each vertex onto the trilinear contour (Newton
  steps); a 7 Å test sphere is reproduced within 0.1 Å.
- Large flat triangles from coarse grids (molmap's resolution/3, maps at
  step 2+) showed as creases under the screen-space ambient occlusion,
  though not under plain lighting. Drawn surfaces therefore resample such
  grids to about 1 Å (within the 16 M-voxel budget) and are lightly
  Taubin-smoothed. Mesh style keeps the map's own grid.
- Maps are read into memory, not memory-mapped: mmap needs `unsafe`,
  which the workspace denies, and the f32 conversion and axis reordering
  need a copy anyway. A 64 MB 256³ map opens in about 0.35 s.
- Map surfaces are computed by the renderer, not stored in the scene: the
  window keeps showing the old surface while a background thread makes
  the new one (dragging the level stays smooth), and saved images compute
  in place so they never show a stale surface.
- Molecular surfaces are grid SES like ChimeraX's, from an exact
  Euclidean distance transform; near the atoms the exact atom depth is
  used, removing the quarter-voxel outward bias of the grid distances.

## 2026-11-04: SVG tiles share one overview

Large SVG exports used to lower `traceScale` to bound memory, losing
precision exactly where it matters (posters). They are now traced in tiles
at full scale. Two things would show seams if each tile decided alone:
shade-band thresholds (percentiles of the lighting) and depth-cue fades
(mean depth per region). Both now come from one overview render of the
whole frame at the largest scale that fits, keyed by object, so a residue
gets the same bands and fade in every tile; per-tile margins (8 trace px
per output px) keep blurring, speck merging and screen-space occlusion
from seeing the tile edge, and are cropped off before tracing. Regions cut
by a tile edge abut exactly; the 0.5 px seam stroke every fill already has
hides the antialiasing line. Cost: about 3× the time at 1080p for 2.25×
the trace pixels (100 tiled models: ~1.8 s).

## 2026-11-05: Symmetry copies are real models

`sym ... assembly`, `sym ... C3` and `unitcell` add each copy as its own
model (a chain subset of the original, made by `Structure::subset` without
recomputing bonds or secondary structure) rather than ChimeraX's
graphical clones. Every per-model feature (coloring, matchmaker, contacts
between copies, the model panel) then works on copies, and the renderer
already handles hundreds of models. A copy is saved in sessions as the
source file, the chain list and its position, so sessions stay small. The
cost is memory for very large assemblies (a 60-mer capsid is 60 structures);
instancing can be added later if that matters.

mmCIF files from the PDB usually name the space group without listing its
operators, so `unitcell` needs a table. flexview carries the 45 space
groups common for macromolecules as `x,y,z` operator strings; a unit test
checks that each is a group (closed modulo lattice translations, with
identity and no duplicates), and another that the table's I 4 matches
the SMTRY records of 1a0m.pdb.

## 2026-11-12: UI overhaul: menus for everything, an inspector, a quieter look

Features had outgrown the GUI: surfaces, measurements, contacts,
assemblies, cartoon styles, labels, quality settings, watch, fetch and
most options were command-only. Rule from now on: every command family
has a menu entry, and commands with options get an inspector control;
widgets still only build command text (logged, scriptable).

- **Menubar as the catalog, inspector for options.** The menubar (File,
  Select, Actions, Structure, Analysis, View, Tools, Help) lists every
  action; the right-hand inspector holds the parameterized controls in four
  tabs (Display, Look, Arrange, Analyze) with collapsible sections, so the
  first screen stays small. A searchable command reference covers
  aliases and plugin commands too. Right-click menus in the 3D view and
  the model list give the actions for what is under the pointer.
- **Selection-or-all target** (ChimeraX toolbar behavior) instead of
  per-widget spec fields: simple, and the inspector says which applies.
- **Sliders commit on release** (one log line per change); graphics
  sliders preview live by editing a copy of `Scene::graphics`.
- **Look.** The earlier card/pill style read as a mockup. Now: platform UI
  fonts, neutral graphite colors, 3 px radii, a dense outliner (26 px
  rows, eye icons) that scales to 100+ designs, and a real status bar
  instead of overlays on the 3D view.
- Found on the way: `color sel #808080` read the hex color as model
  808080. A trailing hex token with no color after it is now the color
  (`Args::spec_before_value`).

## 2026-11-12: Reading flexcraft DesignData natively

`open x.npz` reads flexcraft's `DesignData` in Rust rather than through the
Python helper calling flexcraft's loader. flexcraft needs jax and runs on
the cluster, not on this machine, and opening through Python would lose
the parallel, fast path that opening hundreds of designs relies on. The
format is simple (numpy arrays, AlphaFold atom14 order), so the reader
carries its own atom14/atom37 name tables and matches flexcraft's
`save_pdb` conventions (chain letters by `chain_index`, residue numbers
from `residue_index`).

`.npz` is a zip file. Instead of adding a zip crate, `io/src/npz.rs` reads
the central directory itself (with zip64, which numpy always writes) and
inflates with flate2, which was already a dependency; about 150 lines.

Designs stacked along the residue axis (Bindome) carry no explicit design
index (`batch_index` is all zero there), so the split follows the
structure of the data: a new design starts where `chain_index` goes back
down or `tie_index`/`residue_index` restarts within a chain. A homo-oligomer
tied with `tie_homomer` restarts `tie_index` only at a chain boundary and
so stays one design.

## 2026-11-18: Attributes and scores as plain numbers on residues and models

`Structure::residue_attrs` (name → one f32 per residue, NaN = no value)
and `Model::scores` (name → f32) hold everything loaded from files or
computed (contact frequencies). Numbers only: every use (coloring, specs,
sorting, keys) is numeric, and design pipelines write numbers; ChimeraX's
string and per-atom attributes can come later. Per-residue rather than
per-atom keeps 100 designs × a few attributes small and fast to save
(sessions store them directly, NaN as null). Built-ins (`bfactor`,
`kdHydrophobicity`, `plddt`, `rmsd`, …) are computed on lookup in
`core::attributes`, so specs, `color byattribute` and the table share one
definition.

Tables are matched to models by normalized name (folders, extensions
and case dropped; Rosetta's `_0001` suffix allowed), since design tables
name designs, not model numbers. Which columns mean "model" and
"residue" is guessed from common header names; `columns`/`attrName` cover
the rest. Confidence JSON is read whole with serde_json (ColabFold files
carry the PAE matrix, ~0.1 s each, in parallel); the small AlphaFold 3 /
Boltz summary files are preferred when present.

Insertion codes follow ChimeraX exactly: `:10` no longer matches 10A
(before, residue numbers alone were compared).

`mseries` now has state (`Scene::series`: the models and what was shown
before), because "flipping" left the user with one model shown and no
obvious way back. The window shows a bar while a series is active;
`mseries off`/Esc restore the earlier visibility rather than showing
everything.

## 2026-11-19: Undo by shared snapshots; analysis results as model scores

Undo stores, per logged command, the scene state before it: displays
behind `Arc`s that are re-cloned only when a model's revision changed, plus
the small scene-wide state (selection, graphics, pseudobonds, key,
tiling, series). This is simpler and more robust than per-command inverse
operations (dozens of commands, Python scripts, aliases) and costs about
the models a command touched. The "before" state is the state after the
previous logged command, so direct GUI previews (Look sliders, series
scrubbing) undo with the command that commits them. The camera is not
undone (ChimeraX doesn't either); commands that add or remove models make
no step, and closing models clears the stack because ids get reused.

Interface scores, clusters and anything else computed per model are
stored as model scores, so the score plot, the model table, `##` specs,
`color byattribute` and sessions get them without extra code. ipSAE is
computed as published (d0 from the count of rows under the PAE cutoff per
aligned row); ipTM is not recomputed from PAE (it needs the predicted
error distributions).

`fitmap` implements ChimeraX's atom mode (mean map value at atoms) with
analytic-free gradients (central differences of the trilinear map) and
adaptive steps; correlation fitting against a simulated map is left out
for now. `morph` makes frames real submodels and reuses the model-series
machinery for playback instead of adding coordinate sets to `Structure`.

## 2026-12-14: A VS Code layout on its own branch

The window was rebuilt on the branch `vscode-layout` after VS Code: title
bar with the menus, activity bar, side bar (Explorer / Models), the 3D view
as the editor, the Inspector as the secondary side bar, a bottom panel with
the command line as its terminal, and a status bar. `main` keeps the old
layout until the user has used the new one.

- **Native egui panels instead of a docking crate.** `Panel::show_collapsible`
  already has VS Code's sash behavior (drag, drag past the minimum to
  collapse, drag the edge or double-click to reopen), with no frame of
  latency. A docking library (egui_dock, egui_tiles) would allow dragging
  tabs between regions but brings its own look and state; nothing here needs
  that yet. The fixed arrangement is the point of the request.
- **The project folder is the working folder.** One notion instead of two:
  Open Folder runs `cd`, a typed `cd` moves the Explorer, relative paths in
  commands mean what the tree shows. Started with files, the window keeps the
  folder it was started in (their relative paths need it); started without,
  it restores the last project.
- **The Explorer filters to what `open` understands** (toggle for all files)
  and opens through `open`, so the log records it and many files are read in
  parallel. Scripts open (run) on double-click like in the Open dialog.
- **Icons are drawn with the painter.** The platform fonts have no symbols for
  them and egui's fallback renders emoji; drawing also keeps them sharp at
  any scale. Text arrows (`▾`) were replaced by drawn chevrons for the same
  reason.
- **Own title bar.** The window has no system frame (`with_decorations(false)`): the menus, search box, layout toggles and minimize/maximize/close sit in one bar that also moves the window (drag, double-click to maximize); thin grab areas on the edges call `BeginResize`, and a 1 px outline marks the window. Windows' snap-layout popup on the maximize button is not available this way.
- **Layout file `ui-dock.json`**, not `ui.json`, so building both branches
  does not overwrite each other's sizes.
- PAE plot, volume viewer and cluster map stay windows: they are square or
  modal and a short, wide panel suits them badly. The sequence viewer and
  score plot, which fit, are panel tabs.

## 2026-12-14: Viewer tabs by swapping scenes into the session

Each tab is a whole `Scene` (plus undo stack and cluster map), swapped into
`Session` when shown, instead of making `Session` hold a list of scenes.
Every command, panel and test keeps working on `session.scene`, and
`--nogui` is untouched; the cost is that the app must swap on every switch,
which is three `mem::swap`s. The renderer caches GPU buffers per scene
(`SceneUid`) so switching back rebuilds nothing; two scenes both have a
model #1, so the old key (model id, revision) would have shown the wrong
structure. Closing keeps the scene for Ctrl+Shift+T rather than asking
"discard?". Tabs are not saved with the layout (a project is a folder,
sessions hold one scene).

## 2026-12-14: Side-by-side viewers keep one focused scene in the session

A split shows two viewers at once, but commands, the inspector, the model list
and the sequence viewer still work on `session.scene`, which is the scene of
the **focused** group; the other group is drawn from its parked scene. Focus
follows presses (checked before drawing, from last frame's group rectangles) so
a click acts on the viewer it landed in. This costs a swap on focus change and
keeps every command and panel unaware of groups. Two viewers need two render
targets, so the renderer has `VIEWS` = 2 targets, and a pick belongs to the view
it was requested in. At most two groups, side by side: the Inspector and
the side bar already take most of the width, a third would be cramped; the
other regions can be collapsed (Ctrl+B, Ctrl+I, Ctrl+J) when room is needed.
Cameras are linked by copying the focused camera after each frame, not by
sharing one, so each viewer keeps its own aspect ratio and unlinking leaves both
where they are. Splitting makes an empty viewer rather than a copy, because a
scene cannot be cloned cheaply and what one wants to compare is usually
different files.

## White default background, smoother ambient occlusion

The viewer starts on a white background, which is what most people use for
structures; `set bgColor black` or the Interactive preset switch back. The
half-resolution SSAO looked grainy on ribbons, so it now reconstructs normals
with central differences on smooth surfaces (edges still use the smaller-step
side), takes 16 instead of 12 samples, applies a gentler contrast curve
(pow 1.6 instead of squaring). The upsample keeps equal spatial weights: a
tent filter was tried and showed the 4x4 sample pattern as a grid. Cost is a few percent of frame time.

## The VS Code layout is the default; the old one stays as a legacy mode

The branch `vscode-layout` became the main line. The earlier window (toolbar
row, model list left, inspector right, log below, system frame) is kept as
`app/classic.rs`, switched by `ui layout classic|default` / View ▸ Classic
layout and remembered in ui-dock.json. It is not a copy of the old code: it
places the same panels (model list, inspector, terminal, status bar, viewer)
the default layout uses, so fixes to them apply to both, and only the old
toolbar was ported. The price is that the classic layout shows one viewer at
a time (no tab strip). The window frame is toggled at run time
(`ViewportCommand::Decorations`), so no restart is needed.

## One neighbor grid for every spatial query

Code review (2026-12-16). SASA, contact/clash search and zone specifiers each
built a private `HashMap<[i32;3], Vec<_>>` grid, 27 hash lookups per query,
next to the counting-sort `core/src/grid.rs` that bonds and DSSP already used.
All three now use `Grid` (new `any_near` for early-exit queries). Results are
unchanged: a query only needs a superset of the 27 surrounding cells, and the
callers filter by exact distance. Contact pairs may come out in a different
order within one atom; the final sort is by overlap, so only exact ties can
swap places.

Reviewed and left alone on purpose: the classic layout (a supported legacy
mode, see above), `expect` calls on model ids that were just resolved or
added (invariants, not input handling), `Vec::remove(0)` on the bounded undo,
closed-tab and column caches (tens of entries), and the 50 ms wait for the
Python stderr reader in `python/mod.rs` (`died`): joining the reader instead
could hang if a grandchild process keeps the pipe open.

## App icon

The icon is draft 02 ("ribbons dark": the app's own flat pastel helix and
strand on the UI's dark gray, no gradients or effects), chosen on 2026-12-17.
Source: `assets/icon/flexview.svg`; `assets/icon/png/` holds it rendered at
16–256 px (Edge headless, transparent background) and `flexview.ico` packs
those PNGs. The window icon and the title bar logo use the 256 px PNG
(`app::ICON_PNG`); `crates/app/build.rs` embeds the `.ico` in the exe with
`winresource` (a missing resource compiler only warns). The other drafts and
the script that drew them stay in `assets/icon-drafts/` and
`tools/make-icon-drafts.py`.

## Nucleic acids: flat band plus ladder; ligands as ball-and-stick

A nucleic acid used to load as a thin round tube, which hid that it is a
helix with bases. It is now a flat 1.8 × 0.5 Å band (width toward C1', as for
strands) with a ladder like ChimeraX's `nucleotides ladder`: one rung per
base pair, a stub for each unpaired base, colored by base. Pairs come from
geometry (≥2 base-atom contacts ≤3.5 Å, C1'–C1' 8–12 Å) so the ladder needs
no `hbonds` run and works on any file; the cost is O(nucleotides) per
rebuild of a model's atoms. Rungs are built in `gfx/instances.rs` next to the
bond cylinders (picking selects the residue), not stored in the structure, so
they follow the model position, selection and SVG export for free. Per
residue `Display::ladder_shown` says who takes part; sessions without it get
"nucleic with cartoon".

Ligands (multi-atom heteroresidues) default to ball-and-stick, and, when the
structure has a polymer, light-green carbons so they stand out from the
chain color. A lone small molecule keeps the model color.

## Side chains stay anchored whatever the spec picked

An atom hidden under the cartoon (CA, proline N) now counts as shown when the
atom it is bonded to is shown (`gfx/instances.rs`, `bond_drawn`). Before, the
bond to the CA was drawn only if the CA's own `atom_shown` was set, so
`show :<4 & sideonly`, picking single atoms or similar left side chains
floating beside the cartoon. Backbone–backbone bonds under the ribbon stay hidden.

## Typing goes to the command line

With no text field focused, printable typing opens the command line (panel
shown, text appended) and Enter alone jumps to it. flexview has no
single-letter shortcuts (only Ctrl/Alt combinations, PageUp/PageDown for
`mseries`, Esc), so nothing is shadowed; menus, the palette and text fields
keep their keys. The command line also has a steady caret and takes clicks on
its whole row, and history (↑/↓) works whenever the field has focus.

## Regions draw their content inside a fixed, clipped rectangle

Reported: the plot tab in a short bottom panel pushed the panel out of its
slot, so its tabs and edge could not be used. Cause: egui lets content bigger
than an `exact_size` panel move the panel (the old code already worked around
this once, for the inspector, with a horizontal scroll area). Instead of
fixing tabs one by one, every region now draws through `contained` (fixed
rectangle, clipped), and bottom-panel tabs that can be taller than the panel
scroll. A headless test sweeps all region configurations at 1500 x 900,
1000 x 620 and the 800 x 520 minimum window, so a new widget with a large
minimum size cannot silently break a layout again. Windows below 800 x 520 are
not supported (the app enforces the minimum).

## The Windows exe carries its C runtime

`.cargo/config.toml` sets `+crt-static` for `x86_64-pc-windows-msvc`, so
`flexview.exe` has no dependency on VCRUNTIME140/MSVCP140 (checked by
scanning the binary: only Windows system DLLs remain) and can be sent to a
Windows 11 machine as a single file. Cost: about 240 KB more exe. Remove the
file to go back to the shared runtime.

## Abbreviated commands

`commands::match_command` resolves a typed word exactly (name or alias), else
as the prefix of exactly one command name or alias, like ChimeraX; several
matches are an error listing them. Order in `run_one`: user alias, built-in
exact, a plugin command already known by that name, unique built-in prefix,
then plugin lookup (which may start Python, so it is last). `~` forms match
only `~` forms. The command-line hint shows the resolved command. Undo
bookkeeping resolves the word too, so `und` is not itself an undo step.

## A click on empty space clears the selection

A plain left click (not a drag, so rotating never clears) on a pixel where
the pick pass found nothing runs `select clear`; Ctrl-click does as before.
Clicking a structure without Ctrl still does nothing, so the selection is
not lost by accident while rotating.

## Ctrl-Shift-click selects a range; adding moved to Ctrl-Alt

Ctrl-click now also sets an anchor (per viewer: model and residue index).
Ctrl-Shift-click selects every residue from the anchor to the clicked one as
one `select #m/C:lo-hi` (insertion codes included), replacing the selection,
when both are in the same chain of the same model; otherwise it selects just
the clicked residue and makes it the new anchor. The old meaning of
Ctrl-Shift-click (add) moved to Ctrl-Alt-click. The range is by residue order
in the file, which for a chain is sequence order.
