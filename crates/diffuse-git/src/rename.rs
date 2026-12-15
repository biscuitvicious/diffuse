//! Parallel, exact-pruned rename detection for commit-range tree diffs.
//!
//! Replays `gix_diff::rewrites::Tracker` pairing semantics (exact-OID matching
//! followed by byte-weighted Myers similarity with identical tie-breaks and
//! sequential greedy claiming) while eliminating the $O(D \times A)$ serial
//! Myers bottleneck via two exact mathematical upper bounds — a constant-time
//! byte-length ratio bound and a linear-time sorted line-multiset overlap
//! bound — before running `gix` Myers in parallel on surviving candidate pairs.

use std::{cmp::Ordering, ffi::OsString};

use gix::{
    bstr::{BString, ByteSlice},
    diff::blob::{Algorithm, Diff, InternedInput, sources::byte_lines},
    object::tree::{EntryKind, EntryMode, diff::ChangeDetached},
};
use rayon::prelude::*;

use crate::{
    path::bstr_to_path_buf,
    status::{GitFileStatus, is_binary_buf, pathspecs_match},
};

/// Resolve raw tree-to-tree changes into [`GitFileStatus`] entries using
/// parallel, exact-pruned rename matching when `rewrites` is enabled.
pub(crate) fn resolve_tree_changes_with_renames(
    repo: &gix::Repository,
    raw_changes: Vec<ChangeDetached>,
    rewrites: Option<gix::diff::Rewrites>,
    pathspecs: &[OsString],
) -> Vec<GitFileStatus> {
    let mut statuses = Vec::new();
    let mut items = Vec::new();

    for change in raw_changes {
        match change {
            ChangeDetached::Modification {
                location,
                previous_entry_mode,
                entry_mode,
                previous_id,
                id,
            } => {
                if entry_mode.is_tree() || previous_entry_mode.is_tree() {
                    continue;
                }
                let path = bstr_to_path_buf(location.as_bstr());
                if pathspecs_match(&path, pathspecs) {
                    let st = if previous_id == id && previous_entry_mode != entry_mode {
                        diffuse_parse::FileStatus::ModeChanged
                    } else {
                        diffuse_parse::FileStatus::Modified
                    };
                    statuses.push(GitFileStatus {
                        path,
                        old_path: None,
                        status: st,
                        is_binary: false,
                        old_mode: Some(format!("{:o}", previous_entry_mode.value())),
                        new_mode: Some(format!("{:o}", entry_mode.value())),
                        old_id: Some(previous_id),
                        new_id: Some(id),
                        submodule_dirty: false,
                    });
                }
            }
            ChangeDetached::Addition {
                location,
                entry_mode,
                id,
                ..
            } => {
                if entry_mode.is_tree() {
                    continue;
                }
                items.push(PendingItem {
                    location,
                    entry_mode,
                    id,
                    is_addition: true,
                    emitted: false,
                });
            }
            ChangeDetached::Deletion {
                location,
                entry_mode,
                id,
                ..
            } => {
                if entry_mode.is_tree() {
                    continue;
                }
                items.push(PendingItem {
                    location,
                    entry_mode,
                    id,
                    is_addition: false,
                    emitted: false,
                });
            }
            ChangeDetached::Rewrite { .. } => {}
        }
    }

    if let Some(rw) = rewrites {
        let has_add = items.iter().any(|i| i.is_addition);
        let has_del = items.iter().any(|i| !i.is_addition);

        if has_add && has_del {
            // Match `gix_diff::rewrites::Tracker::sort_items_by_id_and_location`:
            // primary sort by object ID, then path, then kind (Deletion <
            // Addition), then entry mode.
            items.sort_by(|a, b| {
                a.id.cmp(&b.id)
                    .then_with(|| a.location.cmp(&b.location))
                    .then_with(|| a.is_addition.cmp(&b.is_addition))
                    .then_with(|| a.entry_mode.cmp(&b.entry_mode))
            });

            match_exact_oid_renames(&mut items, rw.track_empty, pathspecs, &mut statuses);

            if let Some(percentage) = rw.percentage
                && percentage < 1.0
            {
                match_fuzzy_blob_renames(
                    repo,
                    &mut items,
                    percentage,
                    rw.limit,
                    rw.track_empty,
                    pathspecs,
                    &mut statuses,
                );
            }
        }

        items.sort_by(|a, b| a.location.cmp(&b.location));
    }

    for item in items.into_iter().filter(|i| !i.emitted) {
        let path = bstr_to_path_buf(item.location.as_bstr());
        if pathspecs_match(&path, pathspecs) {
            let (status, old_mode, new_mode, old_id, new_id) = if item.is_addition {
                (
                    diffuse_parse::FileStatus::Added,
                    None,
                    Some(format!("{:o}", item.entry_mode.value())),
                    None,
                    Some(item.id),
                )
            } else {
                (
                    diffuse_parse::FileStatus::Deleted,
                    Some(format!("{:o}", item.entry_mode.value())),
                    None,
                    Some(item.id),
                    None,
                )
            };
            statuses.push(GitFileStatus {
                path,
                old_path: None,
                status,
                is_binary: false,
                old_mode,
                new_mode,
                old_id,
                new_id,
                submodule_dirty: false,
            });
        }
    }

    statuses
}

