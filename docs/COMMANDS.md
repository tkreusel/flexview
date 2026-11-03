# Commands

Syntax follows ChimeraX. Commands can be chained with `;`. Keywords are
case-insensitive and written in camelCase as in ChimeraX. `[spec]` is an
atom specifier; leaving it out means everything. Differences from ChimeraX
are marked **Δ**.

## Atom specifiers

| Form | Meaning |
|---|---|
| `#1`, `#1-5,8` | models |
| `/A`, `/A,B` | chain IDs (case-sensitive) |
| `:10`, `:10-50`, `:-3-5`, `:ALA,GLY`, `:HI?` | residue numbers / names (names case-insensitive, `*` `?` wildcards) |
| `@CA`, `@CA,CB`, `@C*` | atom names (case-insensitive, wildcards) |
| `#1/A:10-20@CA` | combined, order `# / : @` |
| `protein nucleic ligand solvent ions backbone sidechain helix strand coil sel all` | keywords |
| `~x`, `x & y`, `x \| y`, `x y`, `( )` | not, and, or, union (precedence: `~`, juxtaposition, `&`, `\|`) |

**Δ not yet:** hierarchical model IDs (`#1.2`), element symbols, attribute
tests (`::name`, `@@bfactor>50`), zones (`@<5`), `#1:10` residue insertion codes.

## Files

- `open path|glob ...`: opens `.pdb .ent .cif .mmcif`, runs `.cxc` scripts.
  Several files are parsed in parallel. Globs are relative to the working
  directory. **Δ** Glob matches are sorted naturally (`d_2` before `d_10`).
  The view is fitted when the first models are opened. With more than 10
  files, one summary line is logged.
- `close [spec]`: closes models containing any specified atom (all with no spec).
- `save file.png [width w] [height h] [supersample 3]`: render an image of
  the current view offscreen. A missing width or height keeps the window's
  aspect ratio; with neither, the window size is used (1200×900 in
  `--nogui`, which renders with its own headless GPU device). Supersampling
  renders n× larger and averages, as in ChimeraX.
- `save file.svg [width w] [height h] [style banded|flat|raster] [bands 3]
  [traceScale 3] [supersample 3]`: **Δ** vector graphics (ChimeraX can only
  save raster images). Shapes are traced from a `traceScale`× render, so
  they are exact to a fraction of a pixel and editable in Illustrator /
  Inkscape: groups per model (`model-1`), chain (`m1-A`) and residue
  (`m1-A-23`), silhouettes as strokes in a separate `outlines` group (on
  when `graphics silhouettes` is on). `banded` (default): `bands` flat shade
  levels from the current lighting, ambient occlusion included; `flat`: one
  display color per residue / atom; `raster`: an embedded image of the
  render (`supersample`) under vector outlines. Depth cue and specular
  highlights are not exported. Large images are traced at a lower scale to
  bound memory (logged). The log line gives size, path count and time.
- `cd [dir]`: change or print the working directory.

## Superposition and layout

- `matchmaker spec to spec [cutoffDistance d|none] [gapOpen 12] [gapExtend 1]`
  (alias `mm`): every model in the first spec is superposed on the single
  reference model. Chains are paired best-best by Needleman–Wunsch/BLOSUM-62
  score on principal atoms (CA). Pruning keeps pairs within 2 Å. Chain and
  residue restrictions in the specs limit which residues are used
  (`mm #2-50/B to #1/A`, `mm #2:1-80 to #1`). **Δ** No secondary-structure
  term yet (ChimeraX uses 30%). Logs a summary with mean/max RMSD for more
  than 2 models.
- `tile [spec] [columns n] [spacingFactor 1.3] [independentRotation true]`:
  the first model stays fixed and the others go on a grid in the screen
  plane, as in ChimeraX. Dragging then rotates each model about its own
  center.
- `view [spec]`: fit the view to the spec (or all shown models).
- `turn [x|y|z|ax,ay,az] [angle]`: rotate the view about a screen axis
  (x right, y up, z toward you), degrees, default `y 90` as in ChimeraX.
  **Δ** no `frames`/`models`/`center` options yet.

## Coloring

- `color [spec] colorname [atoms|cartoons]` (also `target ac`): CSS names or `#rrggbb`.
- `color bfactor [spec] [palette p] [range lo,hi|full] [atoms|cartoons]`:
  default palette `bluered` over the full range of the specified atoms.
  Cartoons use each residue's average B-factor. Palettes: `alphafold`
  (pLDDT 0–100), `esmfold` (0–1), `pae`, `rainbow`, `bluered`, `redblue`,
  `gray`, `cyanmaroon`, or custom `0,red:50,white:100,blue` / `red:white:blue`.
- `color bychain [spec]`: same chain ID gives the same color in every model.
- `color byelement [spec]`, `color byhetero [spec]`: element colors (all atoms / non-carbon).
- `rainbow [spec] [palette p]`: each chain blue (N) → red (C).

## Display

- `show [spec] [atoms|cartoons|models]`, `hide [spec] [atoms|cartoons|models]`
- `cartoon [spec]`, `cartoon hide [spec]`, `~cartoon [spec]`
- `style [spec] stick|ball|sphere`

Defaults on open (ChimeraX-like): polymer cartoons, ligands as sticks, ions
as balls, waters and nonpolar H hidden. Each model gets the next model color;
structures with several polymer chains are colored by chain.

## Look of the view

- `set bgColor color`: background color (also the depth-cue fade color).
- `graphics silhouettes [true|false] [width 1] [color black] [depthJump 0.03]`:
  dark outlines where depth jumps by more than `depthJump` of the scene
  depth. Without arguments, logs the current settings. **Δ** On by default
  (ChimeraX starts with them off).
- `lighting [default|simple|soft|flat|full|gentle] [intensity x]
  [fillIntensity x] [ambientIntensity x] [multiShadow n] [depthCue true|false]`:
  lights fixed to the camera (key, fill, ambient) plus ambient occlusion.
  Without arguments, logs the settings. Presets:
  `default` key 0.7, fill 0.3, ambient 0.95 with occlusion;
  `simple` key 1, fill 0.5, ambient 0.4, no occlusion (ChimeraX's default look);
  `soft` (= `gentle`) ambient 1.5 with occlusion only;
  `flat` ambient only. **Δ** flexview's default includes ambient occlusion
  (ChimeraX: none until `lighting soft/full`); occlusion is screen-space
  (12 Å radius) rather than ChimeraX's multishadow, so `multiShadow n` only
  turns it on (n > 0) or off (0); `full` = `default` (no cast shadows yet).
  Presets keep the depth-cue setting.
- `material [default|dull|shiny] [specular x] [exponent x]`: highlights from
  the key light. **Δ** `default` is nearly matte (specular 0.06, exponent
  20; ChimeraX 0.3 and 30); `dull` 0, `shiny` 1.

## Mouse

Left-drag rotates (each model about its own center after `tile`), right- or
middle-drag moves, scroll zooms. Hovering shows `#1/A LYS 23 CA` (atom) or
`#1/A LYS 23` (ribbon residue) with the B-factor/pLDDT. Ctrl-click selects
the atom or residue (runs `select …`), Ctrl-Shift-click adds to the
selection (**Δ** ChimeraX toggles), Ctrl-click on empty space clears it.
Selected items get a green outline.

## Selection and misc

- `select [spec]`, `select add|subtract spec`, `select clear`, `~select [spec]`
- `log clear`, `help [command]`, `exit`
