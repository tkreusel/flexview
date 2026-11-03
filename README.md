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

All commands: [docs/COMMANDS.md](docs/COMMANDS.md) or `help` in the app.
Plans: [docs/ROADMAP.md](docs/ROADMAP.md).

## Status

M0 (foundation) and M1 (GPU renderer) are done: ribbons, sticks, spheres,
ChimeraX lighting with silhouettes, hover/ctrl-click picking and image
export. Next is M2: DSSP secondary structure (design models without
HELIX/SHEET records currently show as plain tubes), multi-model files,
fetching by PDB ID. Renderer benchmark:
`cargo run --release -p flexview --example bench`.
