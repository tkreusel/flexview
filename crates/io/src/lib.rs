//! flexview-io: reading structure files.
//!
//! Readers are pure functions from file contents to [`Structure`]; they never
//! touch a scene. [`read_many`] parses files in parallel, which is what makes opening
//! hundreds of designs fast.

pub mod designdata;
pub mod fetch;
pub mod mmcif;
pub mod mrc;
pub mod npz;
pub mod pae;
pub mod pdb;
pub mod tables;

use std::path::{Path, PathBuf};

use flexview_core::{Structure, StructureBuilder};
use rayon::prelude::*;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum IoError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error(
        "unrecognized file format for \"{0}\" (expected .pdb, .ent, .cif, .mmcif or DesignData .npz, optionally .gz)"
    )]
    UnknownFormat(String),
    #[error("line {line}: {msg}")]
    Parse { line: usize, msg: String },
    #[error("no atoms found")]
    NoAtoms,
    #[error("{0}")]
    Format(String),
    #[error("fetch failed: {0}")]
    Fetch(String),
}

/// A parsed structure plus non-fatal problems worth telling the user about.
/// Multi-model files (NMR ensembles, trajectories) give the first model in
/// `structure` and the others in order in `other_models`.
#[derive(Debug)]
pub struct Parsed {
    pub structure: Structure,
    pub other_models: Vec<Structure>,
    pub warnings: Vec<String>,
}

impl Parsed {
    /// All models in file order.
    pub fn into_models(self) -> Vec<Structure> {
        let mut v = Vec::with_capacity(1 + self.other_models.len());
        v.push(self.structure);
        v.extend(self.other_models);
        v
    }

    pub fn model_count(&self) -> usize {
        1 + self.other_models.len()
    }

    /// Finish builders (one per model) in parallel.
    pub(crate) fn from_builders(
        builders: Vec<StructureBuilder>,
        warnings: Vec<String>,
    ) -> Result<Parsed, IoError> {
        let mut models: Vec<Structure> = builders
            .into_par_iter()
            .filter(|b| b.atom_count() > 0)
            .map(StructureBuilder::finish)
            .collect();
        if models.is_empty() {
            return Err(IoError::NoAtoms);
        }
        let structure = models.remove(0);
        Ok(Parsed {
            structure,
            other_models: models,
            warnings,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Pdb,
    Mmcif,
    /// flexcraft `DesignData` saved as `.npz` (binary; see [`designdata`]).
    DesignData,
}

impl Format {
    /// Format from the file name; a trailing `.gz` is looked through.
    pub fn from_path(path: &Path) -> Option<Format> {
        let path = if is_gzip(path) {
            Path::new(path.file_stem()?)
        } else {
            path
        };
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "pdb" | "ent" | "pdb1" => Some(Format::Pdb),
            "cif" | "mmcif" => Some(Format::Mmcif),
            "npz" => Some(Format::DesignData),
            _ => None,
        }
    }
}

/// Parse a text format (PDB, mmCIF); see [`parse_bytes`] for all formats.
pub fn parse(text: &str, format: Format, name: &str) -> Result<Parsed, IoError> {
    match format {
        Format::Pdb => pdb::parse(text, name),
        Format::Mmcif => mmcif::parse(text, name),
        Format::DesignData => designdata::parse(text.as_bytes().to_vec(), name),
    }
}

/// Parse file contents of any format.
pub fn parse_bytes(bytes: Vec<u8>, format: Format, name: &str) -> Result<Parsed, IoError> {
    match format {
        Format::DesignData => designdata::parse(bytes, name),
        _ => {
            let text = String::from_utf8(bytes).map_err(|e| {
                std::io::Error::new(std::io::ErrorKind::InvalidData, e.utf8_error())
            })?;
            parse(&text, format, name)
        }
    }
}

pub fn is_gzip(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("gz"))
}

/// File contents, decompressing `.gz` files.
pub fn read_bytes(path: &Path) -> Result<Vec<u8>, IoError> {
    if is_gzip(path) {
        use std::io::Read;
        let file = std::fs::File::open(path)?;
        let mut bytes = Vec::new();
        flate2::read::MultiGzDecoder::new(std::io::BufReader::new(file)).read_to_end(&mut bytes)?;
        Ok(bytes)
    } else {
        Ok(std::fs::read(path)?)
    }
}

/// Read one file (`.gz` allowed); the structure is named after the file name.
pub fn read_path(path: &Path) -> Result<Parsed, IoError> {
    let format = Format::from_path(path)
        .ok_or_else(|| IoError::UnknownFormat(path.display().to_string()))?;
    let bytes = read_bytes(path)?;
    let name = path
        .file_name()
        .map_or_else(|| "unnamed".into(), |n| n.to_string_lossy());
    parse_bytes(bytes, format, &name)
}

/// Read many files in parallel. Results are in input order.
pub fn read_many(paths: &[PathBuf]) -> Vec<Result<Parsed, IoError>> {
    paths.par_iter().map(|p| read_path(p)).collect()
}
