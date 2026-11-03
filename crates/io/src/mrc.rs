//! MRC / CCP4 density maps (`.mrc .map .ccp4 .mrcs`, optionally `.gz`).
//!
//! The 1024-byte header gives the grid size, value type, cell size and
//! sampling (voxel size = cell / sampling), the axis order of the stored
//! data (MAPC/MAPR/MAPS) and the origin (MRC2000 origin words, else the
//! start indices × voxel size, as ChimeraX does). Data are converted to
//! f32 and reordered so x varies fastest. Non-orthogonal cells are read as
//! orthogonal (with a warning).

use std::io::{Read, Write};
use std::path::Path;

use flexview_core::glam::Vec3;
use flexview_core::volume::Grid;

use crate::IoError;

/// A map read from a file, plus non-fatal problems for the log.
pub struct MapFile {
    pub grid: Grid,
    pub warnings: Vec<String>,
}

pub fn is_map_path(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let name = name.strip_suffix(".gz").unwrap_or(&name);
    [".mrc", ".map", ".ccp4", ".mrcs"]
        .iter()
        .any(|e| name.ends_with(e))
}

fn bad(msg: impl Into<String>) -> IoError {
    IoError::Parse {
        line: 0,
        msg: msg.into(),
    }
}

pub fn read_map(path: &Path) -> Result<MapFile, IoError> {
    let raw = std::fs::read(path)?;
    let bytes = if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("gz"))
    {
        let mut out = Vec::new();
        flate2::read::MultiGzDecoder::new(&raw[..]).read_to_end(&mut out)?;
        out
    } else {
        raw
    };
    parse_map(&bytes)
}

