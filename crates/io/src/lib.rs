//! flexview-io: reading structure files.
//!
//! Readers are pure functions from text to [`Structure`]; they never touch a
//! scene. [`read_many`] parses files in parallel, which is what makes opening
//! hundreds of designs fast.

pub mod mmcif;
pub mod pdb;

use std::path::{Path, PathBuf};

use flexview_core::Structure;
use rayon::prelude::*;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum IoError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("unrecognized file format for \"{0}\" (expected .pdb, .ent, .cif or .mmcif)")]
    UnknownFormat(String),
    #[error("line {line}: {msg}")]
    Parse { line: usize, msg: String },
    #[error("no atoms found")]
    NoAtoms,
}

/// A parsed structure plus non-fatal problems worth telling the user about.
#[derive(Debug)]
pub struct Parsed {
    pub structure: Structure,
    pub warnings: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Pdb,
    Mmcif,
}

impl Format {
    pub fn from_path(path: &Path) -> Option<Format> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "pdb" | "ent" | "pdb1" => Some(Format::Pdb),
            "cif" | "mmcif" => Some(Format::Mmcif),
            _ => None,
        }
    }
}

pub fn parse(text: &str, format: Format, name: &str) -> Result<Parsed, IoError> {
    match format {
        Format::Pdb => pdb::parse(text, name),
        Format::Mmcif => mmcif::parse(text, name),
    }
}

/// Read one file; the structure is named after the file name.
pub fn read_path(path: &Path) -> Result<Parsed, IoError> {
    let format = Format::from_path(path)
        .ok_or_else(|| IoError::UnknownFormat(path.display().to_string()))?;
    let text = std::fs::read_to_string(path)?;
    let name = path
        .file_name()
        .map_or_else(|| "unnamed".into(), |n| n.to_string_lossy());
    parse(&text, format, &name)
}

/// Read many files in parallel. Results are in input order.
pub fn read_many(paths: &[PathBuf]) -> Vec<Result<Parsed, IoError>> {
    paths.par_iter().map(|p| read_path(p)).collect()
}
