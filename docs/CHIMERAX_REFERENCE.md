# Where to look in ChimeraX

The source is checked out at `../ChimeraX`. Read it for behavior (defaults,
algorithms, messages); write flexview's own implementation. Paths are
relative to `../ChimeraX/src/bundles/`.

| flexview feature | ChimeraX source |
|---|---|
| matchmaker defaults (BLOSUM-62, gap 12/1, SS 30%, cutoff 2 Å, best-best) | `match_maker/src/settings.py`, `match_maker/src/match.py` |
| iterative pruning rule, RMSD log wording | `std_commands/src/align.py` (`align_and_prune`) |
| Needleman–Wunsch | `alignment_algs/src/NeedlemanWunsch/`, `alignment_algs/src/support.cpp` |
| nucleotides ladder (`nucleotides` command, base colors) | `nucleotides/src/_data.py` (`make_ladder`, `set_ladder`), `atomic/src/colors.py` (`_ndb_colors`) |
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
| cartoon style (widths, xsection, arrows, tube helices) | `std_commands/src/cartoon.py` |
| molecular surfaces, Gaussian surfaces | `surface/src/surfacecmds.py`, `surface/src/gaussian.py` |
| coulombic coloring | `coulombic/src/cmd.py`, `coulombic/src/coulombic.py` |
| distance, angle, torsion | `dist_monitor/src/cmd.py`, `std_commands/src/` (`angle`, `torsion`) |
| contacts, clashes | `clashes/src/cmd.py` |
| hydrogen bonds | `hbonds/src/cmd.py` |
| measure sasa / buriedarea, interfaces | `surface/src/measure_sasacmd.py`, `std_commands/src/measure_buriedarea.py`, `interfaces/src/cmd.py` |
| labels | `label/src/label3d.py` |
| assemblies, sym, unitcell | `std_commands/src/sym.py`, `crystal/` |
| mseries | `model_series/src/mseries.py` |
| view, view orient | `std_commands/src/view.py` |
| PAE plot, domains (`alphafold pae`) | `alphafold/src/pae.py` |
| defattr files | `std_commands/src/defattr.py` |
| color byattribute | `std_commands/src/color.py` |
| color key | `color_key/src/cmd.py` |
| fitmap (atom mode, correlation, search) | `map_fit/src/fitcmd.py` |
| morph (corkscrew interpolation) | `morph/src/morph.py` |
| undo / redo | `core/src/undo.py`, `std_commands/src/undo.py` |

flexview-only features (no ChimeraX source): `cluster`, `scores`,
`plot`, interface scores from PAE (ipSAE after Dunbrack 2025), `watch`,
`ls`, `for` loops, SVG export, contact frequencies, model-series bar.
