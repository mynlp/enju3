//! Paths into feature structures.

use crate::types::FeatId;

/// One step of a path: a feature, or a position in a list (0-based).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Step {
    Feat(FeatId),
    Elem(u32),
}

/// Splits a path ending in a feature into the path to its parent and the
/// feature.
pub(crate) fn split_feature(path: &[Step]) -> Option<(&[Step], FeatId)> {
    match path.split_last() {
        Some((&Step::Feat(f), parent)) => Some((parent, f)),
        _ => None,
    }
}
