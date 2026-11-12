//! numpy `.npz` archives (`np.savez` / `np.savez_compressed`): a zip file of
//! `.npy` arrays.
//!
//! Only what numpy writes is supported: stored or deflated entries, zip64
//! headers (numpy forces them), little-endian numeric and bool arrays in C
//! order. Arrays are decompressed one at a time on request, so a file with a
//! large distogram next to the coordinates costs only what is read.

use std::io::Read;

use crate::IoError;

fn bad(msg: impl Into<String>) -> IoError {
    IoError::Parse {
        line: 0,
        msg: msg.into(),
    }
}

fn u16_at(b: &[u8], at: usize) -> Result<u16, IoError> {
    b.get(at..at + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
        .ok_or_else(|| bad("truncated zip file"))
}

fn u32_at(b: &[u8], at: usize) -> Result<u32, IoError> {
    b.get(at..at + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| bad("truncated zip file"))
}

fn u64_at(b: &[u8], at: usize) -> Result<u64, IoError> {
    b.get(at..at + 8)
        .map(|s| u64::from_le_bytes(s.try_into().expect("8 bytes")))
        .ok_or_else(|| bad("truncated zip file"))
}

struct Entry {
    /// Array name (file name without `.npy`).
    name: String,
    method: u16,
    local_header: u64,
    compressed: u64,
    size: u64,
}

/// An opened `.npz` file.
pub struct Npz {
    bytes: Vec<u8>,
    entries: Vec<Entry>,
}

impl Npz {
    pub fn new(bytes: Vec<u8>) -> Result<Npz, IoError> {
        const EOCD: u32 = 0x0605_4b50;
        // End of central directory: 22 bytes plus a comment of up to 64 KiB.
        let lowest = bytes.len().saturating_sub(22 + 65_535);
        let eocd = (lowest..=bytes.len().saturating_sub(22))
            .rev()
            .find(|&i| u32_at(&bytes, i).ok() == Some(EOCD))
            .ok_or_else(|| bad("not a zip file (an .npz is one)"))?;
        let mut count = u16_at(&bytes, eocd + 10)? as u64;
        let mut cd = u32_at(&bytes, eocd + 16)? as u64;
        // zip64 end record, found through the locator just before.
        if eocd >= 20 && u32_at(&bytes, eocd - 20)? == 0x0706_4b50 {
            let at = u64_at(&bytes, eocd - 12)? as usize;
            if u32_at(&bytes, at)? != 0x0606_4b50 {
                return Err(bad("bad zip64 end record"));
            }
            count = u64_at(&bytes, at + 32)?;
            cd = u64_at(&bytes, at + 48)?;
        }
        let mut entries = Vec::new();
        let mut at = cd as usize;
        for _ in 0..count {
            if u32_at(&bytes, at)? != 0x0201_4b50 {
                return Err(bad("bad zip central directory"));
            }
            let method = u16_at(&bytes, at + 10)?;
            let mut compressed = u32_at(&bytes, at + 20)? as u64;
            let mut size = u32_at(&bytes, at + 24)? as u64;
            let name_len = u16_at(&bytes, at + 28)? as usize;
            let extra_len = u16_at(&bytes, at + 30)? as usize;
            let comment_len = u16_at(&bytes, at + 32)? as usize;
            let mut local_header = u32_at(&bytes, at + 42)? as u64;
            let name = bytes
                .get(at + 46..at + 46 + name_len)
                .ok_or_else(|| bad("truncated zip file"))?;
            let name = String::from_utf8_lossy(name).into_owned();
            // zip64 extra field: 64-bit values for the fields set to all ones,
            // in this order.
            let mut e = at + 46 + name_len;
            let end = e + extra_len;
            while e + 4 <= end {
                let (id, len) = (u16_at(&bytes, e)?, u16_at(&bytes, e + 2)? as usize);
                if id == 1 {
                    let mut v = e + 4;
                    for field in [&mut size, &mut compressed, &mut local_header] {
                        if *field == u32::MAX as u64 && v + 8 <= e + 4 + len {
                            *field = u64_at(&bytes, v)?;
                            v += 8;
                        }
                    }
                }
                e += 4 + len;
            }
            at = end + comment_len;
            entries.push(Entry {
                name: name.strip_suffix(".npy").unwrap_or(&name).to_string(),
                method,
                local_header,
                compressed,
                size,
            });
        }
        Ok(Npz { bytes, entries })
    }

    /// Array names in file order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|e| e.name.as_str())
    }

    pub fn contains(&self, name: &str) -> bool {
        self.entries.iter().any(|e| e.name == name)
    }

    /// The array `name`, if the file has it.
    pub fn array(&self, name: &str) -> Result<Option<Array>, IoError> {
        let Some(e) = self.entries.iter().find(|e| e.name == name) else {
            return Ok(None);
        };
        let at = e.local_header as usize;
        if u32_at(&self.bytes, at)? != 0x0403_4b50 {
            return Err(bad(format!("{name}: bad zip entry")));
        }
        // The local header has its own name and extra field lengths.
        let start = at
            + 30
            + u16_at(&self.bytes, at + 26)? as usize
            + u16_at(&self.bytes, at + 28)? as usize;
        let data = self
            .bytes
            .get(start..start + e.compressed as usize)
            .ok_or_else(|| bad(format!("{name}: truncated")))?;
        let raw = match e.method {
            0 => data.to_vec(),
            8 => {
                let mut out = Vec::with_capacity(e.size as usize);
                flate2::read::DeflateDecoder::new(data)
                    .read_to_end(&mut out)
                    .map_err(|err| bad(format!("{name}: {err}")))?;
                out
            }
            m => {
                return Err(bad(format!(
                    "{name}: zip compression method {m} not supported"
                )));
            }
        };
        Array::from_npy(name, raw).map(Some)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Dtype {
    Bool,
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    I64,
    U64,
    F16,
    F32,
    F64,
}

impl Dtype {
    fn size(self) -> usize {
        match self {
            Dtype::Bool | Dtype::I8 | Dtype::U8 => 1,
            Dtype::I16 | Dtype::U16 | Dtype::F16 => 2,
            Dtype::I32 | Dtype::U32 | Dtype::F32 => 4,
            Dtype::I64 | Dtype::U64 | Dtype::F64 => 8,
        }
    }
}

/// One numeric array.
#[derive(Clone, Debug)]
pub struct Array {
    pub shape: Vec<usize>,
    dtype: Dtype,
    data: Vec<u8>,
}

/// Value of `'key': value` in a numpy header dict (up to the next `,` at
/// depth 0, or the closing parenthesis of a tuple).
fn header_value<'a>(header: &'a str, key: &str) -> Option<&'a str> {
    let i = header.find(&format!("'{key}'"))? + key.len() + 2;
    let rest = header[i..].trim_start().strip_prefix(':')?.trim_start();
    let end = if rest.starts_with('(') {
        rest.find(')')? + 1
    } else {
        rest.find([',', '}']).unwrap_or(rest.len())
    };
    Some(rest[..end].trim())
}

