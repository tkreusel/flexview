//! `save x.svg` argument handling (the rendering itself is tested in gfx).

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use flexview_cmd::{ImageRequest, ImageSaver, Session, SvgRequest, SvgStyle, run};
use flexview_core::Scene;

#[derive(Clone, Default)]
struct Recorder(Rc<RefCell<Vec<SvgRequest>>>);

impl ImageSaver for Recorder {
    fn save_image(&mut self, _: &Scene, _: &Path, _: &ImageRequest) -> Result<(), String> {
        Ok(())
    }

    fn save_svg(&mut self, _: &Scene, path: &Path, req: &SvgRequest) -> Result<String, String> {
        self.0.borrow_mut().push(req.clone());
        Ok(format!("Saved {}", path.display()))
    }
}

fn session() -> (Session, Recorder) {
    let mut s = Session::new();
    s.cwd = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
    s.settings = Default::default(); // not the user's `set imageDir`
    let rec = Recorder::default();
    s.image_saver = Some(Box::new(rec.clone()));
    (s, rec)
}

#[test]
fn save_svg_options() {
    let (mut s, rec) = session();
    run(&mut s, "save fig.svg").unwrap();
    run(
        &mut s,
        "save fig.SVG width 800 bands 4 style FLAT traceScale 2 transparentBackground false",
    )
    .unwrap();
    let reqs = rec.0.borrow();
    assert_eq!(
        reqs[0],
        SvgRequest {
            image: ImageRequest {
                width: None,
                height: None,
                supersample: 3
            },
            trace_scale: 3,
            bands: 3,
            style: SvgStyle::Banded,
            transparent_background: true,
        }
    );
    assert_eq!(reqs[1].image.width, Some(800));
    assert_eq!(reqs[1].bands, 4);
    assert_eq!(reqs[1].trace_scale, 2);
    assert_eq!(reqs[1].style, SvgStyle::Flat);
    assert!(!reqs[1].transparent_background);
    drop(reqs);
    // Raster is opaque by default and cannot be made transparent.
    run(&mut s, "save fig.svg style raster").unwrap();
    assert!(!rec.0.borrow()[2].transparent_background);
    // The summary goes to the log.
    assert!(s.log.text().contains("fig.svg"));
}

#[test]
fn save_svg_rejects_bad_options() {
    let (mut s, rec) = session();
    for bad in [
        "save fig.svg style shiny",
        "save fig.svg bands 0",
        "save fig.svg traceScale 9",
        "save fig.png bands 3",
        "save fig.svg style raster transparentBackground true",
    ] {
        assert!(run(&mut s, bad).is_err(), "{bad}");
    }
    assert!(rec.0.borrow().is_empty());
}
