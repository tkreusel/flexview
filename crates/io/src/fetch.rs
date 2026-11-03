//! Fetching structures by database ID, with a local cache (like ChimeraX
//! `open 1abc`, `open pdb:1abc`, `open alphafold:P69905`).
//!
//! * PDB: gzipped mmCIF from RCSB, cached as `<cache>/pdb/<id>.cif.gz`.
//! * AlphaFold DB: the API names the current model file; cached under
//!   `<cache>/alphafold/` (`AF-<uniprot>-F1-model_v*.cif`).
//! * EMDB: the gzipped map from EBI, cached as `<cache>/emdb/emd_<n>.map.gz`.
//!
//! Cached files are used without contacting the server. The cache is
//! `$FLEXVIEW_CACHE` or `~/.flexview/cache`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::IoError;

const RCSB: &str = "https://files.rcsb.org/download";
const AFDB_API: &str = "https://alphafold.ebi.ac.uk/api/prediction";
const EMDB: &str = "https://ftp.ebi.ac.uk/pub/databases/emdb/structures";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// Lower-case PDB ID (`1abc` or extended `pdb_00001abc`).
    Pdb(String),
    /// Upper-case UniProt accession.
    AlphaFold(String),
    /// EMDB entry number (digits only, e.g. `1080`).
    Emdb(String),
}

impl Source {
    /// Name for the opened model (ChimeraX names fetched models by ID).
    pub fn model_name(&self) -> String {
        match self {
            Source::Pdb(id) => id.clone(),
            Source::AlphaFold(id) => format!("AlphaFold {id}"),
            Source::Emdb(id) => format!("emd_{id}.map"),
        }
    }

    pub fn database(&self) -> &'static str {
        match self {
            Source::Pdb(_) => "RCSB PDB",
            Source::AlphaFold(_) => "AlphaFold DB",
            Source::Emdb(_) => "EMDB",
        }
    }
}

fn is_pdb_id(id: &str) -> bool {
    let b = id.as_bytes();
    let short = b.len() == 4 && b[0].is_ascii_digit() && b.iter().all(u8::is_ascii_alphanumeric);
    let extended = id.len() == 12
        && id[..4].eq_ignore_ascii_case("pdb_")
        && id[4..].bytes().all(|c| c.is_ascii_alphanumeric());
    short || extended
}

fn is_uniprot(id: &str) -> bool {
    (6..=10).contains(&id.len()) && id.bytes().all(|c| c.is_ascii_alphanumeric())
}

/// `pdb:1abc`, `alphafold:P69905` (also `afdb:`), or a bare 4-character PDB
/// ID such as `1abc`. Callers should prefer an existing file of that name.
pub fn parse_source(name: &str) -> Option<Source> {
    if let Some((db, id)) = name.split_once(':') {
        return match db.to_ascii_lowercase().as_str() {
            "pdb" if is_pdb_id(id) => Some(Source::Pdb(id.to_ascii_lowercase())),
            "alphafold" | "afdb" if is_uniprot(id) => {
                Some(Source::AlphaFold(id.to_ascii_uppercase()))
            }
            "emdb" => {
                let digits = id
                    .trim_start_matches("EMD-")
                    .trim_start_matches("emd-")
                    .trim_start_matches("emd_");
                (!digits.is_empty()
                    && digits.len() <= 6
                    && digits.bytes().all(|c| c.is_ascii_digit()))
                .then(|| Source::Emdb(digits.to_string()))
            }
            _ => None,
        };
    }
    (name.len() == 4 && is_pdb_id(name)).then(|| Source::Pdb(name.to_ascii_lowercase()))
}

pub fn default_cache_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("FLEXVIEW_CACHE") {
        return PathBuf::from(dir);
    }
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map_or_else(|| PathBuf::from("."), PathBuf::from);
    home.join(".flexview").join("cache")
}

