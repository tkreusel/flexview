//! Python scripting through a helper process.
//!
//! flexview does not link Python: it starts the configured interpreter on
//! first use and talks to it over stdin/stdout, one JSON message per line
//! (`flexview.py` is the other end). So flexview starts without Python,
//! the environment can change without rebuilding, and a crashed script
//! does not take the session down. Arrays travel as base64 (a 100k-atom
//! structure's coordinates are 1.2 MB, a few ms).
//!
//! Requests nest: a script's `run("py …")` makes flexview send a new
//! `exec` while the script waits for its reply, and both sides serve the
//! inner exchange first.

use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use flexview_core::ModelId;
use flexview_core::structure::NONE;
use serde_json::{Value, json};

use crate::{CmdError, Session};

const MODULE: &str = include_str!("flexview.py");

/// A command added by a plugin (`flexview.add_command`).
#[derive(Clone, Debug)]
pub struct PluginCommand {
    pub usage: String,
    pub description: String,
}

pub struct Bridge {
    child: RefCell<Child>,
    input: RefCell<ChildStdin>,
    output: RefCell<BufReader<ChildStdout>>,
    stderr: Arc<Mutex<String>>,
    pub executable: String,
    pub version: String,
    pub numpy: Option<String>,
}

impl Drop for Bridge {
    fn drop(&mut self) {
        let _ = self.child.borrow_mut().kill();
        let _ = self.child.borrow_mut().wait();
    }
}

fn failed(msg: impl Into<String>) -> CmdError {
    CmdError::Failed(msg.into())
}

impl Bridge {
    fn send(&self, msg: &Value) -> Result<(), CmdError> {
        let mut line = serde_json::to_vec(msg).map_err(|e| failed(e.to_string()))?;
        line.push(b'\n');
        let mut input = self.input.borrow_mut();
        input
            .write_all(&line)
            .and_then(|_| input.flush())
            .map_err(|_| self.died())
    }

    fn recv(&self) -> Result<Value, CmdError> {
        let mut line = String::new();
        let n = self
            .output
            .borrow_mut()
            .read_line(&mut line)
            .map_err(|_| self.died())?;
        if n == 0 {
            return Err(self.died());
        }
        serde_json::from_str(&line).map_err(|e| failed(format!("bad message from Python: {e}")))
    }

    fn alive(&self) -> bool {
        matches!(self.child.borrow_mut().try_wait(), Ok(None))
    }

    fn died(&self) -> CmdError {
        // Give the stderr reader a moment to collect the last words.
        std::thread::sleep(std::time::Duration::from_millis(50));
        let err = self
            .stderr
            .lock()
            .map(|e| e.trim().to_string())
            .unwrap_or_default();
        if err.is_empty() {
            failed("Python stopped unexpectedly")
        } else {
            failed(format!("Python stopped unexpectedly:\n{err}"))
        }
    }
}

/// The interpreter to use: `$FLEXVIEW_PYTHON`, the path in
/// `<config>/python.txt` (`python use`), the conda environment `flexview`,
/// else `python` on PATH.
pub fn find_python(config_dir: &Path) -> PathBuf {
    if let Some(p) = std::env::var_os("FLEXVIEW_PYTHON") {
        return PathBuf::from(p);
    }
    if let Ok(text) = std::fs::read_to_string(config_dir.join("python.txt")) {
        if let Some(line) = text.lines().map(str::trim).find(|l| !l.is_empty()) {
            return PathBuf::from(line);
        }
    }
    let exe = if cfg!(windows) {
        "python.exe"
    } else {
        "bin/python"
    };
    let mut roots: Vec<PathBuf> = Vec::new();
    // The conda in use, then the usual install folders.
    if let Some(conda) = std::env::var_os("CONDA_EXE") {
        let conda = PathBuf::from(conda);
        if let Some(root) = conda.parent().and_then(Path::parent) {
            roots.push(root.to_path_buf());
        }
    }
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);
    for name in [
        "miniconda3",
        "anaconda3",
        "miniforge3",
        "mambaforge",
        "micromamba",
    ] {
        if let Some(h) = &home {
            roots.push(h.join(name));
        }
        if cfg!(windows) {
            roots.push(PathBuf::from("C:\\ProgramData").join(name));
        } else {
            roots.push(PathBuf::from("/opt").join(name));
        }
    }
    roots
        .into_iter()
        .map(|r| r.join("envs").join("flexview").join(exe))
        .find(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from(if cfg!(windows) { "python" } else { "python3" }))
}

