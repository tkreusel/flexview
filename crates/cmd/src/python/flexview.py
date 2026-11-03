"""flexview scripting API.

Scripts (`runscript x.py`, `open x.py`), one-liners (`py ...`) and plugins
(`~/.flexview/plugins/*.py`) run in a Python process next to the viewer and
talk to it through this module:

    from flexview import run, models
    for m in models():
        run(f"mm {m.spec} to #1")
        print(m.name, m.plddt().mean())

Python is for orchestration: loop over designs, compute a number, color by
it. Per-atom work happens on numpy arrays, never one atom at a time.
"""

import base64
import importlib.util
import io
import json
import os
import sys
import traceback

try:
    import numpy as np
except ImportError:  # arrays then come back as lists
    np = None

__all__ = ["run", "models", "model", "log", "warn", "add_command", "CommandError", "Model"]


class CommandError(Exception):
    """A flexview command failed (the message is flexview's error)."""


# --- protocol -----------------------------------------------------------
# One JSON object per line on the original stdin/stdout. stdout and stderr
# are redirected into the flexview log, so print() works as expected.

_in = None
_out = None
_commands = {}
_namespace = None


def _send(msg):
    _out.write(json.dumps(msg).encode("utf-8") + b"\n")
    _out.flush()


def _recv():
    line = _in.readline()
    if not line:
        os._exit(0)  # flexview went away
    return json.loads(line)


def _request(msg):
    """Ask flexview for something; serve nested requests while waiting
    (a command run from Python may itself run Python)."""
    _send(msg)
    while True:
        m = _recv()
        if "reply" in m:
            return m["reply"]
        if "error" in m:
            raise CommandError(m["error"])
        _handle(m)


class _LogStream(io.TextIOBase):
    def __init__(self, level):
        self.level = level
        self.buffer_text = ""

    def writable(self):
        return True

    def write(self, text):
        self.buffer_text += text
        if "\n" in self.buffer_text:
            lines, self.buffer_text = self.buffer_text.rsplit("\n", 1)
            _send({"op": "log", "level": self.level, "text": lines})
        return len(text)

    def flush(self):
        if self.buffer_text:
            _send({"op": "log", "level": self.level, "text": self.buffer_text})
            self.buffer_text = ""


def _user_traceback(e):
    """Traceback without this module's frames."""
    tb = e.__traceback__
    while tb is not None and tb.tb_frame.f_code.co_filename == __file__:
        tb = tb.tb_next
    return "".join(traceback.format_exception(type(e), e, tb)).rstrip()


def _handle(m):
    op = m["op"]
    reply = {"op": "done"}
    try:
        if "cwd" in m and os.path.isdir(m["cwd"]):
            os.chdir(m["cwd"])
        if op == "exec":
            _exec(m)
        elif op == "call":
            _commands[m["name"]][0](m["args"])
        elif op == "plugins":
            _load_plugins(m["paths"])
        elif op == "ping":
            pass
        else:
            raise RuntimeError(f"unknown request {op}")
    except SystemExit as e:
        if e.code not in (None, 0):
            reply["error"] = f"exited with status {e.code}"
    except CommandError as e:
        # A flexview command failed inside the script: its message is enough.
        reply["error"] = str(e)
    except BaseException as e:
        reply["error"] = _user_traceback(e)
    finally:
        sys.stdout.flush()
        sys.stderr.flush()
    _send(reply)


def _exec(m):
    global _namespace
    code = m["code"]
    if m.get("mode") == "line":
        # `py ...`: one persistent namespace; expressions print their value.
        if _namespace is None:
            _namespace = {"__name__": "__flexview__"}
            exec("from flexview import *", _namespace)
            if np is not None:
                _namespace["np"] = np
        # Compile outside the except block, so a real syntax error is not
        # reported as chained to the "not an expression" one.
        try:
            compiled = compile(code, "<py>", "eval")
        except SyntaxError:
            compiled = None
        if compiled is None:
            exec(compile(code, "<py>", "exec"), _namespace)
        else:
            value = eval(compiled, _namespace)
            if value is not None:
                print(repr(value))
        return
    path = m["filename"]
    sys.argv = [path] + list(m.get("args", []))
    namespace = {"__name__": "__main__", "__file__": path}
    exec(compile(code, path, "exec"), namespace)


def _load_plugins(paths):
    failed = []
    for path in paths:
        name = "flexview_plugin_" + os.path.splitext(os.path.basename(path))[0]
        try:
            spec = importlib.util.spec_from_file_location(name, path)
            module = importlib.util.module_from_spec(spec)
            sys.modules[name] = module
            spec.loader.exec_module(module)
            if hasattr(module, "register"):
                module.register(sys.modules[__name__])
        except BaseException as e:
            failed.append(f"plugin {os.path.basename(path)}: {_user_traceback(e)}")
    if failed:
        raise RuntimeError("\n".join(failed))


def _main():
    global _in, _out
    _in = os.fdopen(os.dup(0), "rb")
    _out = os.fdopen(os.dup(1), "wb")
    # Keep stray writes (C extensions, input()) off the protocol channel.
    null = os.open(os.devnull, os.O_RDWR)
    os.dup2(null, 0)
    os.dup2(null, 1)
    sys.stdin = io.StringIO("")
    sys.stdout = _LogStream("info")
    sys.stderr = _LogStream("warn")
    sys.modules.setdefault("flexview", sys.modules[__name__])
    _send(
        {
            "op": "hello",
            "version": sys.version.split()[0],
            "executable": sys.executable,
            "numpy": np.__version__ if np is not None else None,
        }
    )
    while True:
        _handle(_recv())