/// Already-downloaded file for `source`, if any.
pub fn cached(source: &Source, cache: &Path) -> Option<PathBuf> {
    match source {
        Source::Pdb(id) => {
            let p = cache.join("pdb").join(format!("{id}.cif.gz"));
            p.is_file().then_some(p)
        }
        Source::Emdb(id) => {
            let p = cache.join("emdb").join(format!("emd_{id}.map.gz"));
            p.is_file().then_some(p)
        }
        Source::AlphaFold(id) => {
            let prefix = format!("AF-{id}-F1");
            let mut found: Vec<PathBuf> = std::fs::read_dir(cache.join("alphafold"))
                .ok()?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with(&prefix) && !n.ends_with(".json"))
                })
                .collect();
            found.sort(); // highest model version last
            found.pop()
        }
    }
}

fn agent() -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(120)))
        .build();
    config.into()
}

fn fetch_err(what: impl std::fmt::Display) -> IoError {
    IoError::Fetch(what.to_string())
}

/// Download `url` to `dest` (via a temporary file, so a failed download
/// never leaves a broken cache entry).
fn download(agent: &ureq::Agent, url: &str, dest: &Path) -> Result<(), IoError> {
    let mut response = agent
        .get(url)
        .call()
        .map_err(|e| fetch_err(format!("{url}: {e}")))?;
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = dest.with_extension("part");
    {
        let mut file = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
        std::io::copy(&mut response.body_mut().as_reader(), &mut file)
            .map_err(|e| fetch_err(format!("{url}: {e}")))?;
        file.flush()?;
    }
    std::fs::rename(&tmp, dest)?;
    Ok(())
}

/// Local path of the structure for `source`, downloading it if it is not
/// in the cache. Returns the path and whether it was downloaded.
pub fn fetch(source: &Source, cache: &Path) -> Result<(PathBuf, bool), IoError> {
    if let Some(p) = cached(source, cache) {
        return Ok((p, false));
    }
    let agent = agent();
    match source {
        Source::Pdb(id) => {
            let dest = cache.join("pdb").join(format!("{id}.cif.gz"));
            download(&agent, &format!("{RCSB}/{id}.cif.gz"), &dest)?;
            Ok((dest, true))
        }
        Source::Emdb(id) => {
            let dest = cache.join("emdb").join(format!("emd_{id}.map.gz"));
            let url = format!("{EMDB}/EMD-{id}/map/emd_{id}.map.gz");
            download(&agent, &url, &dest)?;
            Ok((dest, true))
        }
        Source::AlphaFold(id) => {
            let api = format!("{AFDB_API}/{id}");
            let json = agent
                .get(&api)
                .call()
                .map_err(|e| fetch_err(format!("no AlphaFold DB entry for {id} ({e})")))?
                .body_mut()
                .read_to_string()
                .map_err(|e| fetch_err(format!("{api}: {e}")))?;
            let url = json_string(&json, "cifUrl")
                .ok_or_else(|| fetch_err(format!("no AlphaFold DB model for {id}")))?;
            let file = url.rsplit('/').next().unwrap_or("model.cif");
            let dest = cache.join("alphafold").join(file);
            download(&agent, &url, &dest)?;
            Ok((dest, true))
        }
    }
}

/// Local path of the AlphaFold DB predicted aligned error JSON for a
/// UniProt ID, downloading it if it is not cached. Returns the path and
/// whether it was downloaded.
pub fn fetch_afdb_pae(id: &str, cache: &Path) -> Result<(PathBuf, bool), IoError> {
    let dir = cache.join("alphafold");
    let prefix = format!("AF-{id}-F1-predicted_aligned_error");
    if let Ok(entries) = std::fs::read_dir(&dir) {
        let mut found: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with(&prefix) && n.ends_with(".json"))
            })
            .collect();
        found.sort();
        if let Some(p) = found.pop() {
            return Ok((p, false));
        }
    }
    let agent = agent();
    let api = format!("{AFDB_API}/{id}");
    let json = agent
        .get(&api)
        .call()
        .map_err(|e| fetch_err(format!("no AlphaFold DB entry for {id} ({e})")))?
        .body_mut()
        .read_to_string()
        .map_err(|e| fetch_err(format!("{api}: {e}")))?;
    let url = json_string(&json, "paeDocUrl")
        .ok_or_else(|| fetch_err(format!("no AlphaFold DB PAE for {id}")))?;
    let file = url
        .rsplit('/')
        .next()
        .unwrap_or("predicted_aligned_error.json");
    let dest = dir.join(file);
    download(&agent, &url, &dest)?;
    Ok((dest, true))
}

