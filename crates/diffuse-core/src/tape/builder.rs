//! Construction of alignment tapes from raw text strings via LCS alignment.

use diffuse_algo::DelimiterClassifier;
use diffuse_syntax::profile::LangProfile;

use crate::{
    lcs::{
        DEFAULT_TOKEN_PRODUCT_CAP, PrecomputedLcsContext, TokenContainerContext, char_len,
        char_slice, filter_container_and_subword_pairs, lcs_pairs_anchored_vec_with_ctx,
        lcs_pairs_anchored_vec_with_ctx_capped, raw_lcs_pairs_into_with_ctx, token_is_ws,
        tokenize_line,
    },
    tape::{AlignmentTape, TapeChunk},
    token::{
        TokenIdBuf, classify_whitespace, entropy_anchors_with_dyck,
        entropy_anchors_with_dyck_and_ids,
    },
};

#[inline]
fn truncate_for_trace(s: &str, max_len: usize) -> &str {
    match s.char_indices().nth(max_len) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
}

#[inline]
fn is_asymmetric_delim(classifier: &diffuse_algo::UniversalDelimiterClassifier, tok: &str) -> bool {
    matches!(
        classifier.classify(&tok),
        Some(diffuse_algo::DelimiterCategory::Open(_) | diffuse_algo::DelimiterCategory::Close(_))
    )
}

