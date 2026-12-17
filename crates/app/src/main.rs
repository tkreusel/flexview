//! flexview entry point.
//!
//! ```text
//! flexview [FILES...] [--cmd "commands"]... [--nogui]
//! ```
//! Files are opened first, then each `--cmd` runs in order. With `--nogui`
//! no window is created: the log is printed to stdout and the exit code is 1
//! if any command failed. That mode is how to exercise commands from a
//! terminal or script without a display.

mod app;
mod cluster_plot;
mod dialogs;
mod explorer;
mod history;
mod icons;
mod inspector;
mod layout;
mod menus;
mod models;
mod pae_plot;
mod palette;
mod plot;
mod saver;
mod sequence;
mod tabs;
mod theme;
mod viewport;
mod volume_panel;
mod widgets;

use flexview_cmd::{Level, Session, run_logged};

const HELP: &str = "\
flexview — molecular structure viewer

Usage: flexview [FILES...] [--cmd \"commands\"]... [--nogui] [--nostartup]

  FILES          structure files or globs to open (.pdb .ent .cif .mmcif) or .cxc scripts
  --cmd TEXT     commands to run after opening (';'-separated, repeatable)
  --nogui        run without a window, print the log, exit
  --nostartup    skip ~/.flexview/startup.cxc
  -h, --help     show this help
";

struct Cli {
    files: Vec<String>,
    commands: Vec<String>,
    nogui: bool,
    nostartup: bool,
}

fn parse_cli() -> Result<Cli, String> {
    let mut cli = Cli {
        files: Vec::new(),
        commands: Vec::new(),
        nogui: false,
        nostartup: false,
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--cmd" => cli.commands.push(args.next().ok_or("--cmd needs a value")?),
            "--nogui" => cli.nogui = true,
            "--nostartup" => cli.nostartup = true,
            "-h" | "--help" => {
                print!("{HELP}");
                std::process::exit(0);
            }
            _ if a.starts_with("--") => return Err(format!("unknown option {a}")),
            _ => cli.files.push(a),
        }
    }
    Ok(cli)
}

/// Commands equivalent to the command-line arguments.
/// Commands equivalent to the command line, after the user's startup
/// script (`~/.flexview/startup.cxc`, e.g. aliases and preferred looks).
fn startup_commands(cli: &Cli, config_dir: &std::path::Path) -> Vec<String> {
    let mut cmds = Vec::new();
    let script = config_dir.join("startup.cxc");
    if !cli.nostartup && script.is_file() {
        cmds.push(format!("open \"{}\"", script.display()));
    }
    if !cli.files.is_empty() {
        let quoted: Vec<String> = cli.files.iter().map(|f| format!("\"{f}\"")).collect();
        cmds.push(format!("open {}", quoted.join(" ")));
    }
    cmds.extend(cli.commands.iter().cloned());
    cmds
}

fn main() {
    let cli = match parse_cli() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("flexview: {e}\n\n{HELP}");
            std::process::exit(2);
        }
    };
    let mut session = Session::new();

    if cli.nogui {
        session.image_saver = Some(Box::new(saver::HeadlessSaver::default()));
        let [w, h] = saver::HEADLESS_SIZE;
        session.scene.camera.aspect = w as f32 / h as f32;
        let mut ok = true;
        for c in startup_commands(&cli, &session.config_dir) {
            ok &= run_logged(&mut session, &c);
        }
        for (level, text) in session.log.take_new() {
            match level {
                Level::Command => println!("> {text}"),
                Level::Info => println!("{text}"),
                Level::Warning => println!("warning: {text}"),
                Level::Error => println!("error: {text}"),
            }
        }
        std::process::exit(if ok { 0 } else { 1 });
    }

    let startup = startup_commands(&cli, &session.config_dir);
    // Without files or commands the window comes back to the last project folder.
    let restore_project = cli.files.is_empty() && cli.commands.is_empty();
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title("flexview")
        .with_inner_size([1280.0, 800.0])
        .with_maximized(true)
        .with_decorations(false)
        .with_min_inner_size([800.0, 520.0])
        .with_drag_and_drop(true);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(app::ICON_PNG) {
        viewport = viewport.with_icon(icon);
    }
    // FLEXVIEW_WINDOW_RECT="x,y,w,h": a window of that place and size instead of a
    // maximized one (tools/capture-window.ps1 puts it off screen for screenshots).
    if let Ok(v) = std::env::var("FLEXVIEW_WINDOW_RECT") {
        let n: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        if let [x, y, w, h] = n[..] {
            viewport = viewport
                .with_maximized(false)
                .with_position([x, y])
                .with_inner_size([w, h]);
        }
    }
    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    let result = eframe::run_native(
        "flexview",
        options,
        Box::new(move |cc| {
            Ok(Box::new(app::FlexviewApp::new(
                cc,
                session,
                startup,
                restore_project,
            )))
        }),
    );
    if let Err(e) = result {
        eprintln!("flexview: {e}");
        std::process::exit(1);
    }
}