pub fn parse_map(bytes: &[u8]) -> Result<MapFile, IoError> {
    if bytes.len() < 1024 {
        return Err(bad("file too short for an MRC header"));
    }
    // Byte order: machine stamp, else whichever makes the mode sensible.
    let stamp = &bytes[212..214];
    let little = match stamp {
        [0x44, 0x41] | [0x44, 0x44] => true,
        [0x11, 0x11] => false,
        _ => i32::from_le_bytes(bytes[12..16].try_into().expect("4 bytes")) as u32 <= 16,
    };
    let word = |n: usize| -> [u8; 4] {
        let b: [u8; 4] = bytes[n * 4..n * 4 + 4].try_into().expect("4 bytes");
        b
    };
    let int = |n: usize| {
        let b = word(n);
        if little {
            i32::from_le_bytes(b)
        } else {
            i32::from_be_bytes(b)
        }
    };
    let float = |n: usize| {
        let b = word(n);
        if little {
            f32::from_le_bytes(b)
        } else {
            f32::from_be_bytes(b)
        }
    };
    let n = [int(0), int(1), int(2)];
    if n.iter().any(|&v| v <= 0 || v > 100_000) {
        return Err(bad(format!("bad grid size {},{},{}", n[0], n[1], n[2])));
    }
    let n = n.map(|v| v as usize);
    let mode = int(3);
    let (value_type, size): (&'static str, usize) = match mode {
        0 => ("int8", 1),
        1 => ("int16", 2),
        2 => ("float32", 4),
        6 => ("uint16", 2),
        12 => ("float16", 2),
        3 | 4 => return Err(bad("complex-valued maps are not supported")),
        m => return Err(bad(format!("unknown MRC mode {m}"))),
    };
    let start = [int(4), int(5), int(6)];
    let sampling = [int(7), int(8), int(9)];
    let cell = Vec3::new(float(10), float(11), float(12));
    let angles = [float(13), float(14), float(15)];
    let axes = [int(16), int(17), int(18)];
    let ext = int(23).max(0) as usize;
    let origin_words = Vec3::new(float(49), float(50), float(51));

    let mut warnings = Vec::new();
    // Axis order: which of x, y, z (1, 2, 3) columns, rows, sections run along.
    let axes = if axes.iter().all(|a| (1..=3).contains(a))
        && axes[0] != axes[1]
        && axes[1] != axes[2]
        && axes[0] != axes[2]
    {
        axes.map(|a| a as usize - 1)
    } else {
        warnings.push(format!("bad axis order {axes:?}, assuming x, y, z"));
        [0, 1, 2]
    };
    if angles
        .iter()
        .any(|&a| a.is_finite() && a != 0.0 && (a - 90.0).abs() > 0.01)
    {
        warnings.push(format!(
            "cell angles {},{},{} are not 90°: shown as an orthogonal grid",
            angles[0], angles[1], angles[2]
        ));
    }
    let mut size_xyz = [0usize; 3];
    let mut start_xyz = [0i32; 3];
    for (k, &a) in axes.iter().enumerate() {
        size_xyz[a] = n[k];
        start_xyz[a] = start[k];
    }
    let step = Vec3::from_array(std::array::from_fn(|a| {
        let m = if sampling[a] > 0 {
            sampling[a] as f32
        } else {
            size_xyz[a] as f32
        };
        let c = cell[a];
        if c > 0.0 && c.is_finite() { c / m } else { 1.0 }
    }));
    // ChimeraX: the MRC2000 origin if set, else start index × voxel size.
    let origin = if origin_words.is_finite() && origin_words != Vec3::ZERO {
        origin_words
    } else {
        Vec3::new(
            start_xyz[0] as f32,
            start_xyz[1] as f32,
            start_xyz[2] as f32,
        ) * step
    };

    let count = n[0] * n[1] * n[2];
    let offset = 1024 + ext;
    let need = offset + count * size;
    if bytes.len() < need {
        return Err(bad(format!(
            "file has {} data bytes, {} expected for a {}×{}×{} {value_type} grid",
            bytes.len().saturating_sub(offset),
            count * size,
            n[0],
            n[1],
            n[2]
        )));
    }
    let raw = &bytes[offset..need];
    let values: Vec<f32> = match mode {
        0 => raw.iter().map(|&b| b as i8 as f32).collect(),
        2 => raw
            .chunks_exact(4)
            .map(|c| {
                let b = [c[0], c[1], c[2], c[3]];
                if little {
                    f32::from_le_bytes(b)
                } else {
                    f32::from_be_bytes(b)
                }
            })
            .collect(),
        _ => raw
            .chunks_exact(2)
            .map(|c| {
                let b = [c[0], c[1]];
                let u = if little {
                    u16::from_le_bytes(b)
                } else {
                    u16::from_be_bytes(b)
                };
                match mode {
                    1 => u as i16 as f32,
                    6 => u as f32,
                    _ => f16_to_f32(u),
                }
            })
            .collect(),
    };
    // Reorder to x fastest if the file stores another axis first.
    let data = if axes == [0, 1, 2] {
        values
    } else {
        let mut data = vec![0f32; count];
        let [sx, sy, _] = size_xyz;
        let mut idx = 0;
        for s in 0..n[2] {
            for r in 0..n[1] {
                for c in 0..n[0] {
                    let mut xyz = [0usize; 3];
                    xyz[axes[0]] = c;
                    xyz[axes[1]] = r;
                    xyz[axes[2]] = s;
                    data[xyz[0] + sx * (xyz[1] + sy * xyz[2])] = values[idx];
                    idx += 1;
                }
            }
        }
        data
    };
    let mut grid = Grid::new(size_xyz, data, origin, step);
    grid.value_type = value_type;
    Ok(MapFile { grid, warnings })
}

fn f16_to_f32(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = ((h >> 10) & 0x1f) as i32;
    let frac = (h & 0x3ff) as f32;
    match exp {
        0 => sign * frac * 2f32.powi(-24),
        31 if frac == 0.0 => sign * f32::INFINITY,
        31 => f32::NAN,
        e => sign * (1.0 + frac / 1024.0) * 2f32.powi(e - 15),
    }
}

