# flexview

A fast, focused molecular viewer for protein design, using ChimeraX's command
language. You open a folder of designs, superpose them, tile them and color
them by pLDDT/B-factor, all from the command line in the window or from
scripts.

## Install and set up

flexview is built from source; there is no installer yet. Everything below is
done once, except the last steps. It is developed and tested on Windows
10/11; Linux and macOS have not been tried. To share a build, send
`target/release/flexview.exe` (one file; the C runtime is linked in, so the other
PC needs no Visual C++ Redistributable; Windows SmartScreen will warn because
the exe is unsigned: More info, Run anyway).

**1. What you need**

- A computer with a graphics driver that supports Vulkan or DirectX 12 (any
  recent laptop or desktop GPU, integrated ones included).
- **Rust**: install it from <https://rustup.rs> (accept the defaults). Version
  1.85 or newer.
- **C++ build tools** (Windows only): install *Visual Studio Build Tools* from
  <https://visualstudio.microsoft.com/downloads/> and tick "Desktop development
  with C++". Rust needs this to link the program.
- **Git**, to download the code (or just copy the folder).
- *Optional*: [Miniconda](https://docs.conda.io/en/latest/miniconda.html), only
  for the `py` and `runscript` commands (step 5).

**2. Get the code**

```bash
git clone https://github.com/tkreusel/flexview flexview
cd flexview
```

**3. Build**

```bash
cargo build --release
```

The first build downloads and compiles the dependencies and takes several
minutes; later builds take seconds. The program is then
`target\release\flexview.exe`.

**4. Start it**

Double-click `flexview.exe`, or run it from a terminal, optionally with files:

```bash
target\release\flexview.exe designs\*.pdb
```

To start it from anywhere, make a shortcut to the exe or add the folder
`target\release` to your PATH. To check that everything works without a window:

```bash
target\release\flexview.exe --nogui testdata/1a0m.pdb --cmd "info models"
```

(`cargo test --workspace` runs the full test suite; no window or GPU needed.)

**5. Optional: Python**

For `py`, `runscript` and Python plugins, create an environment once:

```bash
conda create -n flexview python numpy
```

flexview finds it by itself; type `python` in the command line to see which
interpreter it uses. More in [docs/PYTHON.md](docs/PYTHON.md).

**6. Updating**

```bash
git pull
cargo build --release
```

Close flexview first: Windows will not let the build replace a running exe.

**Where things are kept.** Settings, window layout, command history, your own
presets and the download cache live in `~/.flexview` (on Windows
`C:\Users\<you>\.flexview`). Put commands you want at every start in
`~/.flexview/startup.cxc`. Set the environment variable `FLEXVIEW_HOME` to use
another folder.

**If something goes wrong**

- *The build stops with a `link.exe` / "linker" error*: the C++ build tools
  from step 1 are missing or incomplete; run the Visual Studio Installer and
  check "Desktop development with C++".
- *"No GPU renderer" in the log, or a black window*: update the graphics
  driver. Without a GPU, `--nogui` still works.
- *`cargo` is not found*: open a new terminal after installing Rust, or add
  `%USERPROFILE%\.cargo\bin` to your PATH.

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
pointer; Ctrl-click selects it (Ctrl-Shift-click: the whole range from the
last Ctrl-click; Ctrl-Alt-click adds), a plain click on empty space clears the
selection; right-click for actions on it. In the
model list, click a model to view it, double-click to show only it,
right-click for more. PageUp/PageDown flip through models (Esc shows all
again). Ctrl+Z / Ctrl+Y undo and redo. In the command line, Up and Down
browse the history and Tab completes command names.

The window follows VS Code's layout. The **Explorer** (left) shows the
project folder, limited to files flexview can open; double-click a file or
select several and press Enter to open them (open a folder with Ctrl+Shift+O,
or drop it on the window; the last folder comes back at the next start).
The activity bar switches the side bar between Explorer and **Models**. The
**Inspector** (right, Ctrl+I) has the options in four tabs (Display, Look,
Arrange, Analyze). The **command line** sits in the panel at the bottom
(Ctrl+J, or `` Ctrl+` `` / Ctrl+Ö to jump into it; with nothing else focused, Enter jumps there and
typing starts a command), next to tabs for the sequence viewer and
the score plot. Ctrl+P finds a file in the project by name; Ctrl+Shift+P (or
`>` in that box) lists every command and window action and can run what you
type. Drag the edge between any two regions to resize it, drag it past the
minimum to hide it, double-click it to hide or show it; View ▸ Reset layout
puts everything back. Every button runs a logged command, and the menus
list every command family.

The PAE plot, cluster RMSD map and volume viewer open as windows.

Save pictures with File ▸ Export image (Ctrl+Shift+S) or `save
picture.png`; this also works without a window: `flexview --nogui a.pdb
--cmd "save a.png"`. `save figure.svg` writes vector graphics instead:
shapes grouped by model, chain and residue that you can edit in
Illustrator or Inkscape (`style banded|flat|raster`, see
[docs/COMMANDS.md](docs/COMMANDS.md)). Ctrl+S saves a session (`.fvs`).

All commands: [docs/COMMANDS.md](docs/COMMANDS.md), Help ▸ Command
reference, or `help` in the app. Plans: [docs/ROADMAP.md](docs/ROADMAP.md).

## Reviewing a design run

```
open runs/*.pdb                          # or drop the folder's files
alphafold pae all                        # PAE plot; ipae, ipsae, iplddt scores
scores                                   # ipTM etc. from confidence JSON next to the models
open scores.csv                          # or a Rosetta .sc / any table naming the designs
plot ipsae iplddt                        # click / box-select designs
cluster /B alignOn /A color true         # binder poses; RMSD heatmap opens
contacts /A restrict /B frequency true   # hotspots on the target
color byattribute contact_frequency key true
```

## Status

Milestones M0–M9 are done (details in [docs/ROADMAP.md](docs/ROADMAP.md)):

- ribbons, sticks, spheres, molecular and Gaussian surfaces, density maps;
  matte lighting with ambient occlusion, silhouettes, shadows; cartoon
  styles; labels; PNG and editable SVG export with a color key
- DSSP for design models, secondary-structure-aware `matchmaker`, `align`,
  `tile`, `morph` (corkscrew), `fitmap` (atom mode and correlation)
- multi-model files, gzip, `open 1abc` / `alphafold:` / `emdb:` with a
  cache, flexcraft DesignData `.npz`, biological assemblies (`sym`),
  `unitcell`
- design review: model series with a scrub bar, metrics table with score
  columns, `watch` a folder, sequence viewer, PAE plot and domains,
  interface scores from PAE, `scores` from predictor JSON, score tables,
  score plot (models or residues), `cluster` with an RMSD heatmap
- analysis: distances, angles, contacts/clashes/H-bonds (with frequencies
  over many complexes), SASA, buried area, interfaces, coulombic and
  hydrophobicity coloring, residue attributes (`defattr`, `color
  byattribute`), atom specs with insertion codes and `##` model attributes
- sessions, undo/redo, aliases, presets, startup script, `for` loops,
  Python one-liners, scripts and plugins ([docs/PYTHON.md](docs/PYTHON.md))
- nucleic acids as a flat band with a base ladder, ligands as ball-and-stick,
  abbreviated commands (`sele`, `hi`, `col`), range selection with
  Ctrl-Shift-click
- window in the layout of VS Code (the default): project Explorer, activity
  bar, panel with the command line, inspector on the right, Quick Open and
  command palette, resizable and collapsible regions; the earlier layout
  (toolbar on top, model list left) is a legacy mode: View ▸ Classic layout
  or `ui layout classic`

Renderer benchmark: `cargo run --release -p flexview --example bench`.

## License

MIT, see [LICENSE](LICENSE). Copyright (c) 2026 Tobias Kreusel.
