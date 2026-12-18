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

## M1: GPU renderer (`crates/gfx`) ✅ done 2026-11-03

Goal: smooth at 100 tiled designs or a 100k-atom structure; good-looking
default lighting. See ARCHITECTURE.md § Renderer for the design.

Renderer core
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
- [x] Picking: on-demand 1-pixel pick pass (model, kind, atom/residue)
      → hover label with B-factor/pLDDT, ctrl-click select (no per-frame
      ID buffer: too expensive on integrated GPUs)
- [x] Offscreen render for `save image.png` (width/height/supersample),
      also headless in `--nogui`, through an `ImageSaver` the app installs
      (replaces `Effect::SaveImage`, so images are taken in command order)
- [x] Delete `app/src/preview.rs`

Cartoons
- [x] Nucleic acids: flat band along C4' turned towards C1', bases as a
      ladder (rungs for base pairs, stubs otherwise, colored by base);
      `nucleotides ladder|off`. Ligands: ball-and-stick, own carbon color
- [x] Catmull-Rom path through principal atoms, frames from C=O, strand
      slab with arrowheads, coil tube, helix ends taper into coil; LOD
      from total residue count
- [x] Helices follow their axis (cylindrical interpolation between CAs),
      so they are round when seen down the axis instead of polygonal;
      thin 2.0 × 0.4 Å ribbons as in ChimeraX
- [x] Strand ends: path extends half a residue past chain ends (complete
      C-terminal arrows), terminal carboxylate ignored for orientation,
      strand orientations smoothed, pleat removed at strand ends

Look
- [x] Matte default material (specular 0.06), softer key light, ambient
      slightly brighter from above
- [x] Screen-space ambient occlusion (half resolution, 12 Å radius,
      4×4 rotation tile + depth-aware 4×4 blur; about 1 ms per frame)
- [x] Silhouettes (on by default), depth cue, green selection outline

Commands added
- [x] `set bgColor`, `graphics silhouettes`, `lighting
      default|simple|soft|flat` with intensities / `multiShadow` /
      `depthCue`, `material default|dull|shiny`, `turn`

Core changes made for the renderer
- [x] `Selection::revision()` (selection changes do not bump models)
- [x] `Scene::graphics` (background, silhouettes, lighting, material)
- [x] Tighter bounding spheres (radius to the farthest atom), cached per
      model, so `view`/`tile` fit closer and per-frame bounds are cheap

App and UI
- [x] UI redesign: dark theme, toolbar with quick actions, color presets,
      lighting menu and background swatches; model cards (visibility,
      view, show-only, context menu); styled log (click a command to
      reuse it); command line with usage hints and Tab completion;
      empty-state and drop overlays; status line; window starts maximized
- [x] Startup commands run after the first frame, so `view` fits the real
      window size

Validation
- [x] WGSL shaders validated with naga in unit tests; headless GPU tests
      (picking, image export) that skip without a GPU adapter