/// Write `flexview.py` to a folder named by its content hash (shared by
/// all flexview processes with the same version of the module).
fn module_dir() -> Result<PathBuf, CmdError> {
    let mut h = DefaultHasher::new();
    MODULE.hash(&mut h);
    let dir = std::env::temp_dir().join(format!("flexview-py-{:016x}", h.finish()));
    let file = dir.join("flexview.py");
    if std::fs::read_to_string(&file).ok().as_deref() != Some(MODULE) {
        std::fs::create_dir_all(&dir).map_err(|e| failed(e.to_string()))?;
        let tmp = dir.join(format!("flexview.{}.tmp", std::process::id()));
        std::fs::write(&tmp, MODULE).map_err(|e| failed(e.to_string()))?;
        std::fs::rename(&tmp, &file).map_err(|e| failed(e.to_string()))?;
    }
    Ok(dir)
}

fn start(python: &Path) -> Result<Bridge, CmdError> {
    let dir = module_dir()?;
    let boot = format!(
        "import sys; sys.path.insert(0, {dir:?}); import flexview; flexview._main()",
        dir = dir.to_string_lossy()
    );
    let mut cmd = Command::new(python);
    cmd.args(["-u", "-X", "utf8", "-c", &boot])
        .env("PYTHONIOENCODING", "utf-8")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().map_err(|e| {
        failed(format!(
            "cannot start Python \"{}\" ({e}). Create the environment with \
             `conda create -n flexview python numpy`, or choose one with \
             `python use path/to/python`",
            python.display()
        ))
    })?;
    let stderr = Arc::new(Mutex::new(String::new()));
    if let Some(err) = child.stderr.take() {
        let sink = stderr.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                if let Ok(mut s) = sink.lock() {
                    s.push_str(&line);
                    s.push('\n');
                }
            }
        });
    }
    let mut bridge = Bridge {
        input: RefCell::new(child.stdin.take().expect("piped stdin")),
        output: RefCell::new(BufReader::new(child.stdout.take().expect("piped stdout"))),
        child: RefCell::new(child),
        stderr,
        executable: python.display().to_string(),
        version: String::new(),
        numpy: None,
    };
    let hello = bridge.recv()?;
    if hello["op"] != "hello" {
        return Err(failed("Python did not start the flexview module"));
    }
    bridge.version = hello["version"].as_str().unwrap_or("?").to_string();
    if let Some(exe) = hello["executable"].as_str() {
        bridge.executable = exe.to_string();
    }
    bridge.numpy = hello["numpy"].as_str().map(str::to_string);
    Ok(bridge)
}

/// The running interpreter, started (or restarted) as needed.
pub fn bridge(s: &mut Session) -> Result<Rc<Bridge>, CmdError> {
    if let Some(b) = &s.python {
        if b.alive() {
            return Ok(b.clone());
        }
    }
    let python = s
        .python_path
        .clone()
        .unwrap_or_else(|| find_python(&s.config_dir));
    let b = Rc::new(start(&python)?);
    s.python = Some(b.clone());
    Ok(b)
}

/// Send a request (exec, call, plugins) and serve the script's requests
/// until it is done.
fn exchange(s: &mut Session, mut msg: Value) -> Result<(), CmdError> {
    let b = bridge(s)?;
    msg["cwd"] = json!(s.cwd.to_string_lossy());
    b.send(&msg)?;
    loop {
        let m = match b.recv() {
            Ok(m) => m,
            Err(e) => {
                s.python = None;
                return Err(e);
            }
        };
        let op = m["op"].as_str().unwrap_or("");
        let reply = match op {
            "done" => {
                return match m["error"].as_str() {
                    Some(e) => Err(failed(e.to_string())),
                    None => Ok(()),
                };
            }
            "log" => {
                let text = m["text"].as_str().unwrap_or("").to_string();
                match m["level"].as_str() {
                    Some("warn") => s.log.warn(text),
                    _ => s.log.info(text),
                }
                continue;
            }
            "run" => serve_run(s, &m),
            "models" => Ok(models(s)),
            "get" => get(s, &m),
            "set" => set(s, &m).map(|()| Value::Null),
            "register" => {
                let name = m["name"].as_str().unwrap_or("").to_string();
                if name.is_empty() || crate::commands::find(&name).is_some() {
                    Err(format!(
                        "cannot add command \"{name}\": name taken or empty"
                    ))
                } else {
                    s.plugin_commands.insert(
                        name,
                        PluginCommand {
                            usage: m["usage"].as_str().unwrap_or("").to_string(),
                            description: m["description"].as_str().unwrap_or("").to_string(),
                        },
                    );
                    Ok(Value::Null)
                }
            }
            other => Err(format!("unknown request \"{other}\"")),
        };
        let answer = match reply {
            Ok(v) => json!({ "reply": v }),
            Err(e) => json!({ "error": e }),
        };
        b.send(&answer)?;
    }
}

