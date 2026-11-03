# Roadmap

Plan of record. Tick items when done and add items as they come up. Order
within a milestone is a suggestion. The guiding workflow: open many design
models → superpose → tile → color by B-factor/pLDDT → inspect.

## M0: foundation ✅

- [x] Workspace, crates, lints, docs, test data
- [x] Data model (SoA structures, scene, camera, selection, colors, palettes)
- [x] PDB and mmCIF readers, distance-based bonds, file secondary structure
- [x] Atomspec subset (hierarchy, keywords, `~ & |`, parentheses, wildcards)
- [x] Commands: open (globs, natural sort, .cxc), close, save (effect), cd,
      matchmaker, tile, view, color (name/bfactor/bychain/byelement/byhetero),
      rainbow, show/hide, cartoon, style, select, log, help, exit
- [x] App shell: menu, model list, log, command line with history,
      drag-and-drop, `--nogui`, `--cmd`
- [x] Temporary CPU preview viewport (egui shapes) with rotate/pan/zoom and
      independent rotation after `tile`

## M1: GPU renderer (`crates/gfx`) ✅

Goal: smooth at 100 tiled designs or a 100k-atom structure; good-looking
default lighting. See ARCHITECTURE.md § Renderer for the design.

- [x] wgpu device shared with eframe; the scene renders into our own
      textures (4× MSAA color + selection mask + depth), shown as an egui
      native texture (not a paint callback, see DECISIONS.md)
- [x] Per-model GPU buffers rebuilt only when `Model::revision` or the
      selection changes (in parallel); ribbon meshes only when their
      geometry inputs change, recoloring just rewrites per-residue colors;
      per-frame uniforms = view/proj + per-model `position` matrices
- [x] Atoms as ray-cast sphere impostors (instanced quads, exact depth,
      alpha-to-coverage edges)
- [x] Bonds as cylinder impostors (box hulls), half-colored
- [x] Ribbons: Catmull-Rom through principal atoms, frames from C=O,
      helix ellipse / strand slab with arrowheads / coil tube (ChimeraX
      sizes), helix ends taper into coil; LOD from total residue count
- [x] Lighting: ChimeraX `lighting default` (key + fill, ambient, specular,
      depth cue); silhouettes (`graphics silhouettes`)
- [x] Picking: on-demand 1-pixel pick pass (model, kind, atom/residue)
      → hover label, ctrl-click select
- [x] Offscreen render for `save image.png` (width/height/supersample),
      also headless in `--nogui`
- [x] Delete `app/src/preview.rs`
- [x] Benchmark (`cargo run --release -p flexview --example bench`):
      100 × 1029-residue designs tiled at 1920×1080, 4× MSAA, silhouettes,
      Intel Iris Xe (the user's laptop, integrated GPU): mean 7.9 ms /
      median 7.0 ms per frame including waiting for the GPU (2.3 M
      triangles). Recoloring all 100 models: 1.8 ms of buffer updates.
- [x] UI redesign: dark theme, toolbar with quick actions and color
      presets, model cards (visibility, view, show-only, context menu),
      styled log, command line with usage hints and Tab completion,
      empty-state and drop overlays, status line

Found along the way (later):
- [ ] Screen-space ribbon LOD (rebuild per model when its on-screen size
      changes a lot); today LOD depends only on the total residue count
- [x] Ambient occlusion (`lighting soft`); shadows moved to M2
- [ ] Integrated GPUs: optional MSAA off / render scale for 4K screens

## M2: structure features needed for the workflow

- [ ] DSSP secondary structure when the file has none (design models usually
      lack HELIX/SHEET); run automatically after open, like ChimeraX
- [ ] matchmaker secondary-structure score mixing (ChimeraX default 30%,
      helix/strand gap-open 18, other 6); needs DSSP
- [ ] Multi-model files (NMR, trajectories) as submodels `#1.1`, `#1.2`;
      hierarchical model IDs in atomspec
- [ ] `align` command (explicit atom pairs, `cutoffDistance`)
- [ ] `open` by PDB ID (fetch from RCSB, cache in user dir) and AlphaFold DB
- [ ] gzip-compressed files (`.pdb.gz`, `.cif.gz`)
- [ ] hybrid-36 numbering in PDB files
- [ ] CCD templates for standard residues (bond orders, robust bonding
      for poor geometry); CONECT records
- [ ] Hydrogens: `hide H`, element specifiers (`@@element=C` or bare symbols)
- [ ] `label` (residue/atom labels; needs text rendering in gfx)
- [x] `lighting default|simple|soft|flat`, `material default|dull|shiny`,
      screen-space ambient occlusion (`set bgColor`, `graphics silhouettes`
      done in M1)
- [ ] Cast shadows (`lighting full`, `lighting shadows true`)

## M3: design-review conveniences

- [ ] Fast flipping: `view` cycling / "next model" key showing one model at a time
- [ ] Per-model metrics table (pLDDT mean, RMSD to reference after mm, length)
      sortable in the model panel; click to view
- [ ] Watch a directory and auto-open new files (pipeline output)
- [ ] PAE viewer for AlphaFold/ColabFold JSON
- [ ] Sequence viewer for the open models
- [ ] Sessions (own format: file list + positions + display state)
- [ ] Startup script (`~/.flexview/startup.cxc`) and user presets/aliases

## M4: Python scripting (`crates/py`, pyo3)

- [ ] Embedded interpreter (lazy init: no cost unless used); `runscript file.py`
      and `open file.py`
- [ ] `flexview` module: `run(cmd)`, models, per-atom arrays as numpy
      (copy-out first, zero-copy views later), set colors/positions
- [ ] Plugin folder `~/.flexview/plugins/*.py` with `register(api)` adding
      commands; no metadata files
- [ ] Rule: Python never runs per atom or per frame

## M5: EM density maps

- [ ] MRC/CCP4 reader (memory-mapped), map models in the scene
- [ ] Parallel marching-cubes isosurface; threshold changes interactive
      (recompute in background, show previous meanwhile)
- [ ] `volume #n level x color c style surface|mesh`, `fitmap` later
- [ ] Molecular surfaces (Gaussian-density surface via the same marching
      cubes; SES only if really needed)