- [x] Benchmark (`cargo run --release -p flexview --example bench`):
      100 × 1029-residue designs tiled at 1920×1080, 4× MSAA, silhouettes,
      Intel Iris Xe (the user's laptop): mean 7.9 ms / median 7.0 ms per
      frame on mains power before ambient occlusion (2.3 M triangles);
      occlusion adds about 1 ms (measured A/B on battery, where all
      numbers are about 2× higher). Recoloring 100 models: about 2 ms of
      buffer updates.

## M2: structure features needed for the workflow ✅ done 2026-11-03

Opening 100 copies of 3fx2 (release, warm file cache): about 160 ms with
or without HELIX/SHEET records, so DSSP on open costs no measurable time.

- [x] DSSP secondary structure when the file has none (design models usually
      lack HELIX/SHEET); run automatically after open, like ChimeraX; `dssp`
      command. 9 Å CA grid, two best acceptors per donor, parallel donors:
      0.75 ms per 1029-residue design (vs 10.7 ms to build it), 37 ms for
      100 designs, 126 ms for 103k residues
- [x] matchmaker secondary-structure score mixing (ChimeraX default 30%,
      helix/strand gap-open 18, other 6); `ssFraction`, `gapOpenHelix` etc.
- [x] Multi-model files (NMR, trajectories) as submodels `#1.1`, `#1.2`;
      hierarchical model IDs in atomspec (`#1.2-5`, `#1,2.3`); grouped,
      collapsible cards in the model panel
- [x] `align` command (explicit atom pairs, `cutoffDistance`)
- [x] `open` by PDB ID (fetch from RCSB, cache in user dir) and AlphaFold DB
      (`open 1abc`, `pdb:`, `alphafold:`; ureq + rustls)
- [x] gzip-compressed files (`.pdb.gz`, `.cif.gz`)
- [x] hybrid-36 numbering in PDB files (residue numbers, atom serials)
- [x] CCD templates for standard residues (bond orders, robust bonding
      for poor geometry); CONECT records. Bond detection now uses a sorted
      grid and runs in parallel
- [x] Hydrogens: `hide H`, element specifiers (bare symbols, case-sensitive)
      and attribute tests (`@@element=C`, `@@bfactor>50`, `::number<10`,
      `::ss_type=1`)
- [x] `label` (residue/atom labels): text rasterized with ab_glyph into an
      atlas, screen-facing quads on top with a halo; in saved images too
- [x] Separate strands that touch end to end (per-element `ss_id` from
      HELIX/SHEET records or DSSP), so each gets its own arrow like ChimeraX

Renderer follow-ups (from M1)
- [x] Cast shadows (`lighting full`, `lighting shadows true`): key-light
      shadow map, orthographic depth pass with impostors ray-cast along
      parallel rays, 3×3 PCF
- [x] Screen-space ribbon LOD (per model from pixels per residue, with
      hysteresis; budget over the models in view); `graphics quality
      ribbonDivisions`
- [x] Integrated GPUs: `graphics quality antialias 1` / `renderScale`
- [x] `turn` options (`frames`, `models`, `center`), `move`, `roll`,
      `stop`, `wait`

## M2b: SVG vector export (built in parallel with M2) ✅ done 2026-11-04

Goal: `save fig.svg` writes a real vector figure, editable in Illustrator /
Inkscape, grouped by model / chain / residue. None of ChimeraX, PyMOL or
Mol* can do this. Not a vector copy of the photoreal render: an
illustration style (flat or banded shading) that the viewer can preview.
Approach: trace a high-resolution ID render instead of exporting triangles
(the GPU depth test resolves visibility and intersections; size scales with
what is visible, not with triangle count). See DECISIONS.md.

- [x] Full-frame ID render at N× size (pick pipelines + depth readback) and
      a lighting-only pass (white surfaces, AO kept) for shade bands
- [x] Vectorizer crate `flexview-vector`: label image → planar map of shared
      boundary chains (no seams), smoothing, Douglas–Peucker, cubic Béziers
- [x] SVG writer: `<g>` per model / chain / residue (`m1-A-23`), banded
      fills (display color × per-band lighting level), silhouette strokes
      per model, seam strokes, background rect
- [x] `save x.svg [width w] [height h] [traceScale 3] [bands 3] [style
      banded|flat|raster]`; log line with size, paths and time
- [x] Validation: resvg round trip vs the PNG render (coverage IoU, mean
      color difference) in `gfx/tests/svg.rs`; `svg2png` example for
      looking at exports. 60 tiled 3fx2 at 1920×1080: 5 s, 4.9 MB
- [x] Viewer preview of the same look (`lighting toon`, `lighting bands n`)
- [x] Depth cue in SVG (per-region fade toward the background)
- [x] Trace large images in tiles instead of lowering `traceScale` (margin
      cropped before tracing; thresholds, colors and depths from one
      overview, so no seams)
- [x] Faster export for 100+ models: speck cleanup in parallel stripes,
      row-parallel blur, sampled percentiles, parallel loop scan and path
      text (`FLEXVIEW_SVG_TIMING=1` prints phase times). 100 tiled 3fx2 at
      1920×1080: ~0.6 s (shade bands 140 → 40 ms, specks 130 → 50 ms)
- [x] Labels as `<text>`; map and molecular surfaces through the same path
      (own pick kind and groups), transparent surfaces as a `fill-opacity`
      layer; mesh-style maps reported, not exported

## M3: design-review conveniences ✅ done 2026-11-03

- [x] Fast flipping: `mseries` (ChimeraX) plus `mseries next|previous`,
      PageDown/PageUp and toolbar buttons, showing one model at a time
- [x] Per-model metrics table (pLDDT mean, RMSD to reference after mm, length)
      sortable in the model panel; click to view; `info models`
- [x] Watch a directory and auto-open new files (pipeline output):
      `watch folder [pattern] [alignTo spec]`, polled by the app, opens
      files once their size stops changing
- [x] PAE viewer for AlphaFold/ColabFold/AF3 JSON: `alphafold pae`, plot
      window (ChimeraX colors, chain dividers, model menu, hover readout,
      drag to select, 3D ring), `colorDomains` (greedy modularity as
      ChimeraX), PAE file found next to the model, AlphaFold DB download,
      kept in sessions
- [x] Found on the way: Ctrl+C sequence copy, `info sequence`, block
      selection in the sequence viewer; `Model::source` (file and model
      index) for sessions
- [x] Sequence viewer for the open models: rows filter (shown/selected/
      all), residue-number columns, differences to the first row, motif
      search, overview strip, block selection, Ctrl+C copy (plain/FASTA),
      hover linked both ways with the 3D view; `info sequence`
- [x] Sessions (`save x.fvs` / `open x.fvs`: JSON with the file list,
      positions, RLE-packed display state, camera, graphics, aliases;
      files re-read on open, relative paths survive moving the folder)
- [x] Startup script (`~/.flexview/startup.cxc`) and user presets/aliases
      (`alias` with `$n`/`$*`/`$[ $]`, `preset` built-in + `presets/*.cxc`)

## M4: Python scripting ✅ done 2026-11-03

- [x] Python on first use only (no cost otherwise): a helper process with
      the conda env `flexview` (not pyo3, see DECISIONS); `runscript
      file.py`, `open file.py`, `py one-liner`, `python info|restart|use`
- [x] `flexview` module: `run(cmd)`, models, per-atom/per-residue arrays as
      numpy (copies; zero-copy dropped), set colors, B-factors, positions;
      PAE, sequence, secondary structure, RMSD
- [x] Plugin folder `~/.flexview/plugins/*.py` with `register(api)` adding
      commands (`add_command`); loaded on the first unknown command
- [x] Rule: Python never runs per atom or per frame (no per-frame
      callbacks; whole arrays only)
- [x] `for var in values: commands` loops in the command language (no
      Python needed): ranges, `range()`, lists, models, file globs;
      `{i+1}` arithmetic and `{i:03}` padding in the commands

## M5: EM density maps ✅ done 2026-11-04

- [x] MRC/CCP4 reader (read into memory: mmap needs `unsafe`), map models
      in the scene (no atoms; model-level specs), `open emdb:N`, `save x.mrc`
- [x] Parallel isosurface (surface nets + contour projection, coarse grids
      resampled and smoothed); threshold changes interactive (background
      job per map, previous surface shown meanwhile); Volume viewer with a
      draggable histogram level
- [x] `volume #n level x color c style surface|mesh` (+ rmsLevel, sdLevel,
      step, transparency), `measure mapstats`, `molmap`
- [x] `fitmap` (atom mode, local and `search n`; 2026-11-19)
- [x] Molecular surfaces: grid SES per chain (distance transform, as
      ChimeraX) and Gaussian surfaces with `resolution`; `transparency`

## M6: analysis and display conveniences (from the ChimeraX/Mol* comparison) ✅ done 2026-11-05

- [x] Zone specifiers `@<5`, `:<5`, `#<5`, `>` (shared uniform grid per evaluation)
- [x] Measurements: `distance`, `angle`, `torsion`; `contacts`, `clashes`,
      `hbonds` as dashed pseudobonds (window, PNG and SVG with occlusion)
- [x] `measure sasa`, `measure buriedarea`, `interfaces` (Shrake–Rupley)
- [x] Surface properties: `coulombic` (per-vertex surface colors; simple
      charge set), `color byhydrophobicity`
- [x] Cartoon styles: `cartoon style` width/thickness, xsection
      (oval/rectangle/barbell), strand and helix arrows, tube helices
- [x] Biological assemblies (`sym #1 assembly 1`) from mmCIF/PDB REMARK 350,
      point-group copies (`sym #1 C3`), crystal unit cells (`unitcell`)
      with a space-group table for mmCIF files without operators
- [ ] Later: graphical instances for large assemblies (capsids with
      thousands of copies), `sym clear`, icosahedral/helical symmetry

## M7: flexcraft data (proposals from the flexcraft survey, 2026-11-05)

- [x] `open x.npz`: flexcraft DesignData, several designs per file as
      submodels (Bindome stacking and a leading design axis); own zip/npy
      reader (no new dependency)
- [ ] Check on a real Bindome npz from the cluster (tests use files built
      from 1a0m.pdb to the documented layout: `testdata/make_designdata.py`)
- [x] Per-residue attributes and model scores: `defattr` (ChimeraX
      `.defattr`, CSV/TSV, Rosetta `.sc`, NPZ, JSON; `open` for tables),
      `color byattribute`, `key` (window, PNG, SVG), sessions
- [x] Score tables with design folders: `scores` reads AlphaFold 3 / Server,
      Boltz and ColabFold confidence files next to the models; score columns
      in the model table; `##iptm>0.8`; frequency contacts over many
      complexes (`contacts … frequency true` → `contact_frequency`)
- [x] Atom specs: insertion codes (`:52A`), model attributes (`##name`,
      scores), several tests per word (`::a>1,b<2`), loaded residue
      attributes (`::conservation>0.5`, `::^x`)
- [ ] Later: string-valued attributes, per-atom loaded attributes, a key
      for categorical colorings (by chain, PAE domains)

## M8: UI overhaul ✅ done 2026-11-18

Goal: every feature reachable without the command line, without crowding
the first screen; a quieter, desktop-tool look. See ARCHITECTURE.md § App UI.

- [x] Menubar covering every command family (File, Select, Actions,
      Structure, Analysis, View, Tools, Help), commands as tooltips
- [x] Inspector panel (Ctrl+I, `ui tool show inspector`): Display, Look,
      Arrange, Analyze tabs; selection-or-all target; slider previews
- [x] Dialogs: Fetch by ID (Ctrl+F), Export image with PNG/SVG options
      (Ctrl+Shift+S), Watch folder, Command reference (`ui tool show commands`)
- [x] Right-click menus in the 3D view; richer model context menus (color,
      display, superpose, PAE, assemblies, info)
- [x] Volume viewer: σ levels, color, statistics, save, molmap; PAE window
      loads PAE per model or from a file
- [x] Look: platform fonts, graphite theme, compact outliner with name
      filter, status bar (selection, motion, background work, watches,
      working folder)
- [x] `color sel #808080` reads the hex as a color
- [x] Window check (screenshots at 125% scaling): fixed the model panel growing
      to its maximum width, uneven button rows, emoji glyphs for ◀ ▶, cramped
      menu titles, the status bar counting only drawn atoms
- [x] Found on the way: `lighting bands n` was parsed as the toon preset; the
      `color` command knew only ~60 names (now all CSS colors)
- [x] Narrow windows: toolbar groups that do not fit go into a "More ▾" menu
      (dropdowns first, then colors, then view buttons, then Open/Fetch)
- [x] Panel layout kept between runs (`~/.flexview/ui.json`: open panels,
      sizes, inspector tab, model table view and score columns)
- [x] `view orient` and a Reset button (after spinning there was no way back)
- [x] Model series mode: bar over the view (Prev, scrub slider, Next, Play,
      Show all), Esc / `mseries off` / `~mseries` restore what was shown
      before, `mseries goto`

## M9: design analysis and editing comforts ✅ done 2026-11-19

- [x] Interface scores from PAE when it loads: `ipae`, `ipae_min`, `ipsae`
      (Dunbrack 2025), `iplddt`
- [x] Score plot (`plot x y`): any two model attributes, linked to the 3D
      view and selection (hover, click to view, box select, flip through)
- [x] `cluster`: pairwise RMSD (index or sequence pairing, `alignOn` for
      binder poses), Taylor–Butina clusters as scores, colors, centers
- [x] `morph`: interpolated frames as submodels, played as a model series
- [x] `fitmap`: rigid atom-mode fit, random-placement search
- [x] `undo` / `redo` (Edit menu, Ctrl+Z / Ctrl+Y)
- [x] `fitmap resolution` (correlation with a simulated map)
- [x] `morph method corkscrew` (default): screw motion per chain
- [x] Cluster RMSD heatmap window
- [x] Residue points in the score plot (`plot residues x y`)
- [x] Undo of residue attributes and scores
- [ ] Later: rigid segments within chains for morph, `fitmap` metric
      choice and symmetric fits

## M10: VS Code layout (branch `vscode-layout`, 2026-12-14)

Goal: the layout and look of VS Code: project folder on the left, the
command line as the terminal at the bottom, the 3D view as the editor, with
regions that resize as easily. See ARCHITECTURE.md § App UI. Not yet merged
into `main`; the old layout is still there.

- [x] Dark Modern palette and metrics (`theme.rs`), painter-drawn icons (`icons.rs`)
- [x] Title bar with the menus, a search box and layout toggles; activity
      bar (Explorer, Models with count badge, command palette)
- [x] Explorer: project folder = working folder (`cd`), restored at start with
      its expanded folders and recent list; filter to openable files
      (toggle), natural sort, multi-select, keyboard, context menu (open,
      open all in folder, copy path, insert into the command line, reveal),
      refreshes by itself, marks open files, empty state with recent folders
- [x] Panel at the bottom: command line + log (terminal look), Sequence and
      Score plot as tabs, maximize, clear; Ctrl+J / `` Ctrl+` ``
- [x] Secondary side bar for the Inspector; editor tab bar with the old
      toolbar as icon actions and an overflow menu
- [x] Resizable, collapsible regions (drag, drag past the minimum, double-click
      the edge), sizes kept in `ui-dock.json`, View ▸ Reset layout
- [x] Quick Open (Ctrl+P) and command palette (Ctrl+Shift+P) that can run
      typed commands; folder drop becomes the project folder
- [x] Window title with the folder, status bar with folder, models, atoms
- [x] Viewer tabs: several viewers (own scene, camera, look, undo) as tabs next to Viewer; new, close, reopen, reorder, rename, context menu; Explorer opens into the showing one or into a new one
- [x] Side-by-side viewers (split editor): two groups, focus follows clicks, drag tabs between groups, open to the side from the Explorer, linked cameras, `ui viewer split|unsplit|side|link`
- [ ] Check by eye: dragging the region edges (cursor, accent line, collapse
      and reopen), the explorer context menu, keyboard navigation in the tree,
      the palette with the keyboard, 100 % and 150 % scaling
- [ ] Later: dock PAE / volume / cluster windows as panel tabs; move the Models
      view to the right side bar; drag files from the Explorer into the view;
      pin the panel to the right

## Next: open items and backlog (2026-12-14)

Open items from the milestones above:

- [ ] Check DesignData on a real Bindome `.npz` from the cluster (M7)
- [ ] Python: read and set residue attributes and model scores
      (`model.scores`, `model.residue_attribute(name)`, setters), so
      scripts can add metrics that then plot, color and sort like the rest
- [ ] Window checks still to do by eye: series bar, inspector
      attribute/cluster/fit/morph sections, score plot, cluster heatmap,
      "More ▾" at 150% scaling, right-click menu on a residue
- [ ] Later (M6): graphical instances for large assemblies, `sym clear`,
      icosahedral/helical symmetry
- [ ] Later (M7): string-valued and per-atom attributes, keys for
      categorical colorings (chains, PAE domains, clusters)
- [ ] Later (M9): rigid segments within chains for `morph`, `fitmap`
      metric choice and symmetric fits

Backlog (proposed 2026-11-19, not yet chosen):

- [ ] Design triage: keyboard tags (keep/maybe/reject) and notes while
      flipping, stored as scores (`##keep`), export of the shortlist
- [ ] Contact sheet: top N designs tiled with names and scores as captions
      in one image
- [ ] Open and watch files on the cluster over SSH (`open ssh://…`)
- [ ] Clipping planes (`clip near/far`, slab)
- [ ] Movie recording (`movie record`, `movie encode` to MP4)
- [ ] `swapaa` / rotamers for quick mutations
- [ ] Add hydrogens (`addh`) for better H-bonds and electrostatics
- [ ] 2D labels and arrows on figures (`2dlabels`)
