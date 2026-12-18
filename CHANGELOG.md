# Changelog

## 0.1.0 (2026-12-18)

First release. A Windows desktop viewer for protein design work, driven by
ChimeraX's command language (see [docs/COMMANDS.md](docs/COMMANDS.md)).

- **Viewing**: ribbons, sticks, spheres, molecular and Gaussian surfaces,
  density maps; matte lighting with ambient occlusion, silhouettes and
  shadows; PNG and editable SVG export with a color key.
- **Design review**: open many models, `matchmaker`, `tile`, model series,
  metrics table, score plot, `cluster`, PAE plot and interface scores,
  contact frequencies, sequence viewer, `watch` a folder.
- **Nucleic acids**: flat band with a base ladder (rungs for base pairs,
  stubs otherwise, colored by base), `nucleotides ladder|off`.
- **Small molecules**: ball-and-stick with their own carbon color.
- **Window**: VS Code style layout (Explorer, activity bar, inspector,
  bottom panel with command line, sequence viewer and plot, command
  palette); every region can be resized, collapsed and reopened at any
  window size down to 800 x 520. The earlier layout is available as
  `ui layout classic`.
- **Commands**: any unambiguous prefix works (`sele`, `hi`, `col`); `hb`,
  `sel`, `mm`. Undo/redo, sessions, aliases, presets, `for` loops, Python
  scripts and plugins.
- **Mouse**: Ctrl-click selects, Ctrl-Shift-click selects a range from the
  last Ctrl-click, Ctrl-Alt-click adds, a click on empty space clears the
  selection. Typing with nothing focused goes to the command line.
- **Build**: `flexview.exe` is a single file with the C runtime linked in.

Known limits: Windows 10/11 only (Linux and macOS untried), unsigned
executable (SmartScreen warns), no installer, minimum window 800 x 520.