/// `run(command)` from Python: run it (echoed like script lines) and
/// return what it logged.
fn serve_run(s: &mut Session, m: &Value) -> Result<Value, String> {
    let command = m["command"].as_str().unwrap_or("");
    if m["log"].as_bool().unwrap_or(true) {
        s.log.command(command);
    }
    let start = s.log.entries().len();
    crate::run(s, command).map_err(|e| e.to_string())?;
    let text: Vec<&str> = s.log.entries()[start..]
        .iter()
        .map(|(_, t)| t.as_str())
        .collect();
    Ok(json!(text.join("\n")))
}

fn model_id(text: &str) -> Option<ModelId> {
    let text = text.trim_start_matches('#');
    match text.split_once('.') {
        Some((t, sub)) => Some(ModelId::sub(t.parse().ok()?, sub.parse().ok()?)),
        None => Some(ModelId::new(text.parse().ok()?)),
    }
}

fn id_text(id: ModelId) -> String {
    id.to_string()[1..].to_string()
}

fn models(s: &Session) -> Value {
    Value::Array(
        s.scene
            .models()
            .iter()
            .map(|m| {
                json!({
                    "id": id_text(m.id),
                    "name": m.structure.name,
                    "file": m.source.as_ref().map(|src| src.path.to_string_lossy()),
                    "shown": m.shown,
                    "atoms": m.structure.atoms.len(),
                    "residues": m.structure.residues.len(),
                    "pae": m.pae.is_some(),
                })
            })
            .collect(),
    )
}

/// A numeric array for numpy: dtype, shape, little-endian bytes as base64.
fn array(dtype: &str, shape: &[usize], bytes: &[u8]) -> Value {
    json!({ "dtype": dtype, "shape": shape, "b64": base64_encode(bytes) })
}

fn f32s(values: impl Iterator<Item = f32>) -> Vec<u8> {
    values.flat_map(f32::to_le_bytes).collect()
}

fn get(s: &Session, m: &Value) -> Result<Value, String> {
    let id = model_id(m["model"].as_str().unwrap_or("")).ok_or("bad model id")?;
    let model = s
        .scene
        .get(id)
        .ok_or_else(|| format!("no model #{}", id_text(id)))?;
    let st = &model.structure;
    let (n, r) = (st.atoms.len(), st.residues.len());
    let list = |items: Vec<String>| json!({ "list": items });
    Ok(match m["what"].as_str().unwrap_or("") {
        "coords" => array(
            "<f4",
            &[n, 3],
            &f32s(st.atoms.coord.iter().flat_map(|c| c.to_array())),
        ),
        "scene_coords" => array(
            "<f4",
            &[n, 3],
            &f32s(
                st.atoms
                    .coord
                    .iter()
                    .flat_map(|c| model.position.transform_point3(*c).to_array()),
            ),
        ),
        "bfactors" => array("<f4", &[n], &f32s(st.atoms.bfactor.iter().copied())),
        "atom_names" => list(
            st.atoms
                .name
                .iter()
                .map(|x| x.as_str().to_string())
                .collect(),
        ),
        "elements" => list(
            st.atoms
                .element
                .iter()
                .map(|e| e.symbol().to_string())
                .collect(),
        ),
        "atom_residues" => {
            let bytes: Vec<u8> = st
                .atoms
                .residue
                .iter()
                .flat_map(|x| x.to_le_bytes())
                .collect();
            array("<u4", &[n], &bytes)
        }
        "colors" => array("|u1", &[n, 4], &st.display.atom_color.concat()),
        "selected" => {
            let bytes: Vec<u8> = match s.scene.selection.mask(id) {
                Some(mask) => mask.iter().map(|&b| b as u8).collect(),
                None => vec![0; n],
            };
            array("|b1", &[n], &bytes)
        }
        "residue_numbers" => {
            let bytes: Vec<u8> = st
                .residues
                .number
                .iter()
                .flat_map(|x| x.to_le_bytes())
                .collect();
            array("<i4", &[r], &bytes)
        }
        "residue_names" => list(
            st.residues
                .name
                .iter()
                .map(|x| x.as_str().to_string())
                .collect(),
        ),
        "chain_ids" => list(
            st.residues
                .chain
                .iter()
                .map(|&c| st.chains.id[c as usize].as_str().trim().to_string())
                .collect(),
        ),
        "letters" => list(
            (0..r)
                .map(|i| (st.residues.letter(i) as char).to_string())
                .collect(),
        ),
        "ss" => list(
            st.residues
                .ss
                .iter()
                .map(|ss| {
                    match ss {
                        flexview_core::SecStruct::Helix => "H",
                        flexview_core::SecStruct::Strand => "E",
                        flexview_core::SecStruct::Coil => "C",
                    }
                    .to_string()
                })
                .collect(),
        ),
        "plddt" => array(
            "<f4",
            &[r],
            &f32s(st.residues.principal.iter().map(|&p| {
                if p == NONE {
                    f32::NAN
                } else {
                    st.atoms.bfactor[p as usize]
                }
            })),
        ),
        "ribbon_colors" => array("|u1", &[r, 4], &st.display.ribbon_color.concat()),
        "position" => {
            let cols = model.position.to_cols_array(); // 4 columns of 3
            let rows = (0..3).flat_map(|i| (0..4).map(move |j| cols[j * 3 + i]));
            array("<f4", &[3, 4], &f32s(rows))
        }
        "pae" => {
            let pae = model
                .pae
                .as_ref()
                .ok_or("no PAE (run alphafold pae first)")?;
            array("<f4", &[pae.n, pae.n], &f32s(pae.values.iter().copied()))
        }
        "rmsd" => json!({ "value": model.rmsd.map(|(_, v)| v) }),
        other => return Err(format!("unknown data \"{other}\"")),
    })
}

