# Commands

Syntax follows ChimeraX. Commands can be chained with `;`. Keywords are
case-insensitive and written in camelCase as in ChimeraX. `[spec]` is an
atom specifier; leaving it out means everything. Differences from ChimeraX
are marked **Δ**. Any command can be abbreviated to an unambiguous prefix of its
name or alias (`ope`, `sele`, `hi`, `col`, `surf`, `lab`); an ambiguous one (`c`,
`s`) is refused with the candidates listed, and your own `alias` names win over
abbreviations. Short forms set by name: `sel`, `unsel`, `mm`, `hb` (`~hb`), `nuc`.

## Atom specifiers

| Form | Meaning |
|---|---|
| `#1`, `#1-5,8` | models (`#1` includes its submodels) |
| `#1.2`, `#1.1-5,8`, `#1,2.3` | submodels (models of multi-model files) |
| `/A`, `/A,B` | chain IDs (case-sensitive) |
| `:10`, `:10-50`, `:-3-5`, `:52A`, `:52A-60`, `:ALA,GLY`, `:HI?` | residue numbers (with insertion codes) / names (names case-insensitive, `*` `?` wildcards) |
| `@CA`, `@CA,CB`, `@C*` | atom names (case-insensitive, wildcards) |
| `#1/A:10-20@CA` | combined, order `# / : @` |
| `protein nucleic ligand solvent ions backbone sidechain sideonly helix strand coil sel all` | keywords. `bb`/`mainchain`/`mc` = backbone, `sc` = sidechain. As in ChimeraX `sidechain` includes the anchoring CA (Pro: also N); `sideonly` does not |
| `H`, `C`, `Fe`, `Zn` | element symbols (case-sensitive: `C` carbon, `Ca` calcium) |
| `@@bfactor>50`, `@@element=O`, `@@name=C*`, `@@occupancy<1` | atom attribute tests |
| `::name=ALA`, `::number<=20`, `::ss_type=1` (0 coil, 1 helix, 2 strand), `::ss_id=3`, `::kdHydrophobicity>1` | residue attribute tests |
| `::conservation>0.5`, `::contact_frequency`, `::^score` | loaded residue attributes (`defattr`, `contacts … frequency true`): a value, has a value, has none |
| `##iptm>0.8`, `##name=design_*`, `##plddt>80`, `#1-50##iptm>0.8/A` | model attributes: scores (`scores`, `defattr`), name, built-ins (`plddt`, `rmsd`, `residues`, `atoms`) |
| `::score>0.5,number<100`, `@@bfactor>40,bfactor<60` | several tests of one level: all must hold |
| `#1/A@@bfactor>70` | hierarchy combined with an attribute test |
| `:LIG @<5`, `:LIG :<5`, `#2 #<10` | zones: atoms / whole residues / whole models within 5 Å of the atoms before the operator, in any model (`@>5` … beyond) |
| `~x`, `x & y`, `x \| y`, `x y`, `( )` | not, and, or, union (precedence: `~`, juxtaposition, `&`, `\|`) |

Attribute tests compare with `= == != < <= > >=`; names (`element`, `name`)
allow `= !=` with `*`/`?` wildcards, case-insensitive. `hide H` hides
hydrogens. A residue number alone (`:10`) is that residue without an
insertion code; ranges order insertion codes after the plain number
(`:10-12` includes 10A and 11B, not 12A), as ChimeraX. A bare attribute
name is true where it has a value, `^name` where it has none; tests of
attributes a residue or model does not have are false.

Zones (ChimeraX): the operator applies to everything before it in the
sequence (`#1/B :<5` = residues within 5 Å of chain B), includes the
reference atoms themselves for `<`, and looks across models, so
`#2 & (#1 :<4)` is the part of #2 near #1. Write the distance attached
(`:<5`, not `:< 5`).

**Δ** atom-level attribute tests are limited to `element`, `name`,
`bfactor`, `occupancy` (no loaded atom attributes); attribute values are
numbers (names for `name`/`element`); no `//` chain attributes.

## Files

- `open path|glob ...`: opens `.pdb .ent .cif .mmcif` (also gzipped, `.gz`),
  runs `.cxc` scripts. PDB hybrid-36 residue numbers and atom serials and
  CONECT bonds are read. Files with several models (PDB `MODEL`, mmCIF
  `pdbx_PDB_model_num`: NMR ensembles, trajectories) open as submodels
  `#n.1`, `#n.2`, … in one color; the model panel groups them.
  Several files are parsed in parallel. Globs are relative to the working
  directory. **Δ** Glob matches are sorted naturally (`d_2` before `d_10`).
  The view is fitted when the first models are opened. With more than 10
  files, one summary line is logged.
- `open design.npz` (**Δ** flexview): flexcraft `DesignData` saved with
  `np.savez_compressed(path, **data)`. Needs `atom_positions` (atom14, or
  atom37); uses `aa` (or the argmax of `aa_profile`; 20 = UNK, drawn with
  backbone and CB), `atom_mask`, `mask` (masked residues are padding and
  skipped), `residue_index`, `chain_index`, `batch_index`, `tie_index` and
  `plddt` when present. Chains are A, B, … by `chain_index` and residues
  numbered by `residue_index`, exactly as flexcraft's `save_pdb` writes
  them, so the npz and the PDB of a design line up. `plddt` becomes the
  B-factor as stored (flexcraft predictions use 0–1: `color bfactor palette
  esmfold`). Several designs in one file open as submodels `#n.1`, `#n.2`,
  …: either a leading design axis (`atom_positions` B × N × 14 × 3), or
  designs stacked along the residue axis as in the Bindome set, split
  where `batch_index` changes, where `chain_index` goes back down (chain 0
  after chain 1), or where `tie_index`/`residue_index` restart within a
  chain (a `tie_homomer` homo-oligomer stays one design). Secondary
  structure is computed (DSSP). An `.npz` without `atom_positions` is
  refused with the arrays it does contain; `watch` and `ls` skip `.npz`
  unless a pattern names them, since pipelines write many profile npz.
- `open 1abc`, `open pdb:1abc`, `open alphafold:P69905` (also `afdb:`):
  fetch from RCSB (gzipped mmCIF) or AlphaFold DB (current model version,
  found through its API) and open; several IDs download in parallel. A bare
  4-character ID is used only when no file of that name exists. Downloads
  are cached in `~/.flexview/cache` (or `$FLEXVIEW_CACHE`) and reused
  offline. Models are named by ID (`1abc`, `AlphaFold P69905`). **Δ**
  ChimeraX caches in `~/Downloads/ChimeraX`; no other databases yet.
- `close [spec]`: closes models containing any specified atom (all with no spec).
- `set imageDir path` (**Δ** flexview): relative image paths in `save`
  (`.png`, `.svg`) are relative to this folder instead of the working
  directory: with `set imageDir C:\pictures`, `save project1/image1.png`
  writes `C:\pictures\project1\image1.png` (missing folders are created).
  Kept across runs in `~/.flexview/settings.json`; `set imageDir none`
  turns it off. Absolute paths, sessions and maps are unaffected. Saving
  logs the full path; File ▸ Export image starts in this folder and can change it.
