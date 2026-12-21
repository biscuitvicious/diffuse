//! Configuration parameters and path gap cost for cluster alignment.

/// Cost of leaving one row unpaired on the cluster path (`γ`).
///
/// This is the only price of displacement: the path has no diagonal threshold
/// and no explanation gate, so a correspondence survives a gap exactly when
/// its evidence outbids the gap. Units are matched content characters —
/// `pair_evidence` awards `MATCHED_CHAR_REWARD` (10) per explained character —
/// so `γ = 10` reads as "a pair worth `k` characters may bridge `k` rows".
pub const PATH_GAP_COST: i64 = 10;

/// Default maximum cluster cell budget allowed before falling back to
/// wholesale deletion/addition.
pub const DEFAULT_CLUSTER_BUDGET: usize = 10_000_000;
pub const DEFAULT_CLUSTER_PRODUCT_CAP: usize = DEFAULT_CLUSTER_BUDGET;