struct PendingItem {
    location: BString,
    entry_mode: EntryMode,
    id: gix::ObjectId,
    is_addition: bool,
    emitted: bool,
}

struct BlobSignature {
    data: Vec<u8>,
    is_binary: bool,
    /// Sorted `(fnv1a_hash, byte_len)` entries for each line in `data`.
    lines: Vec<(u64, u32)>,
}

fn match_exact_oid_renames(
    items: &mut [PendingItem],
    track_empty: bool,
    pathspecs: &[OsString],
    statuses: &mut Vec<GitFileStatus>,
) {
    let del_indices: Vec<usize> = items
        .iter()
        .enumerate()
        .filter_map(|(idx, it)| (!it.is_addition).then_some(idx))
        .collect();

    for dst_idx in 0..items.len() {
        if !items[dst_idx].is_addition || items[dst_idx].emitted {
            continue;
        }
        let dst_id = items[dst_idx].id;
        if !track_empty && is_empty_blob(dst_id) {
            continue;
        }
        let start = del_indices.partition_point(|&i| items[i].id < dst_id);
        let end = del_indices.partition_point(|&i| items[i].id <= dst_id);
        if start == end {
            continue;
        }
        let dst_name = path_basename(&items[dst_idx].location);
        let dst_mode = items[dst_idx].entry_mode;
        let mut chosen = None;
        for &src_idx in &del_indices[start..end] {
            if items[src_idx].emitted
                || !entry_modes_compatible(dst_mode, items[src_idx].entry_mode)
            {
                continue;
            }
            if path_basename(&items[src_idx].location) == dst_name {
                chosen = Some(src_idx);
                break;
            }
            chosen.get_or_insert(src_idx);
        }
        if let Some(src_idx) = chosen {
            emit_rename(&items[src_idx], &items[dst_idx], pathspecs, statuses);
            items[src_idx].emitted = true;
            items[dst_idx].emitted = true;
        }
    }
}