- `save file.png [width w] [height h] [supersample 3]`: render an image of
  the current view offscreen. A missing width or height keeps the window's
  aspect ratio; with neither, the window size is used (1200×900 in
  `--nogui`, which renders with its own headless GPU device). Supersampling
  renders n× larger and averages, as in ChimeraX.
- `save file.svg [width w] [height h] [style banded|flat|raster] [bands 3]
  [traceScale 3] [supersample 3] [transparentBackground true]`: **Δ** vector graphics (ChimeraX can only
  save raster images). Shapes are traced from a `traceScale`× render, so
  they are exact to a fraction of a pixel and editable in Illustrator /
  Inkscape: groups per model (`model-1`), chain (`m1-A`) and residue
  (`m1-A-23`), silhouettes as strokes in a separate `outlines` group (on
  when `graphics silhouettes` is on). `banded` (default): `bands` flat shade
  levels from the current lighting, ambient occlusion included; `flat`: one
  display color per residue / atom; `raster`: an embedded image of the
  render (`supersample`) under vector outlines. Depth cue is exported as a
  fade of each region toward the background by its mean depth; specular
  highlights are not. Map and molecular surfaces export in their own groups
  (`m3-map`, `m2-surface`); transparent surfaces become a layer with
  `fill-opacity` (`transparent-surfaces`); mesh-style maps are not
  exported (logged). Labels are editable `<text>` (`labels` group, Ubuntu
  font as in the viewer, with a halo). By default there is no background rectangle,
  so the figure sits on whatever page it is placed on (**Δ** ChimeraX's
  images default to opaque); `transparentBackground false` adds one in the
  background color. `raster` is always opaque. Large images are traced in tiles at full
  `traceScale` (memory stays bounded; tiles share band thresholds, colors
  and depth fades, so there are no seams). The log line gives size, path count and time.
- `save file.fvs` / `open file.fvs`: **Δ** flexview session (ChimeraX
  `.cxs` is not readable). Saves the model list (source file and model
  number within it), ids, names, positions, shown state, colors, display
  styles, cartoon visibility, secondary structure, labels, last RMSD, the
  camera, graphics/lighting/material settings and aliases. Coordinates are
  not stored: opening re-reads the files (in parallel), so a session is a
  few kB even for 100 designs. Opening replaces all models. Paths are
  absolute, plus relative to the session file for files below its folder,
  so a project folder can be moved as a whole. Models not opened from a
  file are skipped (logged); a file whose atom count changed opens with
  default display (logged).
- `cd [dir]`: change or print the working directory. `..` and `.` are
  resolved (`cd ..` goes to the parent).
- `pwd` (ChimeraX): print the working directory.
- `ls [folder|pattern]`: **Δ** (not in ChimeraX) list a folder (default:
  the working directory) or the files matching a pattern (`ls runs/*.pdb`):
  folders first with `/`, then files in natural order, after a count line
  (`3 folders, 120 files (98 structures)`). Long listings stop after 200
  names.

## Superposition and layout

- `matchmaker spec to spec [cutoffDistance d|none] [ssFraction 0.3|false]
  [gapOpenHelix 18] [gapOpenStrand 18] [gapOpenOther 6] [gapOpen 12]
  [gapExtend 1]` (alias `mm`): every model in the first spec is superposed
  on the single reference model. Chains are paired best-best by
  Needleman–Wunsch score on principal atoms (CA): 70% BLOSUM-62 and 30%
  secondary-structure match (ChimeraX's matrix: same SS +6, coil–coil +4,
  helix–strand −9, other −6); gap opening costs 18 inside helices and
  strands and 6 elsewhere. `ssFraction false` aligns by sequence only with
  `gapOpen`. Pruning keeps pairs within 2 Å. Chain and residue
  restrictions in the specs limit which residues are used
  (`mm #2-50/B to #1/A`, `mm #2:1-80 to #1`). Logs a summary with mean/max
  RMSD for more than 2 models.
- `align matchAtoms toAtoms refAtoms [cutoffDistance d|none]`: pair the
  atoms of both specs in order (models by number, then atom order; counts
  must match) and move the models of the first spec rigidly onto the
  second. Logs "RMSD between N atom pairs is X angstroms"; with
  `cutoffDistance`, pairs farther than d are pruned iteratively as in
  matchmaker. `to` is accepted for `toAtoms`. **Δ** no `move`/`each`/
  `matchAtomNames` options.