/// Write a float32 MRC2014 map (x fastest, origin in the origin words).
pub fn write_map(path: &Path, grid: &Grid) -> Result<(), IoError> {
    let mut h = vec![0u8; 1024];
    let mut put_i = |n: usize, v: i32| h[n * 4..n * 4 + 4].copy_from_slice(&v.to_le_bytes());
    let [nx, ny, nz] = grid.size.map(|v| v as i32);
    for (k, v) in [nx, ny, nz, 2, 0, 0, 0, nx, ny, nz].into_iter().enumerate() {
        put_i(k, v);
    }
    put_i(16, 1);
    put_i(17, 2);
    put_i(18, 3);
    put_i(27, 20140);
    let mut put_f = |n: usize, v: f32| h[n * 4..n * 4 + 4].copy_from_slice(&v.to_le_bytes());
    let cell = grid.step * Vec3::new(nx as f32, ny as f32, nz as f32);
    for (k, v) in cell.to_array().into_iter().enumerate() {
        put_f(10 + k, v);
    }
    for k in 13..16 {
        put_f(k, 90.0);
    }
    let (lo, hi, mean) = grid.data.iter().fold(
        (f32::INFINITY, f32::NEG_INFINITY, 0f64),
        |(lo, hi, s), &v| (lo.min(v), hi.max(v), s + v as f64),
    );
    put_f(19, lo);
    put_f(20, hi);
    put_f(21, (mean / grid.data.len().max(1) as f64) as f32);
    for (k, v) in grid.origin.to_array().into_iter().enumerate() {
        put_f(49 + k, v);
    }
    h[208..212].copy_from_slice(b"MAP ");
    h[212..216].copy_from_slice(&[0x44, 0x44, 0, 0]);
    let mut out = std::io::BufWriter::new(std::fs::File::create(path)?);
    out.write_all(&h)?;
    for v in &grid.data {
        out.write_all(&v.to_le_bytes())?;
    }
    out.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(n: [i32; 3], mode: i32, axes: [i32; 3], little: bool) -> Vec<u8> {
        let mut h = vec![0u8; 1024];
        let mut put = |w: usize, b: [u8; 4]| h[w * 4..w * 4 + 4].copy_from_slice(&b);
        let i = |v: i32| {
            if little {
                v.to_le_bytes()
            } else {
                v.to_be_bytes()
            }
        };
        let f = |v: f32| {
            if little {
                v.to_le_bytes()
            } else {
                v.to_be_bytes()
            }
        };
        for (k, v) in n.iter().enumerate() {
            put(k, i(*v));
            put(7 + k, i(*v));
            put(10 + k, f(*v as f32 * 2.0)); // 2 Å voxels
        }
        put(3, i(mode));
        put(4, i(5)); // start along columns
        for (k, a) in axes.iter().enumerate() {
            put(16 + k, i(*a));
        }
        h[212..214].copy_from_slice(if little { &[0x44, 0x41] } else { &[0x11, 0x11] });
        h
    }

    #[test]
    fn modes_byte_order_and_origin() {
        // int16, big-endian, 2×1×1.
        let mut b = header([2, 1, 1], 1, [1, 2, 3], false);
        b.extend((-3i16).to_be_bytes());
        b.extend(7i16.to_be_bytes());
        let m = parse_map(&b).unwrap().grid;
        assert_eq!(m.data, vec![-3.0, 7.0]);
        assert_eq!(m.step, Vec3::splat(2.0));
        assert_eq!(m.origin, Vec3::new(10.0, 0.0, 0.0)); // start 5 × 2 Å
        assert_eq!(m.value_type, "int16");
        // float16 1.5 and -2.
        let mut b = header([2, 1, 1], 12, [1, 2, 3], true);
        b.extend(0x3e00u16.to_le_bytes());
        b.extend(0xc000u16.to_le_bytes());
        assert_eq!(parse_map(&b).unwrap().grid.data, vec![1.5, -2.0]);
        assert!(parse_map(&b[..1026]).is_err()); // truncated data
    }

    #[test]
    fn axis_order_is_reordered() {
        // Columns along z, rows along x, sections along y: 2 columns, 3 rows.
        let mut b = header([2, 3, 1], 2, [3, 1, 2], true);
        for v in 0..6 {
            b.extend((v as f32).to_le_bytes());
        }
        let g = parse_map(&b).unwrap().grid;
        assert_eq!(g.size, [3, 1, 2]);
        // value at column c, row r → x = r, z = c.
        for c in 0..2 {
            for r in 0..3 {
                assert_eq!(g.value(r, 0, c), (c + 2 * r) as f32);
            }
        }
        assert_eq!(g.origin, Vec3::new(0.0, 0.0, 10.0)); // start 5 on z
    }

    #[test]
    fn write_then_read() {
        let dir = std::env::temp_dir().join(format!("flexview-mrc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let data = (0..24).map(|v| v as f32 * 0.5).collect();
        let g = Grid::new(
            [4, 3, 2],
            data,
            Vec3::new(1.0, -2.0, 3.0),
            Vec3::new(1.5, 1.5, 2.0),
        );
        let path = dir.join("t.mrc");
        write_map(&path, &g).unwrap();
        let back = read_map(&path).unwrap().grid;
        assert_eq!(back.size, g.size);
        assert_eq!(back.data, g.data);
        assert_eq!(back.origin, g.origin);
        assert!((back.step - g.step).abs().max_element() < 1e-6);
        assert!(is_map_path(Path::new("emd_1234.map.gz")) && !is_map_path(&dir.join("x.pdb")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
