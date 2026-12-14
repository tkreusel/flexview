# Python in flexview

Python is for orchestration: loop over designs, compute a number, color by
it. Anything per atom happens on numpy arrays. For simple loops you do not
need Python at all: `for i in 2-100: mm #{i} to #1; save m_{i:03}.png`
(see `for` in [COMMANDS.md](COMMANDS.md)).

## Which Python

flexview runs Python as a helper process, started the first time you use
it (about 0.3 s; nothing is loaded before that). It uses, in order:

1. `$FLEXVIEW_PYTHON`,
2. the path saved by `python use path/to/python` (in `~/.flexview/python.txt`),
3. the conda environment `flexview` (in `~/miniconda3`, `~/anaconda3`,
   `~/miniforge3`, … or next to `$CONDA_EXE`),
4. `python` on PATH.

Set up the environment once with `conda create -n flexview python numpy`
and add whatever your scripts import (`conda install -n flexview pandas`).
`python` shows the interpreter in use, `python restart` starts a fresh one.

## Running Python

| | |
|---|---|
| `py code` | one line of Python; the rest of the command line, semicolons included. Variables persist between `py` lines; an expression's value is printed. The API and `np` are imported. |
| `runscript file.py [args…]` | run a script, arguments in `sys.argv[1:]` (ChimeraX). Also `open file.py` and File ▸ Run Python script… |
| `print()` | goes to the log (stderr as warnings) |

Errors show the Python traceback in the log (without flexview's own
frames) and stop the command line. The window waits while Python runs.

```text
py for m in models(): run(f"mm {m.spec} to #1")
py [round(float(m.plddt().mean()), 1) for m in models()]
py import pandas as pd; df = pd.read_csv("scores.csv")
```

## API (`import flexview` / `from flexview import *`)

- `run(command, log=True)`: run commands (`;`-separated) and return the
  text they logged. Raises `CommandError` if one fails.
- `models()`: list of `Model`; `model(spec)`: one model (`model(2)`,
  `model("#1.3")`).
- `log(text)`, `warn(text)`.
- `add_command(name, function, usage="", description="")`: for plugins.

`Model` attributes: `id` (`"1"`, `"1.3"`), `spec` (`"#1.3"`, use it in
`run`), `name`, `file`, `shown`, `num_atoms`, `num_residues`.

Methods (numbers come back as numpy arrays, names as lists):

| per atom | per residue | whole model |
|---|---|---|
| `coords()` (n,3) own frame | `residue_numbers()` | `position()` 3×4 [R\|t] |
| `scene_coords()` (n,3) placed | `residue_names()` | `set_position(m)` |
| `bfactors()`, `set_bfactors(v)` | `chain_ids()` | `pae()` (after `alphafold pae`) |
| `atom_names()`, `elements()` | `sequence()` (string) | `rmsd()` (last mm/align) |
| `atom_residues()` (index per atom) | `secondary_structure()` (`H/E/C`) | |

Not yet: residue attributes and model scores (`defattr`, `scores`,
`cluster`, interface scores) are not exposed to Python; until then,
write them to a CSV and `run(f"defattr {path}")` (see ROADMAP.md § Next).
| `colors()`, `set_colors(c)` | `plddt()` (CA B-factor) | |
| `selected()` (bool mask) | `ribbon_colors()`, `set_ribbon_colors(c)` | |

Colors: `(n,3)` or `(n,4)` arrays, uint8 or floats 0–1, or one color for
all (`m.set_colors([1, 0.5, 0])`).

Example: color each design by its distance to the reference.

```python
from flexview import run, models
import numpy as np

ref = models()[0]
run("mm all to #1")
for m in models()[1:]:
    d = np.linalg.norm(m.scene_coords() - ref.scene_coords(), axis=1)  # same atoms
    m.set_bfactors(d)
run("color bfactor #2-100 palette bluered")
```

## Plugins

Every `~/.flexview/plugins/*.py` file is loaded when an unknown command is
typed (or with `python plugins`, which lists what they added). A plugin
defines `register(api)`; `api` is the `flexview` module:

```python
import numpy as np

def register(api):
    def best(args):
        """Show only the n designs with the highest mean pLDDT, tiled."""
        n = int(args or 5)
        ranked = sorted(api.models(), key=lambda m: -np.nanmean(m.plddt()))
        keep = " ".join(m.spec for m in ranked[:n])
        api.run(f"hide models; show {keep} models; tile {keep}")

    api.add_command("best", best, usage="best [n]",
                    description="show the n designs with the highest pLDDT")
```

The command's function gets the text after the command name and uses
`run()` for everything else. Plugin commands appear in `help`.

## Rules

- Python never runs per atom or per frame: there are no per-frame
  callbacks, and per-atom data moves as whole arrays (112k atoms'
  coordinates: about 30 ms; a `run()` round trip: about 0.06 ms).
- Arrays are copies. Change them, then write them back with a `set_` method.