# --- API ----------------------------------------------------------------


def run(command, log=True):
    """Run flexview commands (`;`-separated) and return the text they
    logged. Raises CommandError if one fails."""
    return _request({"op": "run", "command": command, "log": log})


def log(text):
    """Write a line to the flexview log."""
    _send({"op": "log", "level": "info", "text": str(text)})


def warn(text):
    _send({"op": "log", "level": "warn", "text": str(text)})


def _array(reply):
    if "list" in reply:
        return reply["list"]
    data = base64.b64decode(reply["b64"])
    if np is None:
        raise RuntimeError("numpy is needed for arrays: conda install numpy")
    return np.frombuffer(data, dtype=reply["dtype"]).reshape(reply["shape"]).copy()


def _encode(values, dtype, columns=None):
    if np is None:
        raise RuntimeError("numpy is needed for arrays: conda install numpy")
    a = np.ascontiguousarray(values, dtype=dtype)
    return {"b64": base64.b64encode(a.tobytes()).decode("ascii"), "shape": list(a.shape)}


def _rgba(colors, n):
    """(n,3)/(n,4) uint8 or 0..1 floats, or one color for all, as (n,4) uint8."""
    c = np.asarray(colors)
    if c.dtype.kind == "f":
        c = np.clip(np.round(c * 255), 0, 255)
    c = c.astype(np.uint8)
    if c.ndim == 1:
        c = np.broadcast_to(c, (n, c.shape[0]))
    if c.shape[1] == 3:
        c = np.concatenate([c, np.full((len(c), 1), 255, np.uint8)], axis=1)
    if c.shape != (n, 4):
        raise ValueError(f"expected {n} colors, got shape {c.shape}")
    return c


class Model:
    """An open model. Attributes are read when the list is made; methods
    fetch current data from flexview."""

    def __init__(self, info):
        self.id = info["id"]  # "1" or "1.3"
        self.spec = "#" + self.id  # atom specifier for run()
        self.name = info["name"]
        self.file = info["file"]
        self.shown = info["shown"]
        self.num_atoms = info["atoms"]
        self.num_residues = info["residues"]
        self.has_pae = info["pae"]

    def __repr__(self):
        return f"<Model {self.spec} {self.name}: {self.num_residues} residues>"

    def _get(self, what):
        return _array(_request({"op": "get", "model": self.id, "what": what}))

    def _set(self, what, data):
        _request({"op": "set", "model": self.id, "what": what, **data})

    # per atom
    def coords(self):
        """(n,3) float32 coordinates in the model's own frame."""
        return self._get("coords")

    def scene_coords(self):
        """(n,3) float32 coordinates as placed in the scene (after mm, tile)."""
        return self._get("scene_coords")

    def bfactors(self):
        return self._get("bfactors")

    def atom_names(self):
        return self._get("atom_names")

    def elements(self):
        return self._get("elements")

    def atom_residues(self):
        """Residue index (into the per-residue arrays) of each atom."""
        return self._get("atom_residues")

    def colors(self):
        """(n,4) uint8 atom colors."""
        return self._get("colors")

    def set_colors(self, colors):
        """Atom colors: (n,3)/(n,4) uint8 or 0..1 floats, or one color."""
        self._set("colors", _encode(_rgba(colors, self.num_atoms), np.uint8))

    def selected(self):
        """Boolean mask of selected atoms."""
        return self._get("selected")

    def set_bfactors(self, values):
        """Replace B-factors (e.g. with a computed score, then `color bfactor`)."""
        self._set("bfactors", _encode(values, np.float32))

    # per residue
    def residue_numbers(self):
        return self._get("residue_numbers")

    def residue_names(self):
        return self._get("residue_names")

    def chain_ids(self):
        return self._get("chain_ids")

    def sequence(self):
        """One-letter codes of all residues ('?' for non-polymer)."""
        return "".join(self._get("letters"))

    def secondary_structure(self):
        """'H' helix, 'E' strand, 'C' coil per residue."""
        return "".join(self._get("ss"))

    def plddt(self):
        """B-factor of each residue's CA (pLDDT in predicted models);
        nan for residues without one."""
        return self._get("plddt")

    def ribbon_colors(self):
        return self._get("ribbon_colors")

    def set_ribbon_colors(self, colors):
        self._set("ribbon_colors", _encode(_rgba(colors, self.num_residues), np.uint8))

    # whole model
    def position(self):
        """3x4 float matrix: rotation | translation (model → scene)."""
        return self._get("position")

    def set_position(self, matrix):
        self._set("position", _encode(np.asarray(matrix)[:3, :4], np.float32))

    def pae(self):
        """(n,n) predicted aligned error (after `alphafold pae`), or None."""
        return self._get("pae") if self.has_pae else None

    def rmsd(self):
        """RMSD of the last matchmaker/align that moved this model, or None."""
        return _request({"op": "get", "model": self.id, "what": "rmsd"})["value"]


def models():
    """All open models, in id order."""
    return [Model(i) for i in _request({"op": "models"})]


def model(spec):
    """The model with id or spec `spec` ("#2", "2", "1.3")."""
    want = str(spec).lstrip("#")
    for m in models():
        if m.id == want:
            return m
    raise CommandError(f"no model #{want}")


def add_command(name, function, usage="", description=""):
    """Add a command (for plugins). `function(args)` gets the text after
    the command name; use run() inside it."""
    _commands[name] = (function, usage)
    _request({"op": "register", "name": name, "usage": usage or name,
              "description": description})