/// First string value of `"key"` in a JSON text (enough for the AlphaFold
/// DB API response; avoids a JSON dependency).
fn json_string(json: &str, key: &str) -> Option<String> {
    let at = json.find(&format!("\"{key}\""))?;
    let rest = &json[at + key.len() + 2..];
    let rest = rest
        .trim_start()
        .strip_prefix(':')?
        .trim_start()
        .strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(rest[..end].replace("\\/", "/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sources() {
        assert_eq!(parse_source("1ABC"), Some(Source::Pdb("1abc".into())));
        assert_eq!(parse_source("pdb:7XyZ"), Some(Source::Pdb("7xyz".into())));
        assert_eq!(
            parse_source("pdb:pdb_00001abc"),
            Some(Source::Pdb("pdb_00001abc".into()))
        );
        assert_eq!(
            parse_source("alphafold:p69905"),
            Some(Source::AlphaFold("P69905".into()))
        );
        assert_eq!(
            parse_source("afdb:A0A024RBG1"),
            Some(Source::AlphaFold("A0A024RBG1".into()))
        );
        assert_eq!(parse_source("emdb:1080"), Some(Source::Emdb("1080".into())));
        assert_eq!(
            parse_source("emdb:EMD-21375"),
            Some(Source::Emdb("21375".into()))
        );
        assert_eq!(parse_source("emdb:x1"), None);
        assert_eq!(parse_source("abcd"), None); // PDB IDs start with a digit
        assert_eq!(parse_source("1abc.pdb"), None);
        assert_eq!(parse_source("design_1"), None);
        assert_eq!(parse_source("pdb:xyz"), None);
        assert_eq!(parse_source("foo:1abc"), None);
    }

    #[test]
    fn json_value() {
        let j = r#"[{"entryId":"AF-P69905-F1","cifUrl":"https:\/\/alphafold.ebi.ac.uk\/files\/AF-P69905-F1-model_v4.cif","x":1}]"#;
        assert_eq!(
            json_string(j, "cifUrl").as_deref(),
            Some("https://alphafold.ebi.ac.uk/files/AF-P69905-F1-model_v4.cif")
        );
        assert_eq!(json_string(j, "pdbUrl"), None);
    }

    #[test]
    fn cache_hits_need_no_network() {
        let dir = std::env::temp_dir().join(format!("flexview-cache-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("pdb")).unwrap();
        std::fs::create_dir_all(dir.join("alphafold")).unwrap();
        std::fs::write(dir.join("pdb").join("1abc.cif.gz"), b"x").unwrap();
        std::fs::write(
            dir.join("alphafold").join("AF-P69905-F1-model_v3.cif"),
            b"x",
        )
        .unwrap();
        std::fs::write(
            dir.join("alphafold").join("AF-P69905-F1-model_v4.cif"),
            b"x",
        )
        .unwrap();
        let (p, downloaded) = fetch(&Source::Pdb("1abc".into()), &dir).unwrap();
        assert!(!downloaded && p.ends_with("1abc.cif.gz"));
        let (p, _) = fetch(&Source::AlphaFold("P69905".into()), &dir).unwrap();
        assert!(p.ends_with("AF-P69905-F1-model_v4.cif"));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Real downloads; run with `cargo test -p flexview-io -- --ignored`.
    #[test]
    #[ignore]
    fn downloads_from_rcsb_and_alphafold() {
        let dir = std::env::temp_dir().join(format!("flexview-net-{}", std::process::id()));
        let (p, downloaded) = fetch(&Source::Pdb("1crn".into()), &dir).unwrap();
        assert!(downloaded);
        let s = crate::read_path(&p).unwrap().structure;
        assert_eq!(s.residues.len(), 46);
        let (p, _) = fetch(&Source::AlphaFold("P69905".into()), &dir).unwrap();
        let s = crate::read_path(&p).unwrap().structure;
        assert!(s.residues.len() > 100);
        std::fs::remove_dir_all(&dir).ok();
    }
}
