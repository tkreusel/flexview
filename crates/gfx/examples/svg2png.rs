//! Rasterize an SVG with resvg, to check `save x.svg` output without a
//! browser: `cargo run --release -p flexview-gfx --example svg2png in.svg out.png [width]`.

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: svg2png in.svg out.png [width]");
        std::process::exit(2);
    }
    let data = std::fs::read(&args[1]).expect("read svg");
    // System fonts, so `<text>` labels show.
    let mut options = resvg::usvg::Options::default();
    options.fontdb_mut().load_system_fonts();
    let tree = resvg::usvg::Tree::from_data(&data, &options).expect("parse svg");
    let size = tree.size();
    let width: f32 = args
        .get(3)
        .and_then(|w| w.parse().ok())
        .unwrap_or(size.width());
    let s = width / size.width();
    let (w, h) = (
        (size.width() * s).round() as u32,
        (size.height() * s).round() as u32,
    );
    let mut pixmap = resvg::tiny_skia::Pixmap::new(w, h).expect("pixmap");
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(s, s),
        &mut pixmap.as_mut(),
    );
    pixmap.save_png(&args[2]).expect("write png");
}