fn set(s: &mut Session, m: &Value) -> Result<(), String> {
    let id = model_id(m["model"].as_str().unwrap_or("")).ok_or("bad model id")?;
    let bytes = base64_decode(m["b64"].as_str().unwrap_or("")).ok_or("bad array data")?;
    let what = m["what"].as_str().unwrap_or("");
    let (n, r) = {
        let st = &s.scene.get(id).ok_or("no such model")?.structure;
        (st.atoms.len(), st.residues.len())
    };
    let expect = |len: usize| -> Result<(), String> {
        if bytes.len() == len {
            Ok(())
        } else {
            Err(format!("{what}: expected {len} bytes, got {}", bytes.len()))
        }
    };
    let rgba = |b: &[u8]| -> Vec<[u8; 4]> {
        b.chunks_exact(4)
            .map(|c| [c[0], c[1], c[2], c[3]])
            .collect()
    };
    let floats: Vec<f32> = bytes
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    match what {
        "colors" => {
            expect(n * 4)?;
            s.scene
                .get_mut(id)
                .ok_or("no such model")?
                .structure
                .display
                .atom_color = rgba(&bytes);
        }
        "ribbon_colors" => {
            expect(r * 4)?;
            s.scene
                .get_mut(id)
                .ok_or("no such model")?
                .structure
                .display
                .ribbon_color = rgba(&bytes);
        }
        "bfactors" => {
            expect(n * 4)?;
            s.scene
                .get_mut(id)
                .ok_or("no such model")?
                .structure
                .atoms
                .bfactor = floats;
        }
        "position" => {
            expect(12 * 4)?;
            let f = &floats;
            let cols = [
                f[0], f[4], f[8], f[1], f[5], f[9], f[2], f[6], f[10], f[3], f[7], f[11],
            ];
            s.scene
                .set_position(id, flexview_core::glam::Affine3A::from_cols_array(&cols));
        }
        other => return Err(format!("cannot set \"{other}\"")),
    }
    Ok(())
}

/// `py code`: run one line of Python (the rest of the command line).
/// Variables persist between lines; an expression's value is printed.
pub fn py_line(s: &mut Session, text: &str) -> Result<(), CmdError> {
    let code = text.trim_start()[2..].trim();
    if code.is_empty() {
        return Err(CmdError::Usage(
            "no Python code given\nUsage: py code".into(),
        ));
    }
    exchange(s, json!({ "op": "exec", "mode": "line", "code": code }))
}

/// Run a Python file with `args` in `sys.argv`.
pub fn run_file(s: &mut Session, path: &Path, args: &[String]) -> Result<(), CmdError> {
    let code =
        std::fs::read_to_string(path).map_err(|e| failed(format!("{}: {e}", path.display())))?;
    exchange(
        s,
        json!({
            "op": "exec",
            "mode": "script",
            "code": code,
            "filename": path.to_string_lossy(),
            "args": args,
        }),
    )
}

fn plugin_files(s: &Session) -> Vec<PathBuf> {
    let Ok(dir) = std::fs::read_dir(s.config_dir.join("plugins")) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = dir
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("py")))
        .collect();
    files.sort();
    files
}