- `tile [spec] [columns n] [spacingFactor 1.3] [independentRotation true]`:
  the first model stays fixed and the others go on a grid in the screen
  plane, as in ChimeraX. Dragging then rotates each model about its own
  center. **Δ** A map tiles together with the structure whose center lies
  inside it (one tile, rotating about the structure's center), so density
  stays on its model; ChimeraX tiles the map separately.
- `tile off [spec]`, `~tile [spec]` (ChimeraX): put tiled models back; also
  the toolbar's **Untile** button (the Tile button while tiled). **Δ**
  flexview restores the exact positions from before `tile`, so
  superpositions survive; ChimeraX moves every model onto the first one.
- `view [spec]`: fit the view to the spec (or all shown models).
- `view orient` (ChimeraX): look down the scene z axis (x right, y up)
  and fit everything shown: undoes rotating and spinning the view. The
  toolbar's **Reset**, View ▸ Reset orientation and the 3D view's
  right-click menu run `stop; view orient`. Models rotated individually
  after `tile` keep their rotations.
- `turn [x|y|z|ax,ay,az] [angle] [frames] [models spec] [center x,y,z|spec]`:
  rotate by `angle` degrees per frame about a screen axis (x right, y up,
  z toward you), default `y 90` in one frame, as in ChimeraX. With
  `models` the models turn instead of the view; `center` is the rotation
  point (default: the center of rotation).
- `roll [axis] [angle] [frames] [models spec] [center …]`: like `turn`
  with 1.5° per frame, until `stop` unless frames are given.
- `move x|y|z|ax,ay,az distance [frames] [models spec]`: shift by
  `distance` Å per frame along a screen axis (`move x 10` moves the scene
  right).
- `stop`: end turn/move/roll motions.
- `morph spec [frames 20] [method corkscrew|linear] [play true]
  [pauseFrames 2]` (ChimeraX): frames
  between the specified structures in order, over the atoms they all have
  (same chain, residue number, insertion code and atom name), as
  submodels `#n.1`, `#n.2`, … with the first model's display; the inputs
  are hidden and the frames play as a model series (the series bar
  scrubs them, Esc leaves). `corkscrew` (default, ChimeraX): each chain's
  core (atoms within 2 Å after superposition) moves rigidly along a screw
  path, rotation about its center plus a shift, and the remaining changes
  are interpolated in the chain's moving frame, so rotating parts keep
  their shape; `linear`: straight lines between positions. **Δ** chains
  are the rigid units (ChimeraX finds rigid segments within chains); no
  `cores` or other options; frames are separate models.
- `wait [frames]`: advance running motions by `frames` right away (no
  number: until all motions with a frame count are done), so scripts and
  `--nogui` can `turn y 1 90; wait; save a.png`. **Δ** ChimeraX `wait`
  draws the frames; flexview jumps to the result.

## Secondary structure

Files with HELIX/SHEET records (PDB) or `struct_conf`/`struct_sheet_range`
(mmCIF) use those; each record is its own helix or strand, so strands that
touch end to end keep separate arrows. Files without them (typical design
models) get DSSP on open, as in ChimeraX.

- `dssp [spec] [energyCutoff -0.5] [minHelixLen 3] [minStrandLen 3]
  [report true|false]`: recompute secondary structure (Kabsch & Sander,
  ChimeraX's choices: α and 3₁₀ helices count as helix, π helices are
  ignored, β-bulges join strands). Replaces file records. `report` logs the
  number of helices and strands per model. About 1 ms per 1000 residues.

## Coloring

- `color [spec] colorname [atoms|cartoons]` (also `target ac`): any CSS color name
  (`aquamarine`, `rebecca purple`; case and spaces ignored) or `#rrggbb`.
  A hex color that ends the spec is the color, not a model: `color sel #808080`
  (**Δ** needed because `#808080` is also a valid model spec).
- `color bfactor [spec] [palette p] [range lo,hi|full] [atoms|cartoons]`:
  default palette `bluered` over the full range of the specified atoms.
  Cartoons use each residue's average B-factor. Palettes: `alphafold`
  (pLDDT 0–100), `esmfold` (0–1), `pae`, `rainbow`, `bluered`, `redblue`,
  `gray`, `cyanmaroon`, or custom `0,red:50,white:100,blue` / `red:white:blue`.
- `color bychain [spec]`: same chain ID gives the same color in every model.
- `color byelement [spec]`, `color byhetero [spec]`: element colors (all atoms / non-carbon).
- `rainbow [spec] [palette p]`: each chain blue (N) → red (C).
- `color byhydrophobicity [spec] [palette lipophilicity] [range -4.5,4.5]
  [atoms|cartoons]` (also `byhydro`): amino acids by Kyte–Doolittle
  hydropathy, dark cyan (hydrophilic) → white → goldenrod (hydrophobic);
  other residues keep their color. Surfaces follow. **Δ** ChimeraX writes
  this `color byattribute kdHydrophobicity palette lipophilicity`.

## Display

- `show [spec] [atoms|cartoons|surfaces|models]`, `hide [spec] [atoms|cartoons|surfaces|models]`
  (ChimeraX). Also accepted: `atom`/`a`, `cartoon`/`ribbons`/`ribbon`/`c`/`r`,
  `surface`/`s`, `model`/`m`. **Δ** `show x sticks|spheres|balls` is a
  shorthand for `show x atoms; style x stick|sphere|ball`; `hide x sticks`
  hides the atoms; `show x surfaces` runs `surface x`. Atoms under a shown
  cartoon: the protein backbone (N, CA, C, O) of a residue whose cartoon is
  shown is not drawn (as in ChimeraX), but its bond to a shown side-chain
  atom is, so side chains reach into the ribbon.
- `cartoon [spec]`, `cartoon hide [spec]`, `~cartoon [spec]`
- `cartoon style [spec] [width w] [thickness t] [xsection oval|rectangle|barbell]
  [arrows true|false] [arrowsHelix true|false] [arrowScale s]
  [modeHelix default|tube] [radius r|auto]` (ChimeraX): cartoon shape per
  structure. Options apply to the kinds of secondary structure the
  specified residues include (`cartoon style #1 & helix xsection barbell`
  changes only helices; no spec means all). Width and thickness are full
  sizes in Å; coil backbones take only `thickness` (tube
  diameter) and `oval`/`rectangle`; nucleic backbones take `width`, `thickness`
  and `oval`/`rectangle` (default a flat 1.8 × 0.5 band). `arrows` puts arrowheads on strands
  (default on), `arrowsHelix` on helices; `arrowScale` is the arrow base
  relative to the width. `modeHelix tube` draws helices of 4+ residues as
  round tubes along the helix axis with the alpha carbons on the surface
  (`radius` overrides). No options: log the current style. Kept in
  sessions. Defaults: helix 2 × 0.4 oval, strand 2 × 0.5 rectangle with
  arrows (scale 1.7), coil 0.5. **Δ** strands, coil and arrows a little
  thicker/smaller than ChimeraX (0.4, 0.4, 2.0); no `sides`/`divisions`
  (detail follows zoom automatically), `ssEnds`, `modeStrand`, `barScale`
  or `worm`; tube helices are straight-ish tubes along the local axis
  (ChimeraX "tube" fits an arc).
- `nucleotides [spec] [ladder|off]` (`nuc`; ChimeraX, reduced): bases of nucleic
  acid residues with a cartoon as a ladder, on by default. A base pair (two or
  more heavy-atom contacts <= 3.5 Å, C1' atoms 8-12 Å apart, one partner each)
  is one rung between the ribbons in two halves colored by base (A red,
  C yellow, G green, T blue, U cyan; the purine half is a little longer);
  an unpaired base is a stub from the ribbon to N1 (purine) or N3 (pyrimidine)
  with a round end. A residue whose base atoms are shown has no ladder.
  **Δ** only `ladder` and `off`: no `tube/slab`, `fill`, `atoms` or
  `dimensions`; pairs come from geometry, not from `hbonds`. Kept in sessions.
- `style [spec] stick|ball|sphere` (also `sticks`, `balls`, `ball+stick`, `spheres`, `spacefilling`)

Defaults on open (ChimeraX-like): polymer cartoons, ligands as ball-and-stick
with their own light-green carbons (when the structure has a polymer; a lone
small molecule keeps the model color), ions as balls, waters and nonpolar H
hidden. Nucleic acids are a flat band (1.8 × 0.5 Å) with the bases as a ladder.
Each model gets the next model color; structures with several polymer chains
are colored by chain.

## Look of the view

- `set bgColor color`: background color (also the depth-cue fade color). **Δ** flexview starts with a white background (ChimeraX: black).
- `graphics silhouettes [true|false] [width 1] [color black] [depthJump 0.03]`:
  dark outlines where depth jumps by more than `depthJump` of the scene
  depth. Without arguments, logs the current settings. **Δ** On by default
  (ChimeraX starts with them off).
- `lighting [default|full|simple|soft|flat|gentle|toon] [intensity x]
  [fillIntensity x] [ambientIntensity x] [multiShadow n] [shadows true|false]
  [depthCue true|false] [bands n]`:
  lights fixed to the camera (key, fill, ambient) plus ambient occlusion.
  Without arguments, logs the settings. Presets:
  `default` key 0.7, fill 0.3, ambient 0.95 with occlusion;
  `full` key 1, fill 0.2, ambient 0.6, occlusion and cast shadows from the
  key light (2048² shadow map, filtered);
  `simple` key 1, fill 0.5, ambient 0.4, no occlusion (ChimeraX's default look);
  `soft` (= `gentle`) ambient 1.5 with occlusion only;
  `flat` ambient only;
  `toon` (**Δ**): the default lights in 3 flat bands without highlights,
  ambient occlusion in steps too: a preview of `save x.svg` (banded).
  `bands n` (2–8, 0 = smooth) sets the number of bands for any preset.
  **Δ** flexview's default includes ambient occlusion
  (ChimeraX: none until `lighting soft/full`); occlusion is screen-space
  (12 Å radius) rather than ChimeraX's multishadow, so `multiShadow n` only
  turns it on (n > 0) or off (0). `shadows true` adds cast shadows to any
  preset (one extra depth pass, costs frame time).
  Presets keep the depth-cue setting.
- `material [default|dull|shiny] [specular x] [exponent x]`: highlights from
  the key light. **Δ** `default` is nearly matte (specular 0.06, exponent
  20; ChimeraX 0.3 and 30); `dull` 0, `shiny` 1.

- `graphics quality [antialias 1|4] [renderScale 0.25–1] [ribbonDivisions n|auto]`:
  speed/quality. `antialias 1` turns off 4× MSAA; `renderScale 0.5`
  renders at half resolution and upscales (4K screens on integrated GPUs);
  `ribbonDivisions n` fixes the spline segments per residue (ChimeraX
  `graphics quality ribbonDivisions`), `auto` (default) adapts each
  model's detail to its size on screen. Without options, logs the settings.

## Mouse

Left-drag rotates (starting within 10% of the window edge, or with Ctrl held, it rolls about the screen normal as in ChimeraX) (each model about its own center after `tile`), right- or
middle-drag moves, scroll zooms. Hovering shows `#1/A LYS 23 CA` (atom) or
`#1/A LYS 23` (ribbon residue) with the B-factor/pLDDT. Ctrl-click selects
the atom or residue (runs `select …`) and makes it the anchor; Ctrl-Shift-click
selects every residue from the anchor to the clicked one (same model and chain,
else it just selects the clicked residue and starts a new anchor); Ctrl-Alt-click
adds to the selection (**Δ** ChimeraX toggles). Ctrl-click on empty space clears it, and so
does a plain click on empty space (not a drag) while something is selected.
Right-click (without dragging) opens a menu for the residue or atom under
the pointer (select residue/chain/model, side chain, residues within 5 Å,
label, color), the selection, and the view.
Selected items get a green outline.

## Labels

- `label [spec] [atoms|residues] [text t] [color c|auto] [size px]`:
  label residues (default, text `ALA 23`) or atoms (atom name), or with a
  given text. Labels face the viewer, sit just above and right of the atom
  or the residue's CA, and are drawn on top of everything (ChimeraX
  `onTop`) with a contrasting halo; `auto` color is black or white against
  the background. Size in pixels at 100% UI scale (default 18). Labelling
  again replaces a label. Labels of hidden atoms/residues are not drawn.
  Labels appear in saved images.
- `label delete [spec] [atoms|residues]`, `~label [spec] [atoms|residues]`:
  remove labels (both kinds unless one is named).

**Δ** no attribute substitution in `text`, no `offset`/`bgColor`/`height`
options, no 2D labels.

## Attributes, scores and the color key

Residues carry named numeric attributes (built in: `bfactor` (residue
mean), `occupancy`, `number`, `ss_type`, `ss_id`, `kdHydrophobicity`;
loaded: anything) and models carry scores (loaded: `iptm`, `total_score`,
…; built in: `plddt`, `rmsd`, `residues`, `atoms`). They can be colored
by, tested in specs (`::name>x`, `##name>x`), shown as model-table
columns, and are kept in sessions.

- `defattr file [spec] [attrName name] [columns a,b]` (ChimeraX, extended):
  assign to the specified structures (all without a spec). By file type:
  - `.defattr` (ChimeraX): `attribute: name`, `recipient: residues|atoms|
    structures`, then `<tab>spec<tab>value` lines; specs resolve within
    the specified models. **Δ** numeric values only; atom recipients set
    the residue's value.
  - `.csv` `.tsv` `.txt` (header row) and Rosetta `.sc` (`SCORE:` lines):
    every numeric column becomes an attribute (`columns` picks some,
    `attrName` renames a single one). With a residue column (`residue`,
    `resnum`, `resi`, `position`, … with insertion codes like `52A`) and
    optionally `chain`: residue attributes, per model when a model column
    names it, else for all specified models. With only a model column
    (`name`, `description`, `model`, `file`, `design`, `tag`, …): model
    scores, one row per model. Rows match models by name or file name
    without folders and extensions, case-insensitive, also with a Rosetta
    `_0001` suffix. The log reports rows that matched no open model.
  - `.npz`: 1-D arrays with one value per polymer residue become residue
    attributes (DesignData structure arrays are skipped, `plddt` kept); a
    2-D array with one row per specified model assigns row i to model i;
    scalars become scores.
  - `.json`: top-level numbers and booleans become scores.
- `open file.csv|.tsv|.sc|.defattr` (also drag and drop): `defattr` on all
  open structures. **Δ**
- `scores [spec] [file path] [columns a,b]` **Δ**: without `file`, read the
  confidence files predictors write next to each model, in parallel:
  AlphaFold Server `fold_x_summary_confidences_0.json` (for
  `fold_x_model_0.cif`), AlphaFold 3 `x_summary_confidences.json`, Boltz
  `confidence_x_model_0.json`, ColabFold `…_scores_rank_001_….json`
  (`iptm`, `ptm`, `ranking_score`, `max_pae`, `confidence_score`, …). With
  `file`, as `defattr`.
- `color byattribute name [spec] [palette p] [range lo,hi|full]
  [noValueColor c] [atoms|cartoons] [key true]` (ChimeraX): residue
  attribute (atoms take their residue's value; `bfactor` and `occupancy`
  are per atom), else model attribute (whole models, e.g. a grid of
  designs by `iptm`). `r:name` / `m:name` / `a:name` pick the level.
  Default palette `bluered` over the range of the specified values;
  residues without a value keep their color unless `noValueColor`. Logs
  `1386 atoms, 401 residues, residue conservation range 0.200 to 0.900`.
  `color bfactor` is `color byattribute bfactor`.
- `key [true|false] [title text] [position bottomRight|bottomLeft|topRight|
  topLeft]`, `~key`: the color key of the last palette coloring (`color
  bfactor`, `byattribute`, `byhydrophobicity`; the `key true` option shows
  it too): a gradient bar with the range and midpoint and a title (the
  attribute; `pLDDT` for the AlphaFold palette). Drawn in the window and
  in saved PNG and SVG images (SVG: `<g id="color-key">` with a
  `linearGradient` and `<text>`). **Δ** ChimeraX's `key` is an
  interactive tool with more options.
- In the GUI: Display ▸ Color by attribute (attribute list from the open
  models, palette, range, key), File ▸ Load attributes or scores / Read
  confidence scores, the model table's **Columns ▾** (score columns,
  sortable; higher-is-better scores sort descending first).

## Reviewing many models

- `watch folder [pattern glob] [alignTo spec] [existing false]
  [interval 1]`: **Δ** (flexview only) open structure files as they appear
  in a folder, e.g. while a design pipeline writes them. The folder is
  listed every `interval` seconds; a file opens once its size and time are
  unchanged between two listings, so it is not read half-written (new
  files appear 1–2 intervals after they are finished). `pattern` matches
  file names (`design_*.pdb`; default: all structure formats).
  `alignTo #1` superposes each new model onto #1 (matchmaker). Files
  already there are skipped unless `existing true`. Only the GUI polls;
  `--nogui` ignores watches. `watch` lists watched folders,
  `watch stop [folder]` stops one or all.

- `mseries spec [step 1] [pauseFrames 10] [loop 1]` (ChimeraX): play through
  the models, showing one at a time. `mseries next [spec]` /
  `mseries previous [spec]` (**Δ** flexview): show the model after/before
  the one shown, hiding the others in the spec (default all models); also
  PageDown/PageUp and the Prev/Next toolbar buttons. `mseries goto #12`
  (**Δ**) shows that model. Flipping or playing starts a *series*: the
  window shows a bar over the view (Prev, a slider to scrub through the
  models, Next, the model shown, Play/Pause, **Show all**); `mseries off`
  or `~mseries` (**Δ**), Esc, or Show all leave it and show the models
  that were shown before it started. **Δ** no `slider` option (the bar
  has one).
- `cluster [spec] [cutoff 2] [alignOn spec] [pairing auto|index|sequence]
  [color false]` **Δ**: group the specified structures by pairwise RMSD of
  their principal atoms (CA, C4') in the spec, computed in parallel.
  Residues are paired by position when all models have the same chain
  lengths (`index`), else by a sequence alignment of each pair of chains
  in order (`sequence`). With `alignOn`, each pair is superposed on those
  atoms and the spec's atoms are compared without refitting: binder poses
  on a shared target are `cluster /B alignOn /A`. Clusters are
  Taylor–Butina at `cutoff` Å: the model with the most neighbors starts a
  cluster with them, then the rest. Sets model scores `cluster` (1 =
  largest), `cluster_size`, `cluster_center` (1 for the representative)
  and `cluster_rmsd` (to it); `color true` colors each cluster. Logs
  `3 clusters of 50 models at 2 Å RMSD …: sizes 30, 15, 5` and the
  centers. `show ##cluster_center=1 models` shows one per cluster. The
  **Cluster RMSD** window (opens with `cluster`; View ▸ Cluster RMSD map,
  `ui tool show clusters`) shows the RMSD matrix in cluster order, dark
  (similar) to white (twice the cutoff), with lines between clusters;
  hover gives the pair and RMSD, a click shows the two models superposed
  (`matchmaker`; undoable), on the diagonal one model.
- `plot [models|residues] [x] [y]` **Δ**: the score plot window. Models:
  one point per structure with two model attributes (scores, `plddt`, `rmsd`, `residues`,
  `cluster`, …). Points are in the model color, hollow when the model is
  hidden, ringed when selected. Hover shows the model and values; click
  views it, double-click shows only it (in a model series: goes to it),
  Ctrl-click adds it to the selection, dragging a box selects the models
  in it (Shift adds). Buttons: Show only selected, Flip through selected,
  Show all, Color by the y attribute. Residues: one point per polymer
  residue of the shown structures (at most 60,000) with two residue
  attributes (`bfactor`, `kdHydrophobicity`, `number`, loaded ones such as
  `contact_frequency`), in the cartoon color; hover rings the residue in
  3D, click selects it, double-click views it, a box selects residues;
  View selected, Show side chains, Label. Also View ▸ Score plot, `ui tool
  show plot`.
- `info models [spec]`: one line per model: polymer length, mean pLDDT
  (B-factor of CA atoms) and the pruned RMSD of the last `matchmaker` or
  `align` that moved it, the scores, and the names of loaded residue
  attributes. **Δ** ChimeraX `info models` lists other fields.
- The model panel's **Table** view shows the same numbers as a sortable
  table (click a header; click a row to view the model, double-click to
  show only it). `ui models table|cards` switches from commands.
- `info sequence [spec]`: one-letter sequence of the specified polymer
  residues (all chains without a spec): plain letters for one stretch,
  FASTA (`>name #1/A:5-20`) for several chains or stretches.
- `ui viewer new|close|reopen|next|previous|split|unsplit|side|link on|off|goto N`:
  viewer tabs and the side-by-side split (below);
  these take effect when the command line has finished, so open files into
  a new viewer with a second command (`ui viewer new` then `open …`).
- `ui layout classic|default`: the window arrangement. `default` is the VS
  Code layout (title bar, activity bar, Explorer, viewer tabs, command line
  panel). `classic` is the earlier one, kept as a legacy mode: system window
  frame, a toolbar under the menus, the model list on the left, the
  inspector on the right, the log with the command line below and the
  sequence viewer above the view, one viewer without tabs (extra viewers
  stay open but their tab strip is not shown; `ui viewer next` still
  switches). View ▸ Classic layout (legacy) does the same. Kept in
  `~/.flexview/ui-dock.json`; takes effect at once.
- `ui tool show|hide models|log|sequence|plot|pae|volume|clusters|inspector|commands`:
  show or hide panels: `models` is the side bar view of the model list
  (the Explorer is the other view), `log` the bottom panel with the command
  line, `sequence` and `plot` tabs of that panel, `inspector` the right-hand
  panel (Display, Look, Arrange, Analyze), `commands` the searchable command
  reference window. `cd` also changes the project folder shown in the Explorer.

### Sequence viewer

**Δ** flexview's own design (not ChimeraX's viewer). `ui tool show
sequence` or View ▸ Sequence opens a tab of the bottom panel with
one row per polymer chain:

- Residues are letters on their cartoon color (so pLDDT and other
  colorings show), helices get a pink and strands a yellow stripe, selected
  residues an accent outline. The ruler numbers the row under the pointer.
- **Rows** menu: *Shown models* (default; flipping with PageDown leaves one
  row), *Selected models* or *All models*.
- Columns are residue numbers, so chains with different start numbers or
  missing residues line up. **Differences** dims residues equal to the
  first row and draws them as `·`: design mutations stand out.
- **Find motif**: highlights matches (`.` = any residue, e.g. `C..C`); Enter
  selects them.
- When the chains are wider than the panel, an **overview** strip shows
  the whole length with the visible window; click or drag to jump.
- Click a residue to select it, drag to select a block (across several
  rows), shift adds, double-click views it; click a row label to select the
  chain; click empty space to clear.
- Hovering a residue rings it in the 3D view; hovering in 3D outlines it
  here.
- **Ctrl+C** copies the selected residues (wherever they were selected) as
  in `info sequence`, unless a text field has focus or the pointer is over
  the log. **Copy** does the same, or copies all rows as FASTA when nothing
  is selected.

### Predicted aligned error (PAE)

- `alphafold pae [spec] [file path.json] [plot true|false]
  [colorDomains true|false] [minSize 10] [connectMaxPae 5] [cluster 0.5]`
  (ChimeraX): read PAE for the models and show the plot (default unless
  `colorDomains`). Formats: AlphaFold DB (all versions), ColabFold
  `*_scores_*.json`, AlphaFold 3 / AlphaFold Server (`*_full_data_*.json`,
  `*_confidences.json`; ligand atoms are rows of their own). The matrix
  size must match the model's polymer residues (plus ligand atoms).
  **Δ** Without `file`, flexview looks next to the model file:
  ColabFold `x_unrelaxed_rank_001_….pdb` → `x_scores_rank_001_….json`,
  AFDB `AF-…-model_v4.cif` → `AF-…-predicted_aligned_error_v4.json`,
  `fold_x_model_0.cif` → `fold_x_full_data_0.json`, `x_model.cif` →
  `x_confidences.json`, or `x.json`; models opened with
  `open alphafold:ID` download their PAE from AlphaFold DB (cached). So
  `alphafold pae #1-50 colorDomains true` works on a whole design folder
  (files read in parallel). **Δ** no `.npy`/`.pkl` files, `palette`,
  `range`, `dividerLines` options.
- Interface scores (**Δ**): loading PAE for a model with two or more
  chains also sets model scores: `ipae` (mean PAE between rows of
  different chains, both directions; RFdiffusion/ProteinMPNN pipelines
  call it `pae_interaction`), `ipae_min`, `ipsae` (Dunbrack 2025: for each
  row, a pTM-like mean `1/(1+(PAE/d0)²)` over the other chain's rows with
  PAE < 10 Å, d0 from their count; the best row of the best chain pair,
  0–1, higher is better) and `iplddt` (mean B-factor/pLDDT of the CA
  atoms of polymer residues within 8 Å of another chain). Logged per
  model; usable as `##ipsae>0.6`, table columns and in `plot`. ipTM itself
  needs the predictor's PAE logits and is read with `scores` instead.
- `colorDomains true`: cluster residues into domains as ChimeraX does
  (pairs with PAE below `connectMaxPae` Å are connected with weight 1/PAE,
  greedy modularity at resolution `cluster`; higher = more, smaller
  domains) and color domains of at least `minSize` residues. **Δ** fixed
  distinct colors instead of random ones, and other residues turn light
  gray instead of keeping their color.
- The plot window (also View ▸ PAE plot, `ui tool show pae`): 0 Å dark
  green to 30 Å white (ChimeraX colors), lines between chains, a menu of
  models with PAE, **Color domains** / **Color pLDDT** buttons. Hover shows
  `/A GLY 23 /A LYS 40 = 3.2` (column residue, row residue, PAE) and rings
  the column residue in 3D. Drag a box to select its residues: one range
  on the diagonal, both ranges off it (ChimeraX). PAE is kept in sessions
  (the JSON is re-read).

## Assemblies and symmetry

- `sym [spec]` (ChimeraX): list the biological assemblies in the files of
  the specified structures, e.g. `1  author_defined_assembly  2 copies of
  chains A,B`.
- `sym [spec] assembly id`: build that assembly as new models, one per
  copy (`#n` for one copy, `#n.1`, `#n.2`, … for more), placed by the
  file's operators relative to the original, with the original's colors
  and styles. The original is hidden. Logs "Made 60 copies for 1abc.cif
  assembly 1 as #2.1-60".
- `sym [spec] C<n>|D<n> [center x,y,z|spec] [axis x,y,z]`: copies by an
  explicit point group, about `center` (default 0,0,0; x,y,z in the
  structure's own coordinates, or the center of the atoms of a spec) and
  `axis` (default z; D<n> adds 2-folds perpendicular to it).
- `unitcell [spec] [cells nx,ny,nz]` (ChimeraX): copies filling the
  crystal unit cell (each copy's center in the cell holding the
  original's), optionally over several cells (at most 64).
- Assemblies come from mmCIF `pdbx_struct_assembly*` tables (chains by
  `label_asym_id`) and PDB `REMARK 350`; crystal operators from PDB
  `REMARK 290` / mmCIF `_space_group_symop`, else from the space group name
  and `_cell` for the 45 space groups most common for proteins (P 1, P 21,
  C 2, P 21 21 21, P 41 21 2, P 31 2 1, H 3, P 61 2 2, P 21 3, …).
  Copies are kept in sessions (file, chains, position).
  **Δ** copies are always real models (ChimeraX uses graphical clones for
  more than 12 copies and makes copies for fewer); PDB-format assemblies
  are supported (ChimeraX: mmCIF only); no `sym clear` (use `close`), no
  `newModel`/`surfaceOnly`/`contact`/`range`, tetrahedral/icosahedral or
  helical symmetry; `unitcell` has no `offset`, `origin` or `outline`.

## Measurements and contacts

Lines between atoms (pseudobonds) can join atoms in different models (a
binder and its target), follow the models when they move, are kept in
sessions, and export to SVG as dashed `<line>`s cut where geometry is in
front.

- `distance spec` (two atoms, ChimeraX): a gold dashed line labeled with
  the distance; logs `Distance between #1/A SER 10 CA and #1/A TRP 60 CA:
  10.721Å`. `~distance [spec]` (`distance delete`) removes all, or those
  touching `spec`.
- `angle spec` (three atoms, angle at the middle one) and `torsion spec`
  (four atoms): logged. Atoms count in the order written
  (`angle :10@N :10@CA :10@C`).
- `contacts [spec] [restrict any|cross|both|spec] [interModel true]
  [intraMol true] [intraRes false] [overlapCutoff -0.4] [hbondAllowance 0]
  [reveal false] [select false] [makePseudobonds true] [log false]
  [color forestgreen] [radius 0.075] [dashes 6] [name contacts]` (ChimeraX):
  atom pairs whose van der Waals radii overlap by at least the cutoff
  (overlap = r₁ + r₂ − d; N/O pairs get `hbondAllowance` subtracted);
  atoms 4 or fewer bonds apart are skipped. `restrict cross`: one atom in
  the spec, the other outside; `both`: both inside; a spec: the other atom
  there (`contacts #2/A restrict #2/B`). `reveal` shows the atoms involved
  (side chains or backbone), `select` selects them, `log` lists every pair.
  Logs `N contacts`.
- `clashes …`: the same with `overlapCutoff 0.6 hbondAllowance 0.4`,
  medium orchid lines.
- `hbonds [spec] [restrict …] [interModel true] [intraMol true] [intraRes
  false] [distSlop 0.4] [angleSlop 20] [reveal] [select] [makePseudobonds]
  [log] [color deepskyblue] [radius 0.075] [dashes 6] [name hbonds]`: logs
  `N hydrogen bonds found`. **Δ** simpler than ChimeraX's per-type
  criteria: N/O donors and acceptors by residue and atom name (ligand and
  nucleic N/O may do either), donor–acceptor ≤ 3.2 Å + `distSlop`, angle at
  the donor hydrogen ≥ 120° − `angleSlop` when hydrogens are present, else
  heavy-atom angles at donor and acceptor ≥ 90° − `angleSlop`.
- `frequency true` (**Δ**, `contacts`, `clashes`, `hbonds`): over many
  complexes (one per model, e.g. a target with different binders), the
  fraction of models in which each residue position (chain, number,
  insertion code) is in a found pair, as residue attribute
  `contact_frequency` (`clash_frequency`, `hbond_frequency`) on every
  specified model (0 if never). Pairs are counted within models only
  (`interModel false`) and no lines are drawn unless `makePseudobonds
  true`. Logs the most frequent positions; `color byattribute
  contact_frequency` shows them, `select ::contact_frequency>0.5` selects
  them. Example: `contacts /A restrict /B frequency true`.
- `~contacts`, `~clashes`, `~hbonds` `[name n]`: remove their lines.
- `measure sasa [spec] [probeRadius 1.4] [sum spec]` (ChimeraX): solvent
  accessible area (Shrake–Rupley, 256 points per atom, van der Waals radii
  + probe); `sum` also reports the part of it from a subset. Logs
  `Solvent accessible area for #1 & protein (1102 atoms) = 6871.8`.
- `measure buriedarea spec withAtoms2 spec [probeRadius 1.4]` (ChimeraX):
  area buried between two sets, (A + B − AB) / 2, e.g. a binder and its
  target in separate models.
- `interfaces [spec] [probeRadius 1.4] [areaCutoff 300]
  [interfaceResidueAreaCutoff 15] [select false]` (ChimeraX): buried areas
  between all chain pairs (also across models), largest first:
  `1 buried areas: #2/A #2/B 228`. `select true` selects the residues that
  bury at least the residue cutoff. Water is left out. **Δ** no contact
  graph window.

## Density maps and surfaces

- `open map.mrc` (also `.map .ccp4 .mrcs`, gzipped too), `open emdb:1080`
  (downloads `emd_1080.map.gz` from EBI, cached in `~/.flexview/cache/emdb`):
  maps open as models with ChimeraX's defaults: contour level enclosing
  1% of the voxels, step chosen so at most 16 M voxels are shown, the
  ChimeraX map color cycle, and its log line (`Opened emd_1080.map as #2,
  grid size 256,256,256, pixel 1.06, shown at level 0.0193, step 1,
  values float32`). Value types int8, int16, uint16, float16, float32;
  axis order and origin from the header. **Δ** non-orthogonal cells are
  shown as orthogonal (warned).
- Maps have no atoms; they are specified by model (`#2`, `all`, `~#1`,
  `sel`), not by atom-level specs, so `close #2`, `hide #2 models`,
  `view #2` and `color #2 red` work on them and `color protein red` does
  not touch them.
- `volume [spec] [level v | rmsLevel x | sdLevel x] [color c]
  [style surface|mesh] [step n] [transparency 0-1] [show|hide]`
  (ChimeraX): `rmsLevel` is x × RMS, `sdLevel` mean + x × SD. Without
  options it logs the map's info line. **Δ** one contour level per map;
  no image style, regions or planes.
- `measure mapstats [spec]` (ChimeraX): minimum, maximum, mean, SD, RMS.
- `fitmap spec inMap #map [resolution r] [search n] [seed 1] [maxSteps 2000]`
  (ChimeraX): move the models of the specified atoms rigidly to maximize
  the mean map value at the atoms (hydrogens excluded): steepest ascent
  in shift and rotation about the atoms' center, steps growing on
  success and halving otherwise. Logs ChimeraX's lines (`Fit molecule …
  using N atoms`, `average map value …, steps …, shift …, angle …
  degrees`, atoms outside the contour). `search n` starts from n random
  placements (center on a map point above the contour level, random
  orientation; `seed` makes it repeatable), fits each in parallel and
  keeps the best, logging the five best values. `resolution r`: fit a
  map simulated from the atoms at that resolution (as `molmap`, sampled
  inside its contour enclosing 95% of the mass, at most 60,000 points)
  by maximizing its correlation about zero with the target map; logs
  `Fit map … using N points`, `correlation = …, correlation about mean =
  …, overlap = …`. **Δ** whole models move; no `metric` choice (atom mode
  maximizes the mean value, map mode the correlation), `symmetric`,
  `listFits` or `shift`/`rotate` false.
- `molmap spec resolution [gridSpacing r/3] [edgePadding 3r] [sigmaFactor
  0.225] [cutoffRange 5]` (ChimeraX): a map simulated from the atoms
  (Gaussians weighted by atomic number), shown at the level enclosing 95%
  of its mass.
- `save map.mrc [models #n]` (ChimeraX): write a map as float32 MRC.
- **Volume viewer** (opens with a map; View ▸ Volume viewer, `ui tool show
  volume`): per map a histogram of its values with the level as a
  draggable marker, surface/mesh, transparency and step. The surface
  follows the drag (computed in the background); releasing logs one
  `volume #n level x`.
- Surfaces: **Δ** surface nets instead of marching cubes (watertight,
  about half the triangles, ChimeraX's square mesh in mesh style),
  vertices projected onto the contour; grids coarser than about 1 Å are
  resampled finer and lightly smoothed for display so ambient occlusion
  shows no facet creases. Mesh style uses the map's own grid. A 256³ map
  contours in about 0.4 s; in the window the previous surface stays until
  the new one is ready.
- `surface [spec] [probeRadius 1.4] [gridSpacing 0.5] [resolution r]
  [transparency 0-1]` (ChimeraX): molecular surfaces, one per chain with
  specified atoms, enclosing the chain's polymer atoms (no solvent,
  ligands or ions), computed in parallel. Default: solvent excluded
  surface on a grid (as ChimeraX). With `resolution`: a Gaussian surface
  (grid 0.1 × resolution, level half the lowest density at an atom).
  Colored by the residues' cartoon colors (`color`, `color bfactor`,
  `color bychain` recolor it); hover shows the residue; selected
  residues are outlined. `surface hide [spec]` / `~surface [spec]`,
  `surface close [spec]`. **Δ** `transparency` as an option; no
  `enclose`/`include`/patches; surfaces do not follow later coordinate
  changes until `surface` is run again.
- `coulombic [spec] [offset 1.4] [distDep true] [dielectric 4]
  [palette red-white-blue] [range -10,10]` (ChimeraX): colors molecular
  surfaces by the Coulombic potential (kcal/mol·e) `offset` Å outside each
  vertex, ε = 4r by default; makes the surfaces first where missing. Logs
  "Coulombic values for #1 surface: minimum …, mean …, maximum …". Any
  later `color` of the residues replaces it. **Δ** charges are a simple
  pH 7 set on heavy atoms (Asp/Glu −1, Lys/Arg +1, protonated His `HIP`,
  chain termini, phosphates, common ions) instead of AMBER charges after
  adding hydrogens: large patches and sign match ChimeraX, fine detail
  does not. SVG export colors each residue's surface patch with its mean
  color. Not kept in sessions (run it again).
- `transparency [spec] percent [target s]` (ChimeraX): molecular and map
  surfaces. **Δ** only surfaces can be transparent.
- Sessions keep maps (file, level, color, style, step) and molecular
  surfaces (recomputed on open). Maps not read from a file (molmap) are
  not saved: `save x.mrc` them first.

## Loops

- `for var in values: commands…`: **Δ** (ChimeraX has no loop; its
  `perframe` runs once per drawn frame). Runs the commands once per value,
  without writing a script. The commands are the rest of the line,
  semicolons included (as `alias`), so loops nest.
  - values: `1-100` (inclusive, also `10-1` counting down),
    `range(0, 100, 5)` (exactly Python's: end excluded), lists `1,5,9`,
    words `red,blue`, `models` (every model id, e.g. `1`, `1.3`), a model
    spec `#2-50`, or a file glob in quotes `"designs/*.pdb"` (full paths,
    natural order).
  - in the commands, `{i}` is the value, `{i+50}` arithmetic (`+ - * / //
    % ( )`), `{i:03}` zero-padded to width 3, `{x:.2}` two decimals.
    Braces naming another variable are left for an inner loop. Paths with
    spaces need quotes: `open "{f}"`.
  - stops at the first error, saying which value failed (`for i = 7: …`).
  - Examples: `for i in 2-100: mm #{i} to #1; save m_{i:03}.png` ·
    `for i in 1-50: mm #{i+50} to #{i}` · `for f in "runs/*.pdb": open
    {f}; info models; close`.
  - Most commands take several models already (`mm #2-100 to #1`,
    `color bfactor #1-100`): loop only when each pass needs its own value.

## Python

Details and the API: [PYTHON.md](PYTHON.md). **Δ** flexview runs Python in
a helper process (the conda env `flexview` by default), not inside.

- `py code`: run one line of Python, the rest of the command line
  (semicolons included). Variables persist; an expression's value is
  printed; `run`, `models`, `model`, `np` are imported.
  Example: `py for m in models(): run(f"mm {m.spec} to #1")`.
- `runscript file.py [args…]` (ChimeraX): run a script with `sys.argv`;
  also runs `.cxc` files. `open file.py` runs a script too.
- `python [info]`: the interpreter and numpy version (starts it).
  `python restart`: a fresh interpreter. `python plugins`: (re)load
  `~/.flexview/plugins/*.py` and list their commands.
  `python use path/to/python`: use that interpreter from now on.
- Plugin commands (added with `add_command`) work like built-in ones and
  appear in `help`. Plugins load when an unknown command is typed.

## Aliases, presets, startup

- `alias name wordlist…`: define a command (ChimeraX). The definition is the
  rest of the line, semicolons included. `$1`…`$9` are arguments, `$*` all
  of them; a `$[ … $]` section is used only if its arguments are given.
  `alias name` shows a definition, `alias list` all, `alias delete name|all`
  removes. Aliases can use other aliases (up to 16 deep).
- `preset name`, `preset list`: built-in looks, matched by a unique part of
  the name, case-insensitive; user presets are `~/.flexview/presets/<name>.cxc`
  (exact name) and come first. Representation: `cartoon`, `sticks`,
  `space-filling`, `plddt`. Three publication looks, each a complete set of
  commands (background, lighting, material, outlines, cartoon shape, colors),
  so the result does not depend on what was set before:
  - `journal figure`: white, default lighting with occlusion, dull material,
    thin dark outlines (1.5), ribbons 2.4 × 0.5, colored by chain, ligands as
    sticks. Quiet and neutral, for multi-panel figures.
  - `flat illustration`: `lighting toon` (3 flat shade bands, no occlusion, no
    highlights), thick black outlines (3), chunky ribbons 3 × 0.9. Reads as
    a drawing: slides, posters, graphical abstracts.
  - `interface complex [target A,B]`: for binder/target complexes. The target
    chains (default `A`; the Look tab has a field next to the Complex button)
    are the target: a pale translucent surface with a blue footprint where the other
    chains sit; the other chains are pink cartoons with the side chains
    within 4.5 Å of the target as sticks; shadows for depth. A single-chain
    structure just gets the surface plus cartoon.
  `interactive` (black, silhouettes, depth cue) is the on-screen look.
  **Δ** ChimeraX's preset set differs.
- Startup: `~/.flexview/startup.cxc` runs before the files and `--cmd` of
  the command line (window and `--nogui`); `--nostartup` skips it.
  `$FLEXVIEW_HOME` replaces `~/.flexview`.
- Command history: commands typed in the command line are kept in
  `~/.flexview/history.txt`, so ↑/↓ reach commands from earlier runs (the
  last 1000; ChimeraX keeps its history too). Toolbar buttons and
  `--cmd` are not recorded.

## Selection and misc

- `select [spec]`, `select add|subtract spec`, `select clear`, `~select [spec]`
- `undo`, `redo` (ChimeraX; Edit menu, Ctrl+Z, Ctrl+Y or Ctrl+Shift+Z
  when no text field is being edited, or the command line is empty):
  step back over logged commands (command line, GUI, `--cmd`): colors,
  atom and cartoon display, labels, cartoon styles, model visibility,
  positions (superposition, tile, fitmap), surfaces, selection, graphics
  and lighting, distance/contact lines, the color key, the model series,
  residue attributes and model scores (`defattr`, `scores`, `cluster`,
  contact frequencies). Not undone: the camera (as ChimeraX), commands
  that open or close models (no step; closing models clears the steps),
  map levels. GUI previews (dragged sliders) undo with the command
  they end in. 50 steps; a new command clears redo.
- `log clear`, `help [command]`, `exit`

### Viewer tabs

**Δ** flexview's own design. The window can hold several viewers as tabs
next to each other; each has its own models (numbered from #1), camera,
selection, look, undo history and cluster map. Commands, the model list, the
inspector and the Explorer's open-file dots always work on the viewer that is
showing. A new viewer starts empty with the background and lighting of the
one you were in. `ui viewer new|close|reopen|next|previous|goto N` do what
the buttons do; Ctrl+T new, Ctrl+W close, Ctrl+Shift+T reopen a closed one
(the last 8 are kept), Ctrl+Tab / Ctrl+Shift+Tab next / previous, Alt+1…9
jump. Drag a tab to reorder, double-click to rename, middle-click or × to
close. Files opened from the Explorer go into the showing viewer; its
context menu has "Open in new viewer". `save x.fvs` saves the showing viewer
only; `watch` opens new files into whichever viewer is showing.

#### Side by side

The split button at the right end of a tab bar (or Ctrl+\, `ui viewer
split`, View ▸ Split viewer right) opens a second group on the right with an
empty viewer: open files there from the Explorer (right-click ▸ "Open to the
side") and compare. Each group has its own tabs; **the group you last clicked
in is focused** (blue line on its active tab, a thin blue frame, the
Inspector title names its viewer): the inspector, model list, command line,
sequence viewer and status bar act on it, and so do commands. Ctrl+1 / Ctrl+2
focus a group; drag a tab into the other group's tab bar, or right-click ▸
"Move to the right/left group" (`ui viewer side`). The link button (`ui
viewer link on`) makes rotating, zooming and panning one viewer do the same in
the other, which suits two superposed sets; focusing the other viewer does not
move anything. The button next to it (`ui viewer unsplit`) joins the groups
again. The edge between the groups is dragged like the others. A group whose
last tab is closed or moved goes away.
