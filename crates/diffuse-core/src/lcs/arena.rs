//! Dynamic programming scratch arena, scoring weights, and token product caps.

use std::cell::RefCell;

pub const NEG_INF: i32 = -1_000_000;

/// Scoring weights and alignment parameters for Gotoh subline sequence
/// alignment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Weights {
    /// Cost to open a gap in Gotoh affine DP (18).
    pub gap_open: i32,
    /// Incremental cost to extend a gap (2).
    pub gap_extend: i32,
    /// Bonus for consecutive matched tokens in the same container run (6).
    pub contig_bonus: i32,
    /// Subword concatenation bonus when adjacent subwords match (16).
    pub subword_bonus: i32,
    /// Bonus for matching tokens at identical delimiter nesting depth (2).
    pub depth_match_bonus: i32,
    /// Penalty per depth level for matching tokens at differing delimiter
    /// nesting depths (2).
    pub depth_mismatch_penalty: i32,
    /// Bonus for matching tokens with concordant subword boundary context (2).
    pub boundary_match_bonus: i32,
    /// Penalty for matching tokens with discordant subword boundary context
    /// (0).
    pub boundary_mismatch_penalty: i32,
}

impl Default for Weights {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl Weights {
    pub const DEFAULT: Self = Self {
        gap_open: 18,
        gap_extend: 2,
        contig_bonus: 6,
        subword_bonus: 16,
        depth_match_bonus: 2,
        depth_mismatch_penalty: 2,
        boundary_match_bonus: 2,
        boundary_mismatch_penalty: 0,
    };
}

/// Reusable scratch memory arena for Gotoh 3-state affine gap dynamic
/// programming, using two sliding score rows (`O(m)`) and a packed 1-byte
/// traceback grid (`O(nm)`), plus reusable token interning buffers.
#[derive(Default)]
pub struct LcsScratchArena {
    pub(crate) m_curr: Vec<i32>,
    pub(crate) m_next: Vec<i32>,
    pub(crate) x_curr: Vec<i32>,
    pub(crate) x_next: Vec<i32>,
    pub(crate) y_curr: Vec<i32>,
    pub(crate) y_next: Vec<i32>,
    pub(crate) rl_curr: Vec<u16>,
    pub(crate) rl_next: Vec<u16>,
    /// Packed 2-bit-per-state traceback matrix:
    /// `tb[ij] = to_m | (to_x << 2) | (to_y << 4)`.
    pub(crate) tb: Vec<u8>,
    pub(crate) depth_a: Vec<u16>,
    pub(crate) depth_b: Vec<u16>,
    pub(crate) container_a: Vec<u8>,
    pub(crate) container_b: Vec<u8>,
    pub(crate) ids_a: Vec<u32>,
    pub(crate) ids_b: Vec<u32>,
    pub(crate) intern_slots: Vec<u32>,
    pub(crate) intern_rep: Vec<u32>,
    /// Precomputed per-`j` bitflags for `b` when `slots.is_none()`:
    /// bit 0 = `lb`, bit 1 = `rb` (which equals `b_next_subword`).
    pub(crate) b_subword_flags: Vec<u8>,
}

impl LcsScratchArena {
    /// Create a new scratch arena.
    pub fn new() -> Self {
        Self::default()
    }

