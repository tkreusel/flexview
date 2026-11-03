# Where to look in ChimeraX

The source is checked out at `../ChimeraX`. Read it for behavior (defaults,
algorithms, messages); write flexview's own implementation. Paths are
relative to `../ChimeraX/src/bundles/`.

| flexview feature | ChimeraX source |
|---|---|
| matchmaker defaults (BLOSUM-62, gap 12/1, SS 30%, cutoff 2 Å, best-best) | `match_maker/src/settings.py`, `match_maker/src/match.py` |
| iterative pruning rule, RMSD log wording | `std_commands/src/align.py` (`align_and_prune`) |
| Needleman–Wunsch | `alignment_algs/src/NeedlemanWunsch/`, `alignment_algs/src/support.cpp` |
| tile | `std_commands/src/tile.py` |
| palettes (alphafold, bluered, …) | `core/src/colors.py` (`_builtin_colormaps`) |
| color command, bfactor/byattribute | `std_commands/src/color.py` |
| atom specifier grammar | `core/src/commands/atomspec.py` |
| default model coloring / auto style | `atomic/src/structure.py` (`apply_auto_styling`, `initial_color`) |
| PDB / mmCIF readers | `pdb/pdbio_cpp/`, `mmcif/src/mmcif.pyx`, standard residue templates `mmcif/src/stdresidues.cif` |
| DSSP | `dssp/dssp_cpp/`, `dssp/src/` |
| ribbon geometry | `atomic/src/ribbon.py`, `atomic/ribbon_cpp/` |
| lighting presets (defaults in `Lighting.set_default_parameters`, `Material`) | `graphics/src/opengl.py`, `std_commands/src/lighting.py` |
| shading formula, depth cue | `graphics/src/fragmentShader.txt` |
| cartoon cross-section sizes (`XSectionManager`) | `atomic/src/ribbon.py` |
| marching cubes / volume | `map/src/`, `map/_map/` |
| command syntax reference (user docs) | `../ChimeraX/docs/user/commands/*.html` (repo root, not under bundles) |