fn match_fuzzy_blob_renames(
    repo: &gix::Repository,
    items: &mut [PendingItem],
    percentage: f32,
    limit: usize,
    track_empty: bool,
    pathspecs: &[OsString],
    statuses: &mut Vec<GitFileStatus>,
) {
    let (num_src, num_dst) =
        items
            .iter()
            .filter(|it| !it.emitted)
            .fold((0usize, 0usize), |(src, dst), it| {
                if it.is_addition {
                    (src, dst + 1)
                } else {
                    (src + 1, dst)
                }
            });
    if limit_is_exceeded(num_src, num_dst, limit) {
        return;
    }

    let rem_srcs: Vec<usize> = items
        .iter()
        .enumerate()
        .filter_map(|(i, it)| {
            (!it.emitted
                && !it.is_addition
                && it.entry_mode.is_blob()
                && (track_empty || !is_empty_blob(it.id)))
            .then_some(i)
        })
        .collect();
    let rem_dsts: Vec<usize> = items
        .iter()
        .enumerate()
        .filter_map(|(i, it)| {
            (!it.emitted
                && it.is_addition
                && it.entry_mode.is_blob()
                && (track_empty || !is_empty_blob(it.id)))
            .then_some(i)
        })
        .collect();

    if rem_srcs.is_empty() || rem_dsts.is_empty() {
        return;
    }

    let sync_repo = repo.clone().into_sync();
    let src_blobs = load_blob_signatures(&sync_repo, items, &rem_srcs);
    let dst_blobs = load_blob_signatures(&sync_repo, items, &rem_dsts);

    // Evaluate all destination candidates in parallel; each pair must pass the
    // exact size bound and exact line-multiset bound before running Myers.
    let dst_matches: Vec<Vec<(usize, f32)>> = (0..rem_dsts.len())
        .into_par_iter()
        .map(|d_pos| {
            let dst_blob = &dst_blobs[d_pos];
            if dst_blob.is_binary || dst_blob.data.is_empty() {
                return Vec::new();
            }
            let new_len = dst_blob.data.len();
            let mut candidates = Vec::new();
            for (s_pos, &src_idx) in rem_srcs.iter().enumerate() {
                let src_blob = &src_blobs[s_pos];
                if src_blob.is_binary || src_blob.data.is_empty() {
                    continue;
                }
                let old_len = src_blob.data.len();
                if !size_upper_bound_passes(old_len, new_len, percentage) {
                    continue;
                }
                let max_len = old_len.max(new_len);
                let overlap_ub = line_multiset_overlap_bytes(&src_blob.lines, &dst_blob.lines);
                if (overlap_ub as f32) / (max_len as f32) < percentage {
                    continue;
                }
                let sim = myers_similarity(&src_blob.data, &dst_blob.data);
                if sim >= percentage {
                    candidates.push((src_idx, sim));
                }
            }
            candidates
        })
        .collect();

    // Replay deterministic sequential greedy selection matching `gix` Tracker:
    // highest similarity wins, tie-broken by matching basename, then source
    // order.
    for (d_pos, &dst_idx) in rem_dsts.iter().enumerate() {
        let dst_name = path_basename(&items[dst_idx].location);
        let mut best: Option<(usize, f32, bool)> = None;
        for &(src_idx, sim) in &dst_matches[d_pos] {
            if items[src_idx].emitted {
                continue;
            }
            let same_name = path_basename(&items[src_idx].location) == dst_name;
            let is_better =
                best.is_none_or(|(_, best_sim, best_same)| match sim.total_cmp(&best_sim) {
                    Ordering::Greater => true,
                    Ordering::Equal => same_name && !best_same,
                    Ordering::Less => false,
                });
            if is_better {
                best = Some((src_idx, sim, same_name));
            }
        }
        if let Some((src_idx, _, _)) = best {
            emit_rename(&items[src_idx], &items[dst_idx], pathspecs, statuses);
            items[src_idx].emitted = true;
            items[dst_idx].emitted = true;
        }
    }
}

fn load_blob_signatures(
    sync_repo: &gix::ThreadSafeRepository,
    items: &[PendingItem],
    indices: &[usize],
) -> Vec<BlobSignature> {
    indices
        .par_iter()
        .map_init(
            || sync_repo.to_thread_local(),
            |local_repo, &idx| {
                let data = local_repo
                    .find_object(items[idx].id)
                    .map(|o| o.data.to_vec())
                    .unwrap_or_default();
                let is_binary = is_binary_buf(&data);
                let lines = if is_binary || data.is_empty() {
                    Vec::new()
                } else {
                    build_line_multiset(&data)
                };
                BlobSignature {
                    data,
                    is_binary,
                    lines,
                }
            },
        )
        .collect()
}

fn emit_rename(
    src: &PendingItem,
    dst: &PendingItem,
    pathspecs: &[OsString],
    statuses: &mut Vec<GitFileStatus>,
) {
    let path = bstr_to_path_buf(dst.location.as_bstr());
    let old_path = Some(bstr_to_path_buf(src.location.as_bstr()));
    if pathspecs_match(&path, pathspecs)
        || old_path
            .as_ref()
            .is_some_and(|p| pathspecs_match(p, pathspecs))
    {
        statuses.push(GitFileStatus {
            path,
            old_path,
            status: diffuse_parse::FileStatus::Renamed,
            is_binary: false,
            old_mode: None,
            new_mode: Some(format!("{:o}", dst.entry_mode.value())),
            old_id: Some(src.id),
            new_id: Some(dst.id),
            submodule_dirty: false,
        });
    }
}

#[inline]
fn is_empty_blob(id: gix::ObjectId) -> bool {
    id == gix::ObjectId::empty_blob(id.kind())
}

#[inline]
fn entry_modes_compatible(a: EntryMode, b: EntryMode) -> bool {
    matches!(
        (a.kind(), b.kind()),
        (
            EntryKind::Blob | EntryKind::BlobExecutable,
            EntryKind::Blob | EntryKind::BlobExecutable
        ) | (EntryKind::Link, EntryKind::Link)
            | (EntryKind::Commit, EntryKind::Commit)
    )
}

#[inline]
fn path_basename(loc: &BString) -> &[u8] {
    let bytes = loc.as_slice();
    bytes
        .iter()
        .rposition(|&b| b == b'/')
        .map_or(bytes, |idx| &bytes[idx + 1..])
}