/// Dyck Partner Rehoming + Depth-Preserving Outward Container Lift pass.
///
/// 1. Re-homes a matched asymmetric delimiter `(oi, ni)` onto the true
///    unmatched Dyck partner of its matched counterpart when LCS accidentally
///    stole the closing (or opening) delimiter from an adjacent pure-edit
///    container (e.g., `Complex.real(args.get(0).re())` matching `get(0)`'s
///    `)` to `.re()`'s `)`).
/// 2. Lifts a matched balanced container pair `(o_open, n_open)` / `(o_close,
///    n_close)` outward onto an enclosing unmatched balanced pair on the
///    deeper side when doing so strictly reduces Dyck depth discordance while
///    keeping both outer endpoints flush against the adjacent matched
///    boundaries (zero new edit gaps — e.g., `new NumberExpr(tok.value());`
///    -> `new NumberExpr(Complex.real(tok.value()));`).
///
/// Preserves strict monotonicity of `sorted_pairs` and never breaks an
/// already-consistent matched delimiter pair.
fn rehome_and_lift_delimiters(
    ot: &[&str],
    nt: &[&str],
    d_old: &[u16],
    d_new: &[u16],
    classifier: &diffuse_algo::UniversalDelimiterClassifier,
    sorted_pairs: &mut [(usize, usize)],
) {
    if !sorted_pairs
        .iter()
        .any(|&(oi, _)| is_asymmetric_delim(classifier, ot[oi]))
    {
        return;
    }

    let mut p_old_stack = [None; 64];
    let mut p_old_vec = Vec::new();
    let p_old: &[Option<usize>] = if ot.len() <= 64 {
        diffuse_algo::compute_delimiter_partners_into(ot, classifier, &mut p_old_stack[..ot.len()]);
        &p_old_stack[..ot.len()]
    } else {
        p_old_vec.resize(ot.len(), None);
        diffuse_algo::compute_delimiter_partners_into(ot, classifier, &mut p_old_vec);
        &p_old_vec
    };

    let mut p_new_stack = [None; 64];
    let mut p_new_vec = Vec::new();
    let p_new: &[Option<usize>] = if nt.len() <= 64 {
        diffuse_algo::compute_delimiter_partners_into(nt, classifier, &mut p_new_stack[..nt.len()]);
        &p_new_stack[..nt.len()]
    } else {
        p_new_vec.resize(nt.len(), None);
        diffuse_algo::compute_delimiter_partners_into(nt, classifier, &mut p_new_vec);
        &p_new_vec
    };

    let mut old_m_stack = [None; 64];
    let mut old_m_vec = Vec::new();
    let old_to_new: &mut [Option<usize>] = if ot.len() <= 64 {
        &mut old_m_stack[..ot.len()]
    } else {
        old_m_vec.resize(ot.len(), None);
        &mut old_m_vec
    };

    let mut new_m_stack = [None; 64];
    let mut new_m_vec = Vec::new();
    let new_to_old: &mut [Option<usize>] = if nt.len() <= 64 {
        &mut new_m_stack[..nt.len()]
    } else {
        new_m_vec.resize(nt.len(), None);
        &mut new_m_vec
    };

    for &(oi, ni) in sorted_pairs.iter() {
        old_to_new[oi] = Some(ni);
        new_to_old[ni] = Some(oi);
    }

    loop {
        let mut changed = false;
        for idx in 0..sorted_pairs.len() {
            let (oi, ni) = sorted_pairs[idx];
            if !is_asymmetric_delim(classifier, ot[oi]) {
                continue;
            }
            if let Some(po) = p_old[oi]
                && let Some(pn_true) = old_to_new[po]
                && let Some(n_true) = p_new[pn_true]
                && n_true != ni
                && nt[n_true] == ot[oi]
                && new_to_old[n_true].is_none()
                && !p_new[ni].is_some_and(|pn_cur| new_to_old[pn_cur].is_some())
                && (idx == 0 || sorted_pairs[idx - 1].1 < n_true)
                && (idx + 1 == sorted_pairs.len() || n_true < sorted_pairs[idx + 1].1)
            {
                sorted_pairs[idx].1 = n_true;
                old_to_new[oi] = Some(n_true);
                new_to_old[ni] = None;
                new_to_old[n_true] = Some(oi);
                changed = true;
                continue;
            }
            if let Some(pn) = p_new[ni]
                && let Some(po_true) = new_to_old[pn]
                && let Some(o_true) = p_old[po_true]
                && o_true != oi
                && ot[o_true] == nt[ni]
                && old_to_new[o_true].is_none()
                && !p_old[oi].is_some_and(|po_cur| old_to_new[po_cur].is_some())
                && (idx == 0 || sorted_pairs[idx - 1].0 < o_true)
                && (idx + 1 == sorted_pairs.len() || o_true < sorted_pairs[idx + 1].0)
            {
                sorted_pairs[idx].0 = o_true;
                new_to_old[ni] = Some(o_true);
                old_to_new[oi] = None;
                old_to_new[o_true] = Some(ni);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    // Paired-delimiter depth-preserving outward lift.
    loop {
        let mut changed = false;
        for open_idx in 0..sorted_pairs.len() {
            let (o_open, n_open) = sorted_pairs[open_idx];
            if !matches!(
                classifier.classify(&ot[o_open]),
                Some(diffuse_algo::DelimiterCategory::Open(_))
            ) {
                continue;
            }
            let (Some(o_close), Some(n_close)) = (p_old[o_open], p_new[n_open]) else {
                continue;
            };
            if old_to_new[o_close] != Some(n_close) {
                continue;
            }
            let cur_diff = d_old[o_open].abs_diff(d_new[n_open]);
            if cur_diff == 0 {
                continue;
            }
            let Ok(close_idx) = sorted_pairs.binary_search_by_key(&o_close, |&(o, _)| o) else {
                continue;
            };

            if d_new[n_open] > d_old[o_open] {
                let left_bound = if open_idx == 0 {
                    0
                } else {
                    sorted_pairs[open_idx - 1].1 + 1
                };
                let right_bound = if close_idx + 1 == sorted_pairs.len() {
                    nt.len()
                } else {
                    sorted_pairs[close_idx + 1].1
                };
                let Some(cand_open) = (left_bound..n_open).find(|&k| !token_is_ws(nt[k])) else {
                    continue;
                };
                if nt[cand_open] != ot[o_open] {
                    continue;
                }
                let Some(cand_close) = p_new[cand_open] else {
                    continue;
                };
                if cand_close <= n_close
                    || cand_close >= right_bound
                    || nt[cand_close] != ot[o_close]
                    || new_to_old[cand_open].is_some()
                    || new_to_old[cand_close].is_some()
                    || (cand_close + 1..right_bound).any(|k| !token_is_ws(nt[k]))
                    || d_old[o_open].abs_diff(d_new[cand_open]) >= cur_diff
                {
                    continue;
                }
                sorted_pairs[open_idx].1 = cand_open;
                sorted_pairs[close_idx].1 = cand_close;
                old_to_new[o_open] = Some(cand_open);
                old_to_new[o_close] = Some(cand_close);
                new_to_old[n_open] = None;
                new_to_old[n_close] = None;
                new_to_old[cand_open] = Some(o_open);
                new_to_old[cand_close] = Some(o_close);
                changed = true;
            } else {
                let left_bound = if open_idx == 0 {
                    0
                } else {
                    sorted_pairs[open_idx - 1].0 + 1
                };
                let right_bound = if close_idx + 1 == sorted_pairs.len() {
                    ot.len()
                } else {
                    sorted_pairs[close_idx + 1].0
                };
                let Some(cand_open) = (left_bound..o_open).find(|&k| !token_is_ws(ot[k])) else {
                    continue;
                };
                if ot[cand_open] != nt[n_open] {
                    continue;
                }
                let Some(cand_close) = p_old[cand_open] else {
                    continue;
                };
                if cand_close <= o_close
                    || cand_close >= right_bound
                    || ot[cand_close] != nt[n_close]
                    || old_to_new[cand_open].is_some()
                    || old_to_new[cand_close].is_some()
                    || (cand_close + 1..right_bound).any(|k| !token_is_ws(ot[k]))
                    || d_old[cand_open].abs_diff(d_new[n_open]) >= cur_diff
                {
                    continue;
                }
                sorted_pairs[open_idx].0 = cand_open;
                sorted_pairs[close_idx].0 = cand_close;
                new_to_old[n_open] = Some(cand_open);
                new_to_old[n_close] = Some(cand_close);
                old_to_new[o_open] = None;
                old_to_new[o_close] = None;
                old_to_new[cand_open] = Some(n_open);
                old_to_new[cand_close] = Some(n_close);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

/// Dyck Partner Homomorphism + Pure-Edit Container Closure gate.
///
/// Purges matched asymmetric delimiters (`(`, `)`, `[`, `]`, `{`, `}`, etc.)
/// whose in-line Dyck partners exist on both sides, are unmatched on both
/// sides, and enclose zero matched non-whitespace tokens on at least one side.
/// Returns the purged `new` token indices so tail-recovery does not resurrect
/// them.
fn purge_partner_discordant_delimiters(
    ot: &[&str],
    nt: &[&str],
    classifier: &diffuse_algo::UniversalDelimiterClassifier,
    sorted_pairs: &mut Vec<(usize, usize)>,
) -> Vec<usize> {
    if !sorted_pairs
        .iter()
        .any(|&(oi, _)| is_asymmetric_delim(classifier, ot[oi]))
    {
        return Vec::new();
    }

    let mut p_old_stack = [None; 64];
    let mut p_old_vec = Vec::new();
    let p_old: &[Option<usize>] = if ot.len() <= 64 {
        diffuse_algo::compute_delimiter_partners_into(ot, classifier, &mut p_old_stack[..ot.len()]);
        &p_old_stack[..ot.len()]
    } else {
        p_old_vec.resize(ot.len(), None);
        diffuse_algo::compute_delimiter_partners_into(ot, classifier, &mut p_old_vec);
        &p_old_vec
    };

    let mut p_new_stack = [None; 64];
    let mut p_new_vec = Vec::new();
    let p_new: &[Option<usize>] = if nt.len() <= 64 {
        diffuse_algo::compute_delimiter_partners_into(nt, classifier, &mut p_new_stack[..nt.len()]);
        &p_new_stack[..nt.len()]
    } else {
        p_new_vec.resize(nt.len(), None);
        diffuse_algo::compute_delimiter_partners_into(nt, classifier, &mut p_new_vec);
        &p_new_vec
    };

    let mut old_m_stack = [false; 64];
    let mut old_m_vec = Vec::new();
    let old_matched: &mut [bool] = if ot.len() <= 64 {
        &mut old_m_stack[..ot.len()]
    } else {
        old_m_vec.resize(ot.len(), false);
        &mut old_m_vec
    };

    let mut new_m_stack = [false; 64];
    let mut new_m_vec = Vec::new();
    let new_matched: &mut [bool] = if nt.len() <= 64 {
        &mut new_m_stack[..nt.len()]
    } else {
        new_m_vec.resize(nt.len(), false);
        &mut new_m_vec
    };

    for &(oi, ni) in sorted_pairs.iter() {
        old_matched[oi] = true;
        new_matched[ni] = true;
    }

    let mut purged_new_delims = Vec::new();
    let mut to_remove = Vec::new();
    loop {
        to_remove.clear();
        for (idx, &(oi, ni)) in sorted_pairs.iter().enumerate() {
            if !is_asymmetric_delim(classifier, ot[oi]) {
                continue;
            }
            let (Some(po), Some(pn)) = (p_old[oi], p_new[ni]) else {
                continue;
            };
            if old_matched[po] || new_matched[pn] {
                continue;
            }
            let (old_lo, old_hi) = if oi < po { (oi + 1, po) } else { (po + 1, oi) };
            let (new_lo, new_hi) = if ni < pn { (ni + 1, pn) } else { (pn + 1, ni) };
            let old_empty = !(old_lo..old_hi).any(|k| old_matched[k] && !token_is_ws(ot[k]));
            let new_empty = !(new_lo..new_hi).any(|k| new_matched[k] && !token_is_ws(nt[k]));
            if old_empty || new_empty {
                to_remove.push(idx);
            }
        }
        if to_remove.is_empty() {
            break;
        }
        for &idx in to_remove.iter().rev() {
            let (oi, ni) = sorted_pairs.remove(idx);
            old_matched[oi] = false;
            new_matched[ni] = false;
            purged_new_delims.push(ni);
        }
    }

    purged_new_delims
}

impl<'a> AlignmentTape<'a> {
    /// Construct an alignment tape from old and new line text.
    pub fn from_texts(old_text: &'a str, new_text: &'a str, profile: Option<&LangProfile>) -> Self {
        Self::from_texts_with_cap(old_text, new_text, profile, DEFAULT_TOKEN_PRODUCT_CAP)
    }

    /// Construct an alignment tape from old and new line text with explicit
    /// token cap (including render-time Two-Part MDL polish coarsening).
    pub fn from_texts_with_cap(
        old_text: &'a str,
        new_text: &'a str,
        profile: Option<&LangProfile>,
        cap: usize,
    ) -> Self {
        Self::from_texts_with_cap_and_mode(
            old_text,
            new_text,
            profile,
            cap,
            crate::tape::mdl::CoarsenMode::RescueAndPolish,
        )
    }

    /// Construct an alignment tape for pair-evidence evaluation (rescue-only
    /// MDL coarsening, without render-time polish that could alter pairing
    /// island counts).
    pub(crate) fn from_texts_for_evidence(
        old_text: &'a str,
        new_text: &'a str,
        profile: Option<&LangProfile>,
        cap: usize,
    ) -> Self {
        Self::from_texts_with_cap_and_mode(
            old_text,
            new_text,
            profile,
            cap,
            crate::tape::mdl::CoarsenMode::RescueOnly,
        )
    }

    #[tracing::instrument(
        level = "debug",
        skip_all,
        fields(
            old = %truncate_for_trace(old_text, 40),
            new = %truncate_for_trace(new_text, 40),
            strategy = tracing::field::Empty,
            anchors = tracing::field::Empty,
            matched_chars = tracing::field::Empty,
            ratio = tracing::field::Empty
        )
    )]
    fn from_texts_with_cap_and_mode(
        old_text: &'a str,
        new_text: &'a str,
        profile: Option<&LangProfile>,
        cap: usize,
        coarsen_mode: crate::tape::mdl::CoarsenMode,
    ) -> Self {
        let mut tape = Self::default();

        if old_text.is_empty() && new_text.is_empty() {
            return tape;
        }
        if old_text == new_text {
            tape.push(TapeChunk::Keep(new_text));
            return tape;
        }

        let ot: Vec<&str> = tokenize_line(old_text).collect();
        let nt: Vec<&str> = tokenize_line(new_text).collect();
        let full_exceeds_cap = ot.len().saturating_mul(nt.len()) > cap;

        let mut prefix = 0usize;
        while prefix < ot.len() && prefix < nt.len() && ot[prefix] == nt[prefix] {
            prefix += 1;
        }
        if prefix > 0
            && (ot[prefix..].iter().all(|t| token_is_ws(t))
                != nt[prefix..].iter().all(|t| token_is_ws(t)))
        {
            while prefix > 0 && token_is_ws(ot[prefix - 1]) {
                prefix -= 1;
            }
        }

        let mut suffix = 0usize;
        while suffix < (ot.len() - prefix)
            && suffix < (nt.len() - prefix)
            && ot[ot.len() - 1 - suffix] == nt[nt.len() - 1 - suffix]
        {
            suffix += 1;
        }
        if suffix > 0
            && (ot[..ot.len() - suffix].iter().all(|t| token_is_ws(t))
                != nt[..nt.len() - suffix].iter().all(|t| token_is_ws(t)))
        {
            while suffix > 0 && token_is_ws(ot[ot.len() - suffix]) {
                suffix -= 1;
            }
        }

        let mut o_pos = 0usize;
        let mut o_spans = Vec::with_capacity(ot.len());
        for t in &ot {
            let len = char_len(t);
            o_spans.push((o_pos, o_pos + len));
            o_pos += len;
        }

        let mut n_pos = 0usize;
        let mut n_spans = Vec::with_capacity(nt.len());
        for t in &nt {
            let len = char_len(t);
            n_spans.push((n_pos, n_pos + len));
            n_pos += len;
        }

        let ot_last_eq_nt_last = !ot.is_empty() && !nt.is_empty() && ot.last() == nt.last();
        let ot_first_eq_nt_first = !ot.is_empty() && !nt.is_empty() && ot.first() == nt.first();

        let is_unambiguous_prefix =
            (prefix == ot.len() || prefix == nt.len()) && !ot_last_eq_nt_last;
        let is_unambiguous_suffix =
            (suffix == ot.len() || suffix == nt.len()) && !ot_first_eq_nt_first;

        // Anchors are computed lazily (see below): the pure prefix/suffix
        // branches never consult them, and the low-ratio fallback only needs
        // `has_anchors` when the ratio actually drops below threshold (rare).
        // Same decisions, none of the entropy/phrase/container work on the
        // common path.
        let mut anchors: Option<Vec<(usize, usize)>> = None;

        // Compute Dyck depth & enclosing container once per line (stack-backed
        // for the common <= 64-token case) and share across anchor detection,
        // Gotoh DP, and Level-B container filtering.
        let classifier = diffuse_algo::UniversalDelimiterClassifier;
        let mut d_old_stack = [0u16; 64];
        let mut c_old_stack = [0u8; 64];
        let mut d_old_vec = Vec::new();
        let mut c_old_vec = Vec::new();
        let (d_old, c_old): (&[u16], &[u8]) = if ot.len() <= 64 {
            diffuse_algo::track_depths_and_enclosing_into(
                &[],
                &ot,
                &classifier,
                &mut d_old_stack[..ot.len()],
                &mut c_old_stack[..ot.len()],
            );
            (&d_old_stack[..ot.len()], &c_old_stack[..ot.len()])
        } else {
            d_old_vec.resize(ot.len(), 0);
            c_old_vec.resize(ot.len(), 0);
            diffuse_algo::track_depths_and_enclosing_into(
                &[],
                &ot,
                &classifier,
                &mut d_old_vec,
                &mut c_old_vec,
            );
            (&d_old_vec, &c_old_vec)
        };

        let mut d_new_stack = [0u16; 64];
        let mut c_new_stack = [0u8; 64];
        let mut d_new_vec = Vec::new();
        let mut c_new_vec = Vec::new();
        let (d_new, c_new): (&[u16], &[u8]) = if nt.len() <= 64 {
            diffuse_algo::track_depths_and_enclosing_into(
                &[],
                &nt,
                &classifier,
                &mut d_new_stack[..nt.len()],
                &mut c_new_stack[..nt.len()],
            );
            (&d_new_stack[..nt.len()], &c_new_stack[..nt.len()])
        } else {
            d_new_vec.resize(nt.len(), 0);
            c_new_vec.resize(nt.len(), 0);
            diffuse_algo::track_depths_and_enclosing_into(
                &[],
                &nt,
                &classifier,
                &mut d_new_vec,
                &mut c_new_vec,
            );
            (&d_new_vec, &c_new_vec)
        };

        let span = tracing::Span::current();
        let mut sorted_pairs = if is_unambiguous_prefix {
            span.record("strategy", "pure_prefix");
            let mut pairs = Vec::with_capacity(prefix);
            for i in 0..prefix {
                pairs.push((i, i));
            }
            pairs
        } else if is_unambiguous_suffix {
            span.record("strategy", "pure_suffix");
            let mut pairs = Vec::with_capacity(suffix);
            for k in 0..suffix {
                pairs.push((ot.len() - suffix + k, nt.len() - suffix + k));
            }
            pairs
        } else if full_exceeds_cap {
            let old_mid_end = ot.len() - suffix;
            let new_mid_end = nt.len() - suffix;
            let mid_old = old_mid_end - prefix;
            let mid_new = new_mid_end - prefix;
            if mid_old == 0 || mid_new == 0 {
                span.record("strategy", "trimmed_affix");
                let mut pairs = Vec::with_capacity(prefix + suffix);
                for i in 0..prefix {
                    pairs.push((i, i));
                }
                for k in 0..suffix {
                    pairs.push((old_mid_end + k, new_mid_end + k));
                }
                pairs
            } else {
                let mid_ot = &ot[prefix..old_mid_end];
                let mid_nt = &nt[prefix..new_mid_end];
                let mut ids_old = TokenIdBuf::new();
                let mut ids_new = TokenIdBuf::new();
                let computed = entropy_anchors_with_dyck_and_ids(
                    mid_ot,
                    mid_nt,
                    profile,
                    &d_old[prefix..old_mid_end],
                    &c_old[prefix..old_mid_end],
                    &d_new[prefix..new_mid_end],
                    &c_new[prefix..new_mid_end],
                    &mut ids_old,
                    &mut ids_new,
                );
                let ctx = PrecomputedLcsContext {
                    depth_a: &d_old[prefix..old_mid_end],
                    depth_b: &d_new[prefix..new_mid_end],
                    container_a: &c_old[prefix..old_mid_end],
                    container_b: &c_new[prefix..new_mid_end],
                    ids_a: &ids_old,
                    ids_b: &ids_new,
                };
                let mid_pairs = if !computed.is_empty() {
                    span.record("anchors", tracing::field::debug(&computed));
                    span.record("strategy", "trimmed_anchored");
                    lcs_pairs_anchored_vec_with_ctx_capped(
                        mid_ot,
                        mid_nt,
                        &computed,
                        Some(ctx),
                        cap,
                    )
                } else if mid_old.saturating_mul(mid_new) <= cap {
                    span.record("strategy", "trimmed_raw");
                    let mut v = Vec::with_capacity(mid_old.min(mid_new));
                    raw_lcs_pairs_into_with_ctx(
                        mid_ot,
                        mid_nt,
                        &ot[..prefix],
                        &nt[..prefix],
                        ot.get(old_mid_end).copied(),
                        nt.get(new_mid_end).copied(),
                        Some(ctx),
                        0,
                        0,
                        &mut v,
                    );
                    Some(v)
                } else {
                    None
                };
                let Some(mid_pairs) = mid_pairs else {
                    if !old_text.is_empty() {
                        tape.push(TapeChunk::Strike(old_text));
                    }
                    if !new_text.is_empty() {
                        tape.push(TapeChunk::Fill(new_text));
                    }
                    return tape;
                };
                let mut pairs = Vec::with_capacity(prefix + mid_pairs.len() + suffix);
                for i in 0..prefix {
                    pairs.push((i, i));
                }
                for (mi, mj) in mid_pairs {
                    pairs.push((mi + prefix, mj + prefix));
                }
                for k in 0..suffix {
                    pairs.push((old_mid_end + k, new_mid_end + k));
                }
                anchors = Some(
                    computed
                        .into_iter()
                        .map(|(ai, bi)| (ai + prefix, bi + prefix))
                        .collect(),
                );
                pairs
            }
        } else {
            let mut ids_old = TokenIdBuf::new();
            let mut ids_new = TokenIdBuf::new();
            let computed = entropy_anchors_with_dyck_and_ids(
                &ot,
                &nt,
                profile,
                d_old,
                c_old,
                d_new,
                c_new,
                &mut ids_old,
                &mut ids_new,
            );
            let ctx = PrecomputedLcsContext {
                depth_a: d_old,
                depth_b: d_new,
                container_a: c_old,
                container_b: c_new,
                ids_a: &ids_old,
                ids_b: &ids_new,
            };
            let has_anchors = !computed.is_empty();
            let pairs = if has_anchors {
                span.record("anchors", tracing::field::debug(&computed));
                span.record("strategy", "anchored");
                lcs_pairs_anchored_vec_with_ctx(&ot, &nt, &computed, Some(ctx))
            } else {
                span.record("strategy", "raw");
                let mut v = Vec::with_capacity(ot.len().min(nt.len()));
                raw_lcs_pairs_into_with_ctx(
                    &ot,
                    &nt,
                    &[],
                    &[],
                    None,
                    None,
                    Some(ctx),
                    0,
                    0,
                    &mut v,
                );
                v
            };
            anchors = Some(computed);
            pairs
        };

        // Level B defense-in-depth: Delimiter Container Invariance & Subword
        // Cohesion. Purge any matched pair where both tokens sit inside active
        // but mismatched delimiter containers (e.g. `()` vs `{}` or `[]` vs
        // `()`). Also purge any subword match with discordant boundary context
        // across differing container depths or enclosing containers, which
        // would slice compound identifiers open across container boundaries.
        filter_container_and_subword_pairs(
            &mut sorted_pairs,
            &TokenContainerContext {
                tokens: &ot,
                containers: c_old,
                depths: d_old,
                lines: None,
            },
            &TokenContainerContext {
                tokens: &nt,
                containers: c_new,
                depths: d_new,
                lines: None,
            },
        );

        // Delimiter Container Invariance & Inner Salience Admission Gate.
        // Purge any delimiter pair where:
        // 1. The caller expression sits inside incompatible container contexts
        //    (e.g. Paren in `Vec::with_capacity` vs Bracket in `vec![...]`).
        // 2. The container contents share NO common salient tokens across
        //    distinct callers (e.g. `is_none()` vs `is_some_and(|c|
        //    c.is_quoted())`, or `foo(a)` vs `bar(b)`).
        let find_matching_close = |tokens: &[&str], open_idx: usize| -> Option<usize> {
            let cat = classifier.classify(&tokens[open_idx])?;
            let open_id = match cat {
                diffuse_algo::DelimiterCategory::Open(id) => id,
                _ => return None,
            };
            let mut depth = 1usize;
            for (offset, &tok) in tokens[open_idx + 1..].iter().enumerate() {
                match classifier.classify(&tok) {
                    Some(diffuse_algo::DelimiterCategory::Open(id)) if id == open_id => {
                        depth += 1;
                    }
                    Some(diffuse_algo::DelimiterCategory::Close(id)) if id == open_id => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(open_idx + 1 + offset);
                        }
                    }
                    _ => {}
                }
            }
            None
        };

        let mut purged_indices = Vec::new();
        for (i, &(o1, n1)) in sorted_pairs.iter().enumerate() {
            if let Some(diffuse_algo::DelimiterCategory::Open(id_old)) =
                classifier.classify(&ot[o1])
                && let Some(diffuse_algo::DelimiterCategory::Open(id_new)) =
                    classifier.classify(&nt[n1])
                && id_old == id_new
            {
                let close_old = find_matching_close(&ot, o1);
                let close_new = find_matching_close(&nt, n1);
                if let (Some(o2), Some(n2)) = (close_old, close_new)
                    && let Some(j) = sorted_pairs.iter().position(|&(o, n)| o == o2 && n == n2)
                {
                    let prev_caller_a = (0..o1).rev().find(|&idx| !token_is_ws(ot[idx]));
                    let prev_caller_b = (0..n1).rev().find(|&idx| !token_is_ws(nt[idx]));
                    let has_caller_a =
                        prev_caller_a.is_some_and(|pa| crate::lcs::is_subword_token(ot[pa]));
                    let has_caller_b =
                        prev_caller_b.is_some_and(|pb| crate::lcs::is_subword_token(nt[pb]));

                    if has_caller_a && has_caller_b {
                        let pa = prev_caller_a.unwrap();
                        let pb = prev_caller_b.unwrap();

                        let is_empty_old = o2 == o1 + 1;
                        let is_empty_new = n2 == n1 + 1;

                        if is_empty_old && is_empty_new {
                            // Condition A: Incompatible caller containers for
                            // empty delimiter pairs
                            let c_caller_a = crate::token::ContainerKind::from_id(c_old[pa]);
                            let c_caller_b = crate::token::ContainerKind::from_id(c_new[pb]);
                            if !crate::token::ContainerKind::is_compatible_with(
                                c_caller_a, c_caller_b,
                            ) {
                                purged_indices.push(i);
                                purged_indices.push(j);
                                continue;
                            }
                        } else if is_empty_old != is_empty_new {
                            // Condition B: An empty delimiter pair cannot match
                            // against a non-empty container across distinct
                            // call sites. Function declarations (`fn
                            // foo(...)` vs `fn bar()`) share formal
                            // parameter list boundaries and are exempt.
                            let is_fn_decl = |tokens: &[&str], subword_idx: usize| -> bool {
                                let mut idx = subword_idx;
                                while idx > 0 && crate::lcs::is_subword_token(tokens[idx - 1]) {
                                    idx -= 1;
                                }
                                let prev = (0..idx).rev().find(|&i| !token_is_ws(tokens[i]));
                                prev.is_some_and(|p| tokens[p] == "fn")
                            };

                            let is_fn_decl_a = is_fn_decl(&ot, pa);
                            let is_fn_decl_b = is_fn_decl(&nt, pb);

                            if !(is_fn_decl_a && is_fn_decl_b) {
                                let same_caller =
                                    ot[pa] == nt[pb] && sorted_pairs.contains(&(pa, pb));
                                if !same_caller {
                                    purged_indices.push(i);
                                    purged_indices.push(j);
                                    continue;
                                }
                            }
                        }
                    }
                }
            }
        }

        // Depth Discordance & Bilateral Grounding Gate.
        // Purge any matched pair at discordant Dyck container depths across
        // distinct enclosing callers that lacks external supporting matches.
        for (i, &(oi, ni)) in sorted_pairs.iter().enumerate() {
            if token_is_ws(ot[oi]) || classifier.classify(&ot[oi]).is_some() {
                continue;
            }
            let is_quoted = crate::token::ContainerKind::from_id(c_old[oi])
                .is_some_and(|c| c.is_quoted())
                || crate::token::ContainerKind::from_id(c_new[ni]).is_some_and(|c| c.is_quoted());
            if is_quoted {
                continue;
            }

            let depth_discordant = d_old[oi] != d_new[ni]
                && d_old[oi] >= 1
                && d_new[ni] >= 1
                && crate::token::get_enclosing_caller(&ot, oi)
                    != crate::token::get_enclosing_caller(&nt, ni);

            if depth_discordant {
                let mut left_bound_a = oi;
                while left_bound_a > 0
                    && (crate::lcs::is_subword_token(ot[left_bound_a - 1])
                        || ot[left_bound_a - 1] == "::")
                {
                    left_bound_a -= 1;
                }
                let mut left_bound_b = ni;
                while left_bound_b > 0
                    && (crate::lcs::is_subword_token(nt[left_bound_b - 1])
                        || nt[left_bound_b - 1] == "::")
                {
                    left_bound_b -= 1;
                }

                let mut right_bound_a = oi + 1;
                while right_bound_a < ot.len()
                    && (crate::lcs::is_subword_token(ot[right_bound_a])
                        || ot[right_bound_a] == "::")
                {
                    right_bound_a += 1;
                }
                let mut right_bound_b = ni + 1;
                while right_bound_b < nt.len()
                    && (crate::lcs::is_subword_token(nt[right_bound_b])
                        || nt[right_bound_b] == "::")
                {
                    right_bound_b += 1;
                }

                let is_support_token = |tok: &str| {
                    !token_is_ws(tok)
                        && classifier.classify(&tok).is_none()
                        && (crate::lcs::token_is_alnum(tok)
                            || profile.is_some_and(|p| p.is_operator_anchor(tok)))
                        && !crate::token::is_function_word(tok)
                };

                let left_supported = sorted_pairs
                    .iter()
                    .any(|&(o, n)| o < left_bound_a && n < left_bound_b && is_support_token(ot[o]));
                let right_supported = sorted_pairs.iter().any(|&(o, n)| {
                    o >= right_bound_a && n >= right_bound_b && is_support_token(ot[o])
                });

                if !left_supported && !right_supported {
                    purged_indices.push(i);
                }
            }
        }

        if !purged_indices.is_empty() {
            purged_indices.sort_unstable();
            purged_indices.dedup();
            for &idx in purged_indices.iter().rev() {
                sorted_pairs.remove(idx);
            }
        }

        let purged_new_delims = if coarsen_mode == crate::tape::mdl::CoarsenMode::RescueAndPolish {
            purge_partner_discordant_delimiters(&ot, &nt, &classifier, &mut sorted_pairs)
        } else {
            Vec::new()
        };

        // Level 2 MDL coarsening: prune overfitting interior matched bridges
        // when the raw alignment fails Two-Part MDL compression over H0 and a
        // simpler coarsening recovers a compressing backbone (`net_bits > 0`).
        let mdl_coarsened = crate::tape::mdl::prune_interior_pairs_mdl(
            &ot,
            &nt,
            prefix,
            suffix,
            &mut sorted_pairs,
            coarsen_mode,
        );

        if coarsen_mode == crate::tape::mdl::CoarsenMode::RescueAndPolish {
            rehome_and_lift_delimiters(&ot, &nt, d_old, d_new, &classifier, &mut sorted_pairs);
        }

        let token_weight = |tokens: &[&str], idx: usize| -> f64 {
            let t = tokens[idx];
            if !token_is_ws(t) {
                char_len(t) as f64
            } else {
                classify_whitespace(tokens, idx).token_weight(char_len(t))
            }
        };
        let matched_chars: f64 = sorted_pairs
            .iter()
            .map(|&(i, j)| {
                let w_old = token_weight(&ot, i);
                let w_new = token_weight(&nt, j);
                w_old.min(w_new)
            })
            .sum();
        let new_weight: f64 = (0..nt.len()).map(|j| token_weight(&nt, j)).sum();
        let ratio = if new_weight > 0.0 {
            matched_chars / new_weight
        } else {
            0.0
        };
        span.record("matched_chars", matched_chars);
        span.record("ratio", ratio);

        if ratio < 0.25 && old_text.trim() != new_text.trim() {
            // Anchors were skipped on the pure-prefix/suffix fast paths;
            // compute them only now that the fallback test actually needs
            // `has_anchors` (reordered short-circuit, identical outcome).
            let has_anchors = match anchors {
                Some(ref computed) => !computed.is_empty(),
                None => !entropy_anchors_with_dyck(&ot, &nt, profile, d_old, c_old, d_new, c_new)
                    .is_empty(),
            };
            if !has_anchors {
                tracing::debug!(
                    ratio,
                    "Subword match ratio below threshold, falling back to whole-line diff"
                );
                if !old_text.is_empty() {
                    tape.push(TapeChunk::Strike(old_text));
                }
                if !new_text.is_empty() {
                    tape.push(TapeChunk::Fill(new_text));
                }
                return tape;
            }
        }

        let mut old_tok_idx = 0usize;
        let mut new_tok_idx = 0usize;

        let emit_gap = |tape: &mut AlignmentTape<'a>,
                        old_from: usize,
                        old_to: usize,
                        new_from: usize,
                        new_to: usize| {
            let has_old = old_to > old_from;
            let has_new = new_to > new_from;

            if !mdl_coarsened
                && has_old
                && has_new
                && (new_to == nt.len() || nt[new_to..].iter().all(|t| token_is_ws(t)))
            {
                let new_tail_opt = (new_from..new_to).rev().find(|&idx| !token_is_ws(nt[idx]));
                if let Some(new_tail_idx) = new_tail_opt
                    && !purged_new_delims.contains(&new_tail_idx)
                {
                    let tail_token = nt[new_tail_idx];
                    let old_match_opt = (old_from..old_to).find(|&idx| ot[idx] == tail_token);
                    if let Some(old_match_idx) = old_match_opt {
                        let mut o_m_start = old_match_idx;
                        let mut n_m_start = new_tail_idx;
                        if o_m_start > old_from
                            && n_m_start > new_from
                            && token_is_ws(ot[o_m_start - 1])
                            && ot[o_m_start - 1] == nt[n_m_start - 1]
                        {
                            o_m_start -= 1;
                            n_m_start -= 1;
                        }
                        let o_m_end = old_match_idx + 1;
                        let n_m_end = new_tail_idx + 1;

                        let old_keep =
                            char_slice(old_text, o_spans[o_m_start].0, o_spans[o_m_end - 1].1);
                        let new_keep =
                            char_slice(new_text, n_spans[n_m_start].0, n_spans[n_m_end - 1].1);

                        if old_keep == new_keep && !old_keep.is_empty() {
                            if o_m_start > old_from {
                                let strike_before = char_slice(
                                    old_text,
                                    o_spans[old_from].0,
                                    o_spans[o_m_start - 1].1,
                                );
                                if !strike_before.is_empty() {
                                    tape.push(TapeChunk::Strike(strike_before));
                                }
                            }
                            if n_m_start > new_from {
                                let fill_before = char_slice(
                                    new_text,
                                    n_spans[new_from].0,
                                    n_spans[n_m_start - 1].1,
                                );
                                if !fill_before.is_empty() {
                                    tape.push(TapeChunk::Fill(fill_before));
                                }
                            }

                            tape.push(TapeChunk::Keep(new_keep));

                            if old_to > o_m_end {
                                let strike_after =
                                    char_slice(old_text, o_spans[o_m_end].0, o_spans[old_to - 1].1);
                                if !strike_after.is_empty() {
                                    tape.push(TapeChunk::Strike(strike_after));
                                }
                            }
                            if new_to > n_m_end {
                                let fill_after =
                                    char_slice(new_text, n_spans[n_m_end].0, n_spans[new_to - 1].1);
                                if !fill_after.is_empty() {
                                    tape.push(TapeChunk::Fill(fill_after));
                                }
                            }
                            return;
                        }
                    }
                }
            }

            if has_old {
                let o_slice = char_slice(old_text, o_spans[old_from].0, o_spans[old_to - 1].1);
                tape.push(TapeChunk::Strike(o_slice));
            }
            if has_new {
                let n_slice = char_slice(new_text, n_spans[new_from].0, n_spans[new_to - 1].1);
                tape.push(TapeChunk::Fill(n_slice));
            }
        };

        for &(oi, ni) in &sorted_pairs {
            if old_tok_idx < oi || new_tok_idx < ni {
                emit_gap(&mut tape, old_tok_idx, oi, new_tok_idx, ni);
            }
            tape.push(TapeChunk::Keep(nt[ni]));
            old_tok_idx = oi + 1;
            new_tok_idx = ni + 1;
        }

        if old_tok_idx < ot.len() || new_tok_idx < nt.len() {
            emit_gap(&mut tape, old_tok_idx, ot.len(), new_tok_idx, nt.len());
        }

        crate::ensure!(
            tape.project_old() == old_text,
            "AlignmentTape project_old must equal old_text: expected {:?}, got {:?}",
            old_text,
            tape.project_old()
        );
        crate::ensure!(
            tape.project_new() == new_text,
            "AlignmentTape project_new must equal new_text: expected {:?}, got {:?}",
            new_text,
            tape.project_new()
        );

        tape
    }
}

#[cfg(test)]
mod tests;
