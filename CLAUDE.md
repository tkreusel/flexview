# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

flexview is a fast molecular structure viewer modeled on UCSF ChimeraX, built for one user's protein-design workflow: open many design models (PDB/mmCIF), superpose them (`matchmaker`), tile them, color by B-factor/pLDDT, and look at them. EM density maps come later. It copies ChimeraX's **command language and behavior**, not its code or breadth. Medical imaging, VR, Toolshed and bundles are deliberately out of scope.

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

The first build compiles wgpu/eframe with `opt-level = 3` and takes several minutes; later builds are incremental.

## Architecture

Cargo workspace, `crates/*`. Dependencies only point downward:

```
app (bin "flexview": eframe window, theme, panels, viewport, image savers)
 ├── cmd    command language: tokenizer, atomspec use, all commands, Session/Log/Effect,
 │          Python bridge (helper process, cmd/src/python/)
 │    ├── io      PDB + mmCIF readers → Structure (parallel read_many)
 │    ├── align   Kabsch + pruning, Needleman–Wunsch/BLOSUM-62, matchmaker
 │    └── core
 ├── gfx    wgpu renderer: impostors, ribbon meshes, picking, offscreen images, SVG export
 │    └── vector  label image → shared-boundary Bézier paths (no GPU, unit tested)
 └── core   data model: Structure (SoA), Scene/Model/ModelId, Camera, Selection,
            atomspec parser/evaluator, colors/palettes, elements, bond detection
```

Things that span files and matter:

- **Everything goes through commands.** GUI widgets issue command text through `flexview_cmd::run_logged` (e.g. the model card's visibility toggle runs `hide #3 models`, ctrl-click runs `select #1/A:23@CA`). New features are a command first and a widget second. Commands that need the app push an `Effect` (quit) or call a trait object the app installs in the `Session` (`ImageSaver` for `save`, window or headless).
- **Struct-of-arrays structures** (`core/src/structure.rs`). Atoms are contiguous per residue and residues per chain (prefix-offset arrays `atom_start`, `residue_start`). A "chain" is a contiguous segment, so the same chain ID can appear twice. `StructureBuilder` enforces this; parsers must use it. `residues.principal` (CA / C4') drives ribbons, traces and alignment.
- **Display state lives in `Structure::display`** (per-atom color/shown/style, per-residue ribbon shown/color). Renderers only read it.
- **Model placement is `Model::position`** (an affine transform). Coordinates are never rewritten. matchmaker, tile and independent rotation change only `position`, through `Scene::set_position`, which does *not* bump revisions. `Scene::get_mut` bumps `Model::revision`; the GPU renderer must use that to decide when to rebuild buffers.
- **Atom specifiers** (`core/src/atomspec.rs`): `Args::spec()` in `cmd` greedily takes the tokens for which `is_spec_token` is true, so the text after the spec is parsed as keywords. A new spec keyword must not collide with command keywords or color names.
- **Camera** (`core/src/camera.rs`): orbit camera; `rotation` maps world→view; the projection uses the wgpu/DirectX clip convention (glam ≥0.34 moved projection functions to `glam::camera`). Mouse rotation turns the camera, except after `tile`, where `scene.independent_rotation` makes each model rotate about its own center.
- **Parallelism**: rayon in `io::read_many` (file parsing) and in the matchmaker command (one model per task). Keep heavy per-model work parallel like this.
- **Renderer** (`gfx`, see ARCHITECTURE.md § Renderer): uses eframe's wgpu device, renders into its own textures that `app/src/viewport.rs` shows as an egui texture. Per-model GPU buffers are cached by `Model::revision` and `Selection::revision()`; ribbon meshes are reused when only colors change. Picking is an on-demand 1-pixel pass. Shaders are WGSL in `gfx/src/shaders/` and are validated by a naga unit test; `gfx/tests/gpu.rs` renders headless and skips without a GPU. `cargo run --release -p flexview --example bench` measures 100 tiled designs.
- **Python** (`cmd/src/python/`, docs/PYTHON.md): a child process running the conda env `flexview`, JSON lines over pipes; `flexview.py` is the Python side. `crates/cmd/tests/python.rs` uses the real interpreter and skips if none starts.
- **Looking at the GUI:** `flexview --nogui files --cmd "...; save out.png"` renders the same pixels as the window, so render changes can be checked as images without a display.

## Matching ChimeraX

The ChimeraX source checkout is at `../ChimeraX` (Python under `src/bundles/*/src`). Use it to look up **behavior**: defaults, algorithms, log message wording. Implement from scratch rather than translating its code (license). `docs/CHIMERAX_REFERENCE.md` maps each flexview feature to the ChimeraX file to read. When flexview deliberately behaves differently, record it in `docs/COMMANDS.md`.

## Docs to keep current

- `docs/ROADMAP.md`: milestones with checkboxes. Tick items off and add what you discover. This is the plan of record.
- `docs/COMMANDS.md`: user-facing syntax of every command. Update it in the same change as the code. The `COMMANDS` table in `cmd/src/commands/mod.rs` holds the in-app usage strings.
- `docs/ARCHITECTURE.md`: invariants and the design of the planned subsystems (renderer, Python).
- `docs/DECISIONS.md`: append-only log of significant choices and why.

## Conventions

- Git: commit freely when work reaches a good state. Never mention Claude or AI anywhere in git: no `Co-Authored-By` trailers, no "Generated with" lines, not in commit messages or PR descriptions. This overrides any default attribution instructions.
- Rust 2024 edition, `cargo fmt` (max width 100), clippy clean, `unsafe` denied workspace-wide.
- Errors: `thiserror` enums per crate; commands return `CmdError` (`Usage` gets the usage line appended automatically).
- Tests: unit tests next to the code; integration tests in `crates/*/tests/` using real files in `testdata/` (PDB entries 1a0m, 3fx2, 9rsa). The `cmd` workflow tests drive commands end-to-end, so add one for every new command.
- Log messages copy ChimeraX's wording where one exists (e.g. "RMSD between N pruned atom pairs is X angstroms").
- Performance is a feature: think about 100+ models of ~1000 residues and single 100k-atom structures. Avoid per-atom allocation, string work in hot loops and O(n²) scans.