impl Array {
    fn from_npy(name: &str, raw: Vec<u8>) -> Result<Array, IoError> {
        let err = |m: &str| bad(format!("{name}: {m}"));
        if raw.get(..6) != Some(b"\x93NUMPY") {
            return Err(err("not a .npy array"));
        }
        let (len, at) = match raw.get(6) {
            Some(1) => (u16_at(&raw, 8)? as usize, 10),
            Some(2 | 3) => (u32_at(&raw, 8)? as usize, 12),
            _ => return Err(err("unknown .npy version")),
        };
        let header = std::str::from_utf8(raw.get(at..at + len).ok_or_else(|| err("truncated"))?)
            .map_err(|_| err("bad header"))?;
        let descr = header_value(header, "descr")
            .ok_or_else(|| err("header has no descr"))?
            .trim_matches(['\'', '"']);
        let dtype = match descr {
            "|b1" => Dtype::Bool,
            "|i1" => Dtype::I8,
            "|u1" => Dtype::U8,
            "<i2" => Dtype::I16,
            "<u2" => Dtype::U16,
            "<i4" => Dtype::I32,
            "<u4" => Dtype::U32,
            "<i8" => Dtype::I64,
            "<u8" => Dtype::U64,
            "<f2" => Dtype::F16,
            "<f4" => Dtype::F32,
            "<f8" => Dtype::F64,
            d => return Err(err(&format!("data type {d} not supported"))),
        };
        if header_value(header, "fortran_order") == Some("True") {
            return Err(err("Fortran-order arrays are not supported"));
        }
        let shape_text = header_value(header, "shape").ok_or_else(|| err("header has no shape"))?;
        let shape: Vec<usize> = shape_text
            .trim_matches(['(', ')'])
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.parse().map_err(|_| err("bad shape")))
            .collect::<Result<_, _>>()?;
        let n: usize = shape.iter().product();
        let mut data = raw;
        data.drain(..at + len);
        if data.len() < n * dtype.size() {
            return Err(err("array data is truncated"));
        }
        data.truncate(n * dtype.size());
        Ok(Array { shape, dtype, data })
    }

    pub fn len(&self) -> usize {
        self.shape.iter().product()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn values<T>(&self, f: impl Fn(&[u8]) -> T) -> Vec<T> {
        self.data.chunks_exact(self.dtype.size()).map(f).collect()
    }

    /// Every value as f32 (bool: 0 or 1).
    pub fn to_f32(&self) -> Vec<f32> {
        let a = |b: &[u8]| -> [u8; 8] {
            let mut out = [0; 8];
            out[..b.len()].copy_from_slice(b);
            out
        };
        match self.dtype {
            Dtype::Bool | Dtype::U8 => self.values(|b| b[0] as f32),
            Dtype::I8 => self.values(|b| b[0] as i8 as f32),
            Dtype::I16 => self.values(|b| i16::from_le_bytes([b[0], b[1]]) as f32),
            Dtype::U16 => self.values(|b| u16::from_le_bytes([b[0], b[1]]) as f32),
            Dtype::I32 => self.values(|b| i32::from_le_bytes(a(b)[..4].try_into().unwrap()) as f32),
            Dtype::U32 => self.values(|b| u32::from_le_bytes(a(b)[..4].try_into().unwrap()) as f32),
            Dtype::I64 => self.values(|b| i64::from_le_bytes(a(b)) as f32),
            Dtype::U64 => self.values(|b| u64::from_le_bytes(a(b)) as f32),
            Dtype::F16 => self.values(|b| f16_to_f32(u16::from_le_bytes([b[0], b[1]]))),
            Dtype::F32 => self.values(|b| f32::from_le_bytes(a(b)[..4].try_into().unwrap())),
            Dtype::F64 => self.values(|b| f64::from_le_bytes(a(b)) as f32),
        }
    }

    /// Every value as i64 (floats truncated).
    pub fn to_i64(&self) -> Vec<i64> {
        match self.dtype {
            Dtype::I64 => self.values(|b| i64::from_le_bytes(b.try_into().unwrap())),
            Dtype::U64 => self.values(|b| u64::from_le_bytes(b.try_into().unwrap()) as i64),
            Dtype::I32 => self.values(|b| i32::from_le_bytes(b.try_into().unwrap()) as i64),
            Dtype::U32 => self.values(|b| u32::from_le_bytes(b.try_into().unwrap()) as i64),
            Dtype::F64 => self.values(|b| f64::from_le_bytes(b.try_into().unwrap()) as i64),
            _ => self.to_f32().into_iter().map(|v| v as i64).collect(),
        }
    }
}

