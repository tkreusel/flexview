# flexview

A fast, focused molecular viewer for protein design, using ChimeraX's command
language. You open a folder of designs, superpose them, tile them and color
them by pLDDT/B-factor, all from the command line in the window or from
scripts.

## Run

```bash
cargo run --release                       # empty window
cargo run --release -- designs/*.pdb      # open files on start
cargo run --release -- designs/*.pdb --cmd "mm all to #1; tile; color bfactor palette alphafold"
cargo run --release -- --nogui a.pdb b.cif --cmd "mm #2 to #1"   # no window, print log
```

The built program is `target/release/flexview.exe`. You can also drag files
onto the window or use File → Open.

## Typical session

```
open C:/designs/round3/*.pdb
matchmaker all to #1
tile
color bfactor palette alphafold
```

Mouse: left-drag rotates (each model on its own after `tile`), right- or
middle-drag pans, scroll zooms. Hover shows the atom or residue under the
pointer; Ctrl-click selects it. Click a model card to view it, double-click
to show only that model, right-click for more. Up and Down in the command
line browse the history, Tab completes command names.

Save pictures with `save picture.png` (or File → Save image, Ctrl+S); this
also works without a window: `flexview --nogui a.pdb --cmd "save a.png"`.
`save figure.svg` writes vector graphics instead: shapes grouped by model,
chain and residue that you can edit in Illustrator or Inkscape (`style
banded|flat|raster`, see [docs/COMMANDS.md](docs/COMMANDS.md)).

All commands: [docs/COMMANDS.md](docs/COMMANDS.md) or `help` in the app.
Plans: [docs/ROADMAP.md](docs/ROADMAP.md).

## Status

M0 (foundation), M1 (GPU renderer), M2 (structure features), M3
(design-review conveniences), M4 (scripting) and M5 (density maps,
surfaces) are done:

- ribbons, sticks, spheres, matte lighting with ambient occlusion,
  silhouettes and optional shadows (`lighting full`); labels; image export
- DSSP secondary structure for files without HELIX/SHEET records (design
  models), secondary-structure-aware `matchmaker`, `align`
- NMR ensembles / multi-model files as submodels (`#1.3`), gzip files,
  `open 1abc` / `open alphafold:P69905` with a local cache
- element and attribute specifiers (`hide H`, `@@bfactor>70`)
- `turn`/`move`/`roll`, `graphics quality` for slower GPUs
- flipping through designs (`mseries next`, PageDown), a sortable metrics
  table (length, pLDDT, RMSD), `watch` a folder for new models
- sequence viewer (copy with Ctrl+C), PAE plot and domain coloring
  (`alphafold pae`), sessions (`save x.fvs`), aliases, presets, startup
  script

- `for i in 2-100: mm #{i} to #1` loops; Python one-liners (`py …`),
  scripts and plugins in the conda env `flexview`
  ([docs/PYTHON.md](docs/PYTHON.md))

- density maps (`.mrc .map .ccp4`, `open emdb:1080`): contour surfaces or
  mesh, Volume viewer with a draggable level, `molmap`; molecular surfaces
  (`surface`), `transparency`

All planned milestones are done; `fitmap` is the open item (docs/ROADMAP.md). Renderer benchmark:
`cargo run --release -p flexview --example bench`.