#[inline]
fn limit_is_exceeded(num_src: usize, num_dst: usize, limit: usize) -> bool {
    if limit == 0 {
        return false;
    }
    let limit = limit as u128;
    (num_src as u128) * (num_dst as u128) > limit * limit
}

#[inline]
fn size_upper_bound_passes(old_len: usize, new_len: usize, percentage: f32) -> bool {
    let max_len = old_len.max(new_len);
    if max_len == 0 {
        return false;
    }
    (old_len.min(new_len) as f32) / (max_len as f32) >= percentage
}

#[inline]
fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn build_line_multiset(data: &[u8]) -> Vec<(u64, u32)> {
    let mut sig: Vec<(u64, u32)> = byte_lines(data)
        .map(|line| (fnv1a_64(line), line.len() as u32))
        .collect();
    sig.sort_unstable();
    sig
}

/// Computes the exact byte-weighted multiset intersection upper bound between
/// two sorted `(line_hash, byte_len)` signatures.
///
/// Every line retained by Myers appears in both files with matching length, so
/// `retained_bytes <= line_multiset_overlap_bytes(old, new)`. Hash collisions
/// can only inflate the bound and therefore never introduce false negatives.
fn line_multiset_overlap_bytes(a: &[(u64, u32)], b: &[(u64, u32)]) -> usize {
    let (mut i, mut j) = (0, 0);
    let mut shared = 0usize;
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            Ordering::Less => i += 1,
            Ordering::Greater => j += 1,
            Ordering::Equal => {
                shared += a[i].1 as usize;
                i += 1;
                j += 1;
            }
        }
    }
    shared
}

/// Exact byte-weighted Myers similarity matching `gix_diff::rewrites::tracker`.
fn myers_similarity(old_data: &[u8], new_data: &[u8]) -> f32 {
    let tokens = InternedInput::new(byte_lines(old_data), byte_lines(new_data));
    let diff = Diff::compute(Algorithm::Myers, &tokens);
    let removed_bytes: usize = diff
        .hunks()
        .map(|hunk| {
            tokens.before[hunk.before.start as usize..hunk.before.end as usize]
                .iter()
                .map(|&tok| tokens.interner[tok].len())
                .sum::<usize>()
        })
        .sum();
    (old_data.len() - removed_bytes) as f32 / old_data.len().max(new_data.len()) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_limit_is_exceeded_boundaries_and_overflow_safety() {
        assert!(!limit_is_exceeded(10_000, 10_000, 0));
        assert!(!limit_is_exceeded(1000, 1000, 1000));
        assert!(limit_is_exceeded(1001, 1000, 1000));
        assert!(!limit_is_exceeded(
            usize::MAX / 2,
            usize::MAX / 2,
            usize::MAX / 2
        ));
        assert!(limit_is_exceeded(
            usize::MAX / 2 + 1,
            usize::MAX / 2 + 1,
            usize::MAX / 2
        ));
    }

    #[test]
    fn test_size_upper_bound_passes_edges() {
        assert!(!size_upper_bound_passes(0, 0, 0.5));
        assert!(size_upper_bound_passes(50, 100, 0.5));
        assert!(size_upper_bound_passes(100, 50, 0.5));
        assert!(!size_upper_bound_passes(49, 100, 0.5));
    }

    #[test]
    fn test_line_multiset_overlap_handles_duplicates_and_order() {
        let a = build_line_multiset(b"alpha\nalpha\nbeta\ngamma\n");
        let b = build_line_multiset(b"gamma\nalpha\ndelta\n");
        // Shared: one "alpha\n" (6) + one "gamma\n" (6) = 12 bytes
        assert_eq!(line_multiset_overlap_bytes(&a, &b), 12);
        assert_eq!(line_multiset_overlap_bytes(&a, &[]), 0);
    }

    #[test]
    fn test_path_basename_root_and_nested() {
        assert_eq!(path_basename(&BString::from("file.rs")), b"file.rs");
        assert_eq!(path_basename(&BString::from("a/b/file.rs")), b"file.rs");
    }

    #[test]
    fn test_entry_modes_compatible_matrix() {
        let blob = EntryMode::from(EntryKind::Blob);
        let exec = EntryMode::from(EntryKind::BlobExecutable);
        let link = EntryMode::from(EntryKind::Link);
        let commit = EntryMode::from(EntryKind::Commit);
        assert!(entry_modes_compatible(blob, exec));
        assert!(entry_modes_compatible(link, link));
        assert!(entry_modes_compatible(commit, commit));
        assert!(!entry_modes_compatible(blob, link));
        assert!(!entry_modes_compatible(link, commit));
    }
}
