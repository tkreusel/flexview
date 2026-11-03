//! Python scripting end to end, through a real interpreter (the conda
//! environment `flexview`, `$FLEXVIEW_PYTHON`, or `python`). Skipped with a
//! message when none can be started.

use std::path::PathBuf;

use flexview_cmd::{Session, run};
use flexview_core::ModelId;

fn testdata() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata")
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("flexview-py-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A session with 1a0m open and Python running, or None (skip).
fn session(tag: &str) -> Option<Session> {
    let mut s = Session::new();
    s.cwd = testdata();
    s.config_dir = temp_dir(tag);
    if let Err(e) = run(&mut s, "python") {
        eprintln!("skipping: no Python ({e})");
        return None;
    }
    run(&mut s, "open 1a0m.pdb").unwrap();
    Some(s)
}

#[test]
fn one_liners() {
    let Some(mut s) = session("lines") else {
        return;
    };
    assert!(s.log.text().contains("numpy"), "{}", s.log.text());
    // Expressions print; variables persist; semicolons stay Python's.
    run(&mut s, "py 6*7").unwrap();
    run(&mut s, "py x = 5; y = x + 1").unwrap();
    run(&mut s, "py print('y is', y)").unwrap();
    let log = s.log.text();
    assert!(log.contains("42"), "{log}");
    assert!(log.contains("y is 6"), "{log}");
    // The loop from the request: one command per model.
    run(&mut s, "open 1a0m.cif").unwrap();
    run(
        &mut s,
        r#"py for m in models(): run(f"color {m.spec} red")"#,
    )
    .unwrap();
    for id in [1, 2] {
        let st = &s.scene.get(ModelId::new(id)).unwrap().structure;
        assert_eq!(st.display.atom_color[0], [255, 0, 0, 255]);
    }
    // run() returns what the command logged.
    run(&mut s, r#"py t = run("info models #1"); print(t.upper())"#).unwrap();
    assert!(s.log.text().contains("#1 1A0M.PDB: 32 RESIDUES"));
}

#[test]
fn arrays() {
    let Some(mut s) = session("arrays") else {
        return;
    };
    let n = s.scene.get(ModelId::new(1)).unwrap().structure.atoms.len();
    run(
        &mut s,
        "py m = model(1); print(m.coords().shape, m.coords().dtype)",
    )
    .unwrap();
    assert!(s.log.text().contains(&format!("({n}, 3) float32")));
    run(
        &mut s,
        "py print(m.sequence()[:5], m.chain_ids()[0], m.residue_numbers()[:2])",
    )
    .unwrap();
    assert!(s.log.text().contains("GCCSD A [1 2]"), "{}", s.log.text());
    // Write data back: B-factors (then color by them), atom and ribbon colors.
    run(&mut s, "py m.set_bfactors(np.arange(m.num_atoms))").unwrap();
    let st = &s.scene.get(ModelId::new(1)).unwrap().structure;
    assert_eq!(st.atoms.bfactor[7], 7.0);
    run(
        &mut s,
        "py m.set_colors([0, 1.0, 0]); m.set_ribbon_colors([10, 20, 30, 255])",
    )
    .unwrap();
    let st = &s.scene.get(ModelId::new(1)).unwrap().structure;
    assert_eq!(st.display.atom_color[3], [0, 255, 0, 255]);
    assert_eq!(st.display.ribbon_color[0], [10, 20, 30, 255]);
    // Positions: a translation shows up in scene coordinates.
    run(
        &mut s,
        "py p = m.position(); p[:, 3] += 10; m.set_position(p)",
    )
    .unwrap();
    run(
        &mut s,
        "py print(round(float((m.scene_coords() - m.coords())[0, 0]), 3))",
    )
    .unwrap();
    assert!(s.log.text().contains("10.0"));
    run(
        &mut s,
        "select #1:1; py print('selected', int(model(1).selected().sum()))",
    )
    .unwrap();
    let count = s.scene.selection.atom_count();
    assert!(count > 0);
    assert!(
        s.log.text().contains(&format!("selected {count}")),
        "{}",
        s.log.text()
    );
    assert!(run(&mut s, "py model(1).set_colors([[1, 2, 3]] * 2)").is_err());
}

#[test]
fn scripts_errors_and_nesting() {
    let Some(mut s) = session("scripts") else {
        return;
    };
    let dir = temp_dir("scripts-files");
    std::fs::write(
        dir.join("count.py"),
        "import sys\nfrom flexview import run, models\n\
         print('args', sys.argv[1:])\nprint('models', len(models()))\n",
    )
    .unwrap();
    s.cwd = dir.clone();
    run(&mut s, "runscript count.py a b").unwrap();
    assert!(s.log.text().contains("args ['a', 'b']"));
    run(&mut s, "open count.py").unwrap();
    assert!(s.log.text().contains("args []"));

    let err = run(&mut s, "py x = = 1").unwrap_err().to_string();
    assert!(
        err.contains("SyntaxError") && !err.contains("During handling"),
        "{err}"
    );
    let err = run(&mut s, "py 1/0").unwrap_err().to_string();
    assert!(err.contains("ZeroDivisionError"), "{err}");
    assert!(
        !err.contains("flexview.py"),
        "internal frames hidden: {err}"
    );
    let err = run(&mut s, r#"py run("nonsense #1")"#)
        .unwrap_err()
        .to_string();
    assert!(err.contains("unknown command"), "{err}");
    // A failing command can be caught in Python.
    run(
        &mut s,
        r#"py exec("try:\n    run('nonsense')\nexcept CommandError as e:\n    print('caught', e)")"#,
    )
    .unwrap();
    assert!(s.log.text().contains("caught unknown command"));
    // Nested: Python runs a command that runs Python.
    run(&mut s, r#"py run("py print('inner')"); print('outer')"#).unwrap();
    let log = s.log.text();
    let (inner, outer) = (log.rfind("inner").unwrap(), log.rfind("outer").unwrap());
    assert!(inner < outer);
    // for loops and Python together.
    run(&mut s, "for i in 1-3: py print('i =', {i} * 10)").unwrap();
    assert!(s.log.text().contains("i = 30"));
    // The interpreter survives errors; restart gives a fresh namespace.
    run(&mut s, "py z = 1").unwrap();
    run(&mut s, "python restart").unwrap();
    assert!(run(&mut s, "py z").is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn plugins_add_commands() {
    let Some(mut s) = session("plugins") else {
        return;
    };
    let plugins = s.config_dir.join("plugins");
    std::fs::create_dir_all(&plugins).unwrap();
    std::fs::write(
        plugins.join("hello.py"),
        "def register(api):\n\
         \x20   def hello(args):\n\
         \x20       api.log('hello ' + args)\n\
         \x20       api.run('color #1 blue')\n\
         \x20   api.add_command('hello', hello, usage='hello name', description='greet')\n",
    )
    .unwrap();
    // Unknown command → plugins load → the command runs.
    run(&mut s, "hello big world").unwrap();
    assert!(s.log.text().contains("hello big world"));
    let st = &s.scene.get(ModelId::new(1)).unwrap().structure;
    assert_eq!(st.display.atom_color[0], [0, 0, 255, 255]);
    run(&mut s, "help hello; python plugins").unwrap();
    assert!(s.log.text().contains("Usage: hello name"));
    assert!(matches!(
        run(&mut s, "nosuchcommand"),
        Err(flexview_cmd::CmdError::UnknownCommand(_))
    ));
}