/// IEEE half precision to f32.
fn f16_to_f32(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = ((h >> 10) & 0x1f) as i32;
    let frac = (h & 0x3ff) as f32;
    sign * match exp {
        0 => frac * 2f32.powi(-24),
        31 if frac == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        _ => (1.0 + frac / 1024.0) * 2f32.powi(exp - 15),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn testdata(name: &str) -> Vec<u8> {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/");
        std::fs::read(format!("{path}{name}")).unwrap()
    }

    #[test]
    fn reads_numpy_savez_compressed() {
        let npz = Npz::new(testdata("designdata_1a0m.npz")).unwrap();
        assert!(npz.contains("atom_positions") && npz.contains("plddt"));
        let pos = npz.array("atom_positions").unwrap().unwrap();
        assert_eq!(pos.shape, vec![32, 14, 3]);
        // First atom of 1a0m.pdb: GLY A 1 N.
        let v = pos.to_f32();
        assert_eq!(v.len(), 32 * 14 * 3);
        assert_eq!(v[..3], [15.491, 7.050, 17.165]);
        let aa = npz.array("aa").unwrap().unwrap().to_i64();
        assert_eq!(aa[0], 7, "GLY in the AlphaFold code");
        let mask = npz.array("mask").unwrap().unwrap();
        assert!(mask.to_f32().iter().all(|&m| m == 1.0));
        assert!(npz.array("nope").unwrap().is_none());
        assert!(Npz::new(b"not a zip".to_vec()).is_err());
    }

    #[test]
    fn half_floats_and_headers() {
        assert_eq!(f16_to_f32(0x3c00), 1.0);
        assert_eq!(f16_to_f32(0xc000), -2.0);
        assert_eq!(f16_to_f32(0x0001), 2f32.powi(-24));
        let h = "{'descr': '<f4', 'fortran_order': False, 'shape': (61, 14, 3), }";
        assert_eq!(header_value(h, "shape"), Some("(61, 14, 3)"));
        assert_eq!(header_value(h, "descr"), Some("'<f4'"));
        assert_eq!(header_value("{'shape': (5,), }", "shape"), Some("(5,)"));
    }
}
