//! Short inline strings for atom, residue and chain names.
//!
//! Structures hold millions of names, so they are stored inline (no heap
//! allocation) rather than as `String`. PDB names are at most 4 characters and
//! mmCIF names rarely exceed 5; longer input is truncated to [`Name::CAPACITY`].

use std::fmt;

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Name {
    len: u8,
    bytes: [u8; Name::CAPACITY],
}

impl Name {
    pub const CAPACITY: usize = 7;

    pub fn new(s: &str) -> Self {
        let mut end = s.len().min(Self::CAPACITY);
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        let mut bytes = [0u8; Self::CAPACITY];
        bytes[..end].copy_from_slice(&s.as_bytes()[..end]);
        Name {
            len: end as u8,
            bytes,
        }
    }

    pub fn as_str(&self) -> &str {
        // Constructed only from `&str` cut at a char boundary.
        std::str::from_utf8(&self.bytes[..self.len as usize]).unwrap_or("")
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn eq_ignore_case(&self, other: &str) -> bool {
        self.as_str().eq_ignore_ascii_case(other)
    }
}

impl From<&str> for Name {
    fn from(s: &str) -> Self {
        Name::new(s)
    }
}

impl PartialEq<str> for Name {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for Name {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl fmt::Debug for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.as_str())
    }
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_truncate() {
        assert_eq!(Name::new("CA").as_str(), "CA");
        assert_eq!(Name::new("ABCDEFGHIJ").as_str(), "ABCDEFG");
        assert!(Name::new("").is_empty());
        assert!(Name::new("ala").eq_ignore_case("ALA"));
        // Multi-byte char straddling the capacity is dropped, not split.
        assert_eq!(Name::new("ABCDEFé").as_str(), "ABCDEF");
    }
}
