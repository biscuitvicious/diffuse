//! Geometry — pure width-dependent layout calculations.

pub mod divider;
pub mod scrollbar;
pub mod vis;

#[allow(unused_imports)]
pub(crate) use scrollbar::{ScrollbarCell, ScrollbarSubcellThumb};
pub(crate) use vis::{CachedGeometry, IntrinsicWidths};
