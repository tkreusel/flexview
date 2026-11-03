//! A set of atoms across models.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::scene::ModelId;

static NEXT_REVISION: AtomicU64 = AtomicU64::new(1);

fn next_revision() -> u64 {
    NEXT_REVISION.fetch_add(1, Ordering::Relaxed)
}

/// Per-model atom masks. Models with no selected atoms are not stored.
#[derive(Clone, Debug)]
pub struct Selection {
    masks: BTreeMap<ModelId, Vec<bool>>,
    /// Unique across all selections and changed by every mutation, so a
    /// renderer can tell when highlight flags need rebuilding (selection
    /// changes do not bump `Model::revision`).
    revision: u64,
}

impl Default for Selection {
    fn default() -> Self {
        Selection {
            masks: BTreeMap::new(),
            revision: next_revision(),
        }
    }
}

impl PartialEq for Selection {
    fn eq(&self, other: &Self) -> bool {
        self.masks == other.masks
    }
}

impl Selection {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn mask(&self, id: ModelId) -> Option<&[bool]> {
        self.masks.get(&id).map(Vec::as_slice)
    }

    pub fn set_mask(&mut self, id: ModelId, mask: Vec<bool>) {
        self.revision = next_revision();
        if mask.iter().any(|&b| b) {
            self.masks.insert(id, mask);
        } else {
            self.masks.remove(&id);
        }
    }

    /// Include a model that has no atoms (a map) as a whole: an empty mask.
    pub fn include_model(&mut self, id: ModelId) {
        self.revision = next_revision();
        self.masks.entry(id).or_default();
    }

    pub fn iter(&self) -> impl Iterator<Item = (ModelId, &[bool])> {
        self.masks.iter().map(|(id, m)| (*id, m.as_slice()))
    }

    pub fn models(&self) -> Vec<ModelId> {
        self.masks.keys().copied().collect()
    }

    pub fn atom_count(&self) -> usize {
        self.masks
            .values()
            .map(|m| m.iter().filter(|&&b| b).count())
            .sum()
    }

    pub fn is_empty(&self) -> bool {
        self.masks.is_empty()
    }

    pub fn remove_model(&mut self, id: ModelId) {
        self.revision = next_revision();
        self.masks.remove(&id);
    }

    pub fn clear(&mut self) {
        self.revision = next_revision();
        self.masks.clear();
    }

    pub fn union(&mut self, other: &Selection) {
        self.revision = next_revision();
        for (id, m) in &other.masks {
            match self.masks.get_mut(id) {
                Some(mine) => mine.iter_mut().zip(m).for_each(|(a, b)| *a |= *b),
                None => {
                    self.masks.insert(*id, m.clone());
                }
            }
        }
    }

    pub fn subtract(&mut self, other: &Selection) {
        self.revision = next_revision();
        for (id, m) in &other.masks {
            if let Some(mine) = self.masks.get_mut(id) {
                mine.iter_mut().zip(m).for_each(|(a, b)| *a &= !*b);
                if !mine.iter().any(|&b| b) {
                    self.masks.remove(id);
                }
            }
        }
    }
}