    /// Prepares backing buffers for a DP run of size `(n + 1) * (m + 1)`.
    /// Reallocates only if the existing capacity is insufficient, and avoids
    /// `O(nm)` zeroing because every reachable traceback cell is written
    /// during the forward/backward DP pass.
    pub fn prepare(&mut self, total_cells: usize, n: usize, m: usize) {
        let stride = m + 1;
        if self.m_curr.len() < stride {
            self.m_curr.resize(stride, NEG_INF);
            self.m_next.resize(stride, NEG_INF);
            self.x_curr.resize(stride, NEG_INF);
            self.x_next.resize(stride, NEG_INF);
            self.y_curr.resize(stride, NEG_INF);
            self.y_next.resize(stride, NEG_INF);
            self.rl_curr.resize(stride, 0);
            self.rl_next.resize(stride, 0);
        }
        if self.tb.len() < total_cells {
            self.tb.resize(total_cells, 0);
        }
        if self.depth_a.len() < n {
            self.depth_a.resize(n, 0);
        }
        if self.depth_b.len() < m {
            self.depth_b.resize(m, 0);
        }
        if self.container_a.len() < n {
            self.container_a.resize(n, 0);
        }
        if self.container_b.len() < m {
            self.container_b.resize(m, 0);
        }
        if self.b_subword_flags.len() < m {
            self.b_subword_flags.resize(m, 0);
        }
    }

    /// Interns token slices `a` and `b` into dense `u32` IDs in `O(n + m)`
    /// using reusable open-addressed scratch storage (zero heap allocations on
    /// steady-state calls and zero `unsafe`).
    pub(crate) fn intern_pair(&mut self, a: &[&str], b: &[&str]) {
        #[inline]
        fn hash_tok(s: &str) -> usize {
            let bytes = s.as_bytes();
            let mut h = bytes.len() as u64;
            for &byte in bytes {
                h = (h.rotate_left(5) ^ (byte as u64)).wrapping_mul(0x517cc1b727220a95);
            }
            h as usize
        }

        let n = a.len();
        let m = b.len();
        let cap = ((n + m).max(1) * 2).next_power_of_two();
        self.intern_slots.clear();
        self.intern_slots.resize(cap, u32::MAX);
        self.intern_rep.clear();
        self.ids_a.clear();
        self.ids_a.reserve(n);
        self.ids_b.clear();
        self.ids_b.reserve(m);

        let mask = cap - 1;
        for (i, &tok) in a.iter().enumerate() {
            let mut slot = hash_tok(tok) & mask;
            let id = loop {
                let entry = self.intern_slots[slot];
                if entry == u32::MAX {
                    let new_id = self.intern_rep.len() as u32;
                    self.intern_rep.push(i as u32);
                    self.intern_slots[slot] = new_id;
                    break new_id;
                }
                let r = self.intern_rep[entry as usize] as usize;
                if a[r] == tok {
                    break entry;
                }
                slot = (slot + 1) & mask;
            };
            self.ids_a.push(id);
        }

        for (j, &tok) in b.iter().enumerate() {
            let mut slot = hash_tok(tok) & mask;
            let id = loop {
                let entry = self.intern_slots[slot];
                if entry == u32::MAX {
                    let new_id = self.intern_rep.len() as u32;
                    self.intern_rep.push((n + j) as u32);
                    self.intern_slots[slot] = new_id;
                    break new_id;
                }
                let r = self.intern_rep[entry as usize] as usize;
                let rep_str = if r < n { a[r] } else { b[r - n] };
                if rep_str == tok {
                    break entry;
                }
                slot = (slot + 1) & mask;
            };
            self.ids_b.push(id);
        }
    }
}

thread_local! {
    static SCRATCH_ARENA: RefCell<LcsScratchArena> = RefCell::new(LcsScratchArena::default());
}

/// Default maximum token product cap (old tokens × new tokens) allowed for
/// word-level diffing before falling back.
pub const DEFAULT_TOKEN_PRODUCT_CAP: usize = 250_000;

thread_local! {
    static TOKEN_PRODUCT_CAP: std::cell::Cell<usize> = const { std::cell::Cell::new(DEFAULT_TOKEN_PRODUCT_CAP) };
}

/// Set the maximum token product cap (old tokens × new tokens) allowed for
/// word-level diffing before falling back.
pub fn set_token_product_cap(cap: usize) {
    TOKEN_PRODUCT_CAP.with(|c| c.set(cap));
}

/// Get the current token product cap.
pub fn token_product_cap() -> usize {
    TOKEN_PRODUCT_CAP.with(|c| c.get())
}
