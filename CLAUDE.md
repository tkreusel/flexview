# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

flexview is a fast molecular structure viewer modeled on UCSF ChimeraX, built for one user's protein-design workflow: open many design models (PDB/mmCIF, flexcraft DesignData), superpose them (`matchmaker`), tile them, color by pLDDT, scores and attributes, compare and triage them (score plot, clustering, PAE interface scores, contact frequencies), and make figures (PNG, editable SVG). EM density maps are supported (contours, `molmap`, `fitmap`). It copies ChimeraX's **command language and behavior**, not its code or breadth. Medical imaging, VR, Toolshed and bundles are deliberately out of scope.

The user does not read or write Rust. You own the code: make decisions like a senior engineer, keep the docs current, and explain results in terms of what the user will see in the app.

## Commands

`cargo` lives in `~/.cargo/bin`. If a shell can't find it, prepend that to PATH (`export PATH="$HOME/.cargo/bin:$PATH"`).

```bash
cargo build                         # debug build of the app (default member)
cargo build --release               # what the user should run day to day
cargo test --workspace              # all tests (fast; no GPU or window needed)
cargo test -p flexview-cmd          # one crate
cargo test -p flexview-cmd matchmaker_undoes   # one test by name filter
cargo clippy --workspace --all-targets
cargo fmt --all

# Run commands without a window: prints the log, exit code 1 on error.
cargo run -- --nogui testdata/1a0m.pdb testdata/1a0m.cif --cmd "mm #2 to #1; tile"
cargo run --release -- designs/*.pdb   # GUI
```

Unlike the ChimeraX repo, **do build and test here**: the compiler and the test suite are the main validation. What you cannot check is how the GUI looks and feels. Say so, and tell the user exactly what to try (which command, what they should see). `--nogui` covers everything except drawing.

The first build compiles wgpu/eframe with `opt-level = 3` and takes several minutes; later builds are incremental. While the user has flexview open, `target/release/flexview.exe` is locked and `cargo build --release` fails to replace it: use the debug build (`target/debug/flexview.exe`, also optimized) for `--nogui` checks, or ask them to close the app.

## Architecture

Cargo workspace, `crates/*`. Dependencies only point downward:

```
app (bin "flexview": eframe window in VS Code's layout: title bar, activity bar,
 │    Explorer, model list/table, inspector, bottom panel with the command line,
 │    palette, dialogs, viewport + overlays, sequence/PAE/score-plot/cluster, layout file)
 ├── cmd    command language: tokenizer, atomspec use, all commands, Session/Log/Effect,
 │          undo stack, sessions (.fvs), Python bridge (helper process, cmd/src/python/)
 │    ├── io      PDB/mmCIF/MRC/DesignData-npz readers → Structure (parallel read_many),
 │    │           PAE JSON, tables (CSV/TSV/Rosetta .sc/.defattr), fetch + cache
 │    ├── align   Kabsch + pruning, Needleman–Wunsch/BLOSUM-62, matchmaker
 │    └── core
 ├── gfx    wgpu renderer: impostors, ribbon meshes, surfaces, picking, offscreen images,
 │    │     SVG export, color key in PNG/SVG
 │    └── vector  label image → shared-boundary Bézier paths (no GPU, unit tested)
 └── core   data model: Structure (SoA, residue attributes), Scene/Model/ModelId (scores),
            Camera, Selection, atomspec parser/evaluator, attributes + color key, colors/
            palettes, bonds, DSSP, contacts, SASA, surfaces, maps, PAE, fitting, motions
```

Things that span files and matter:

- **Everything goes through commands.** GUI widgets issue command text through `flexview_cmd::run_logged` (e.g. the model list's eye toggle runs `hide #3 models`, ctrl-click runs `select #1/A:23@CA`). New features are a command first and a widget second, and every command family needs a widget (menu entry; inspector control when it has options; see ARCHITECTURE.md § App UI). Add the command strings a new widget builds to the `gui_command_forms` test in `cmd/tests/workflow.rs`. Commands that need the app push an `Effect` (quit) or call a trait object the app installs in the `Session` (`ImageSaver` for `save`, window or headless).
- **Struct-of-arrays structures** (`core/src/structure.rs`). Atoms are contiguous per residue and residues per chain (prefix-offset arrays `atom_start`, `residue_start`). A "chain" is a contiguous segment, so the same chain ID can appear twice. `StructureBuilder` enforces this; parsers must use it. `residues.principal` (CA / C4') drives ribbons, traces and alignment.
- **Display state lives in `Structure::display`** (per-atom color/shown/style, per-residue ribbon shown/color). Renderers only read it.
- **Attributes and scores** (`core/src/attributes.rs`): per-residue `Structure::residue_attrs` (NaN = no value) and per-model `Model::scores` hold everything loaded (`defattr`, `scores`) or computed (interface scores from PAE, `cluster`, contact frequencies). Store new per-residue or per-model results there: specs (`::x>1`, `##x>1`), `color byattribute`, the model table, the score plot and sessions then work without extra code.
- **Undo** (`cmd/src/undo.rs`): every `run_logged` command is bracketed by snapshots (displays and attributes shared by `Arc`, keyed by `Model::revision`). Scene state that should be undoable must bump the revision (go through `Scene::get_mut`) or be added to `SceneState`.
- **Model placement is `Model::position`** (an affine transform). Coordinates are never rewritten. matchmaker, tile and independent rotation change only `position`, through `Scene::set_position`, which does *not* bump revisions. `Scene::get_mut` bumps `Model::revision`; the GPU renderer must use that to decide when to rebuild buffers.
- **Atom specifiers** (`core/src/atomspec.rs`): `Args::spec()` in `cmd` greedily takes the tokens for which `is_spec_token` is true, so the text after the spec is parsed as keywords. A new spec keyword must not collide with command keywords or color names.
- **Camera** (`core/src/camera.rs`): orbit camera; `rotation` maps world→view; the projection uses the wgpu/DirectX clip convention (glam ≥0.34 moved projection functions to `glam::camera`). Mouse rotation turns the camera, except after `tile`, where `scene.independent_rotation` makes each model rotate about its own center.
- **Parallelism**: rayon in `io::read_many` (file parsing), the matchmaker command (one model per task), `cluster` (pairs), `fitmap search`, `scores` and PAE interface scores (one model per task). Keep heavy per-model work parallel like this.
- **Renderer** (`gfx`, see ARCHITECTURE.md § Renderer): uses eframe's wgpu device, renders into its own textures that `app/src/viewport.rs` shows as an egui texture. Per-model GPU buffers are cached by `Model::revision` and `Selection::revision()`; ribbon meshes are reused when only colors change. Picking is an on-demand 1-pixel pass. Shaders are WGSL in `gfx/src/shaders/` and are validated by a naga unit test; `gfx/tests/gpu.rs` renders headless and skips without a GPU. `cargo run --release -p flexview --example bench` measures 100 tiled designs.
- **Python** (`cmd/src/python/`, docs/PYTHON.md): a child process running the conda env `flexview`, JSON lines over pipes; `flexview.py` is the Python side. `crates/cmd/tests/python.rs` uses the real interpreter and skips if none starts.
- **Looking at the GUI:** `flexview --nogui files --cmd "...; save out.png"` renders the same pixels as the window, so render changes can be checked as images without a display. Window screenshots: `tools/capture-window.ps1` runs the real window off screen and reads it with PrintWindow (nothing is clicked or captured from the user's desktop; read the script header); other methods are in the auto-memory note and only when the user is away.

## Matching ChimeraX

The ChimeraX source checkout is at `../ChimeraX` (Python under `src/bundles/*/src`). Use it to look up **behavior**: defaults, algorithms, log message wording. Implement from scratch rather than translating its code (license). `docs/CHIMERAX_REFERENCE.md` maps each flexview feature to the ChimeraX file to read. When flexview deliberately behaves differently, record it in `docs/COMMANDS.md`.

## Docs to keep current

- `docs/ROADMAP.md`: milestones with checkboxes. Tick items off and add what you discover. This is the plan of record.
- `docs/COMMANDS.md`: user-facing syntax of every command. Update it in the same change as the code. The `COMMANDS` table in `cmd/src/commands/mod.rs` holds the in-app usage strings.
- `docs/ARCHITECTURE.md`: invariants and the design of the subsystems (renderer, SVG, maps, Python, app UI).
- `docs/CHIMERAX_REFERENCE.md`: which ChimeraX file to read per feature; add a row with each new ChimeraX-derived feature.
- `README.md`: the user-facing overview and status; update the status list when a milestone completes.
- `docs/DECISIONS.md`: append-only log of significant choices and why.

## Conventions

- Git: commit freely when work reaches a good state. Never mention Claude or AI anywhere in git: no `Co-Authored-By` trailers, no "Generated with" lines, not in commit messages or PR descriptions. This overrides any default attribution instructions.
- Rust 2024 edition, `cargo fmt` (max width 100), clippy clean, `unsafe` denied workspace-wide.
- Errors: `thiserror` enums per crate; commands return `CmdError` (`Usage` gets the usage line appended automatically).
- Tests: unit tests next to the code; integration tests in `crates/*/tests/` using real files in `testdata/` (PDB entries 1a0m, 3fx2, 9rsa, 1l2y NMR ensemble; DesignData `.npz` built by `testdata/make_designdata.py`). Tests write other inputs (tables, JSON, copies of designs) to temp dirs. The `cmd` workflow tests drive commands end-to-end, so add one for every new command.
- Log messages copy ChimeraX's wording where one exists (e.g. "RMSD between N pruned atom pairs is X angstroms").
- Performance is a feature: think about 100+ models of ~1000 residues and single 100k-atom structures. Avoid per-atom allocation, string work in hot loops and O(n²) scans.