/// Load the plugins (once per Python process). Returns false if there are
/// none, without starting Python.
pub fn load_plugins(s: &mut Session) -> Result<bool, CmdError> {
    let files = plugin_files(s);
    if files.is_empty() {
        return Ok(false);
    }
    let started = s.python.as_ref().is_some_and(|b| b.alive());
    if s.plugins_loaded && started {
        return Ok(true);
    }
    s.plugin_commands.clear();
    s.plugins_loaded = true;
    let paths: Vec<String> = files.iter().map(|p| p.to_string_lossy().into()).collect();
    exchange(s, json!({ "op": "plugins", "paths": paths }))?;
    Ok(true)
}

/// A command that is not built in: a plugin's, loading plugins first.
pub fn plugin_command(s: &mut Session, name: &str, args: &str) -> Result<(), CmdError> {
    let unknown = || CmdError::UnknownCommand(name.to_string());
    if !s.plugin_commands.contains_key(name) && !load_plugins(s)? {
        return Err(unknown());
    }
    if !s.plugin_commands.contains_key(name) {
        return Err(unknown());
    }
    exchange(s, json!({ "op": "call", "name": name, "args": args }))
}

/// `python [info]`, `python restart`, `python plugins`, `python use path`.
pub fn python(s: &mut Session, a: &mut crate::args::Args) -> Result<(), CmdError> {
    match a.take().as_deref() {
        None | Some("info") => {
            a.finish()?;
            let b = bridge(s)?;
            let numpy = b
                .numpy
                .as_deref()
                .map_or("not installed".to_string(), |v| v.to_string());
            s.log.info(format!(
                "Python {} ({}), numpy {numpy}",
                b.version, b.executable
            ));
        }
        Some("restart") => {
            a.finish()?;
            s.python = None;
            s.plugins_loaded = false;
            s.plugin_commands.clear();
            let b = bridge(s)?;
            s.log.info(format!("Restarted Python {}", b.version));
        }
        Some("plugins") => {
            a.finish()?;
            s.plugins_loaded = false;
            if !load_plugins(s)? {
                s.log.info(format!(
                    "No plugins in {}",
                    s.config_dir.join("plugins").display()
                ));
                return Ok(());
            }
            let lines: Vec<String> = s
                .plugin_commands
                .iter()
                .map(|(n, c)| format!("{n:<12} {}", c.description))
                .collect();
            s.log.info(if lines.is_empty() {
                "Plugins loaded; they added no commands".to_string()
            } else {
                format!("Plugin commands:\n{}", lines.join("\n"))
            });
        }
        Some("use") => {
            let path = a
                .take()
                .ok_or_else(|| CmdError::Usage("give the path of a python executable".into()))?;
            a.finish()?;
            let path = s.resolve_path(&path);
            let b = start(&path)?;
            std::fs::create_dir_all(&s.config_dir).map_err(|e| failed(e.to_string()))?;
            std::fs::write(
                s.config_dir.join("python.txt"),
                path.to_string_lossy().as_bytes(),
            )
            .map_err(|e| failed(e.to_string()))?;
            s.log.info(format!(
                "Using Python {} ({}) from now on",
                b.version, b.executable
            ));
            s.python = Some(Rc::new(b));
            s.plugins_loaded = false;
            s.plugin_commands.clear();
        }
        Some(other) => {
            return Err(CmdError::Usage(format!("unknown option \"{other}\"")));
        }
    }
    Ok(())
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let v = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        for k in 0..4 {
            if k <= chunk.len() {
                out.push(B64[(v >> (18 - 6 * k) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut lookup = [255u8; 256];
    for (i, &c) in B64.iter().enumerate() {
        lookup[c as usize] = i as u8;
    }
    let bytes = text.trim_end_matches('=').as_bytes();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for chunk in bytes.chunks(4) {
        let mut v = 0u32;
        for (k, &c) in chunk.iter().enumerate() {
            let d = lookup[c as usize];
            if d == 255 {
                return None;
            }
            v |= (d as u32) << (18 - 6 * k);
        }
        let n = chunk.len() * 6 / 8;
        out.extend_from_slice(&v.to_be_bytes()[1..1 + n]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trip() {
        for data in [&b""[..], b"f", b"fo", b"foo", b"foob", b"fooba", b"foobar"] {
            let e = base64_encode(data);
            assert_eq!(base64_decode(&e).unwrap(), data);
        }
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert!(base64_decode("Zm9v!").is_none());
    }

    #[test]
    fn model_ids() {
        assert_eq!(model_id("#2"), Some(ModelId::new(2)));
        assert_eq!(model_id("1.3"), Some(ModelId::sub(1, 3)));
        assert_eq!(model_id("x"), None);
    }
}
