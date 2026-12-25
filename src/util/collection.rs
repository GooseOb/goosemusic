//! Index-based list edits shared by the queue, playlists and downloads.

pub fn sorted_targets(indices: &[usize]) -> std::iter::Peekable<std::vec::IntoIter<usize>> {
    let mut sorted: Vec<usize> = indices.to_vec();
    sorted.sort_unstable();
    sorted.into_iter().peekable()
}

/// Remove the items at `indices` (in any order) from `list`, writing back to the
/// same collection only once. Indices that are out of bounds are silently
/// skipped. Returns the number of items actually removed.
///
/// This is the single canonical "remove by index" routine used by the queue,
/// playlists, and downloads views, so reordering edge-cases are tested in one
/// place.
pub fn remove_at<T>(list: &mut Vec<T>, indices: &[usize]) -> usize {
    if indices.is_empty() {
        return 0;
    }
    let mut targets = sorted_targets(indices);
    let original = list.len();
    let mut i = 0usize;
    list.retain(|_| {
        let drop_it = matches!(targets.peek(), Some(&r) if r == i);
        if drop_it {
            targets.next();
        }
        i += 1;
        !drop_it
    });
    original - list.len()
}

/// Shuffle `items` in place (Fisher–Yates) with a deterministic generator
/// seeded by `seed`, returning the old-index to new-index permutation. The
/// queue's shuffle button uses it so playback order needs no `rand`
/// dependency; tests pass a fixed seed.
pub fn shuffle<T>(items: &mut [T], seed: u64) -> Vec<usize> {
    let mut order: Vec<usize> = (0..items.len()).collect();
    let mut rng = SplitMix64(seed);
    for i in (1..items.len()).rev() {
        let j = (rng.next() % (i as u64 + 1)) as usize;
        items.swap(i, j);
        order.swap(i, j);
    }
    let mut permutation = vec![0; items.len()];
    for (new_index, &old_index) in order.iter().enumerate() {
        permutation[old_index] = new_index;
    }
    permutation
}

/// `SplitMix64`: a tiny well-distributed generator, enough for shuffle order.
struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

/// Move the items at `indices` to `drop_idx`, returning the resolved
/// insertion point and the number of moved items. `indices` must be sorted
/// ascending (removal runs it in reverse; release builds don't check).
/// [`reorder_tracks`] builds on this and additionally remaps a selection;
/// callers that only move (e.g. sidebar rows) use this directly.
pub fn move_items<T: Clone>(
    items: &mut Vec<T>,
    drop_idx: usize,
    indices: &[usize],
) -> (usize, usize) {
    debug_assert!(
        indices.windows(2).all(|w| w[0] <= w[1]),
        "move_items expects sorted indices"
    );
    let extracted: Vec<T> = indices
        .iter()
        .filter_map(|&i| items.get(i).cloned())
        .collect();
    let mut targets = indices.iter().peekable();
    let mut i = 0usize;
    let mut removed_before = 0;
    items.retain(|_| {
        let drop_it = matches!(targets.peek(), Some(&&r) if r == i);
        if drop_it {
            targets.next();
            removed_before += usize::from(i < drop_idx);
        }
        i += 1;
        !drop_it
    });
    let adjusted_drop = (drop_idx - removed_before).min(items.len());
    let moved = extracted.len();
    items.splice(adjusted_drop..adjusted_drop, extracted);
    (adjusted_drop, moved)
}

/// Reorder `tracks` by moving the items at `indices` to `drop_idx`.
///
/// `selection` is the current set of selected indices in the list. It is
/// remapped in place so that the returned vector contains the **new**
/// positions of all originally-selected tracks — both the moved ones and
/// those that merely shifted due to the removal/insertion. This ensures
/// `selected_indices` stays correct regardless of whether the dragged tracks
/// were part of the selection. The mapping is 1:1, so the input buffer is
/// reused exactly (no reallocation); pass it via `mem::take` to recycle the
/// live selection's allocation too.
pub fn reorder_tracks<T: Clone>(
    tracks: &mut Vec<T>,
    drop_idx: usize,
    indices: &[usize],
    selection: Vec<usize>,
) -> Vec<usize> {
    let (adjusted_drop, moved) = move_items(tracks, drop_idx, indices);
    let mut remapped = selection;
    remap_reordered_indices(&mut remapped, indices, adjusted_drop, moved);
    remapped
}

/// Remap a selection after [`move_items`] moved the rows at `indices` to
/// `adjusted_drop`, keeping both moved and shifted rows selected.
pub fn remap_reordered_indices(
    selection: &mut [usize],
    indices: &[usize],
    adjusted_drop: usize,
    moved: usize,
) {
    for sel_idx in selection.iter_mut() {
        let prev = *sel_idx;
        *sel_idx = if let Some(pos) = indices.iter().position(|&i| i == prev) {
            adjusted_drop + pos
        } else {
            let removed_before_sel = indices.iter().filter(|&&i| i < prev).count();
            let after_removal = prev - removed_before_sel;
            let insert_shift = if after_removal >= adjusted_drop {
                moved
            } else {
                0
            };
            after_removal + insert_shift
        };
    }
    selection.sort_unstable();
}

/// Drop the removed `indices` from a sorted `selection` and shift the rest
/// down, so a selection survives a batch removal from a list the caller edits
/// in place (queue, recently played, playlists).
pub fn remap_removed_indices(selection: &mut Vec<usize>, indices: &[usize]) {
    if indices.is_empty() || selection.is_empty() {
        return;
    }
    if indices.windows(2).all(|pair| pair[0] < pair[1]) {
        remap_removed_sorted(selection, indices);
    } else {
        let mut removed = indices.to_vec();
        removed.sort_unstable();
        removed.dedup();
        remap_removed_sorted(selection, &removed);
    }
}

fn remap_removed_sorted(selection: &mut Vec<usize>, removed: &[usize]) {
    selection.retain(|index| removed.binary_search(index).is_err());
    for index in selection.iter_mut() {
        *index -= removed.partition_point(|&gone| gone < *index);
    }
}

/// Drop a removed leading prefix of `removed` rows from a sorted `selection`
/// and shift the surviving indices down without allocating a removal list.
pub fn remap_removed_prefix(selection: &mut Vec<usize>, removed: usize) {
    if removed == 0 || selection.is_empty() {
        return;
    }
    selection.retain(|&index| index >= removed);
    for index in selection.iter_mut() {
        *index -= removed;
    }
}

/// Shift selected indices at or after `at` forward by `count` after inserting
/// `count` rows there, so the selection keeps pointing at the same rows.
pub fn remap_inserted_indices(selection: &mut [usize], at: usize, count: usize) {
    if count == 0 {
        return;
    }
    for index in selection.iter_mut() {
        if *index >= at {
            *index += count;
        }
    }
}

/// Follow a whole-list permutation (old index to new index), keeping the
/// selected rows and restoring sorted order.
pub fn remap_permuted_indices(selection: &mut Vec<usize>, permutation: &[usize]) {
    if selection.is_empty() {
        return;
    }
    selection.retain(|&index| index < permutation.len());
    for index in selection.iter_mut() {
        *index = permutation[*index];
    }
    selection.sort_unstable();
    selection.dedup();
}

/// Reconcile a selection with a replaced list by matching row keys, keeping
/// the new positions of rows that survived and dropping rows that did not.
pub fn remap_indices_by_key<K>(selection: &mut Vec<usize>, old_keys: &[K], new_keys: &[K])
where
    K: Eq + std::hash::Hash,
{
    if selection.is_empty() {
        return;
    }
    let mut occurrences = std::collections::HashMap::with_capacity(old_keys.len());
    let mut old_occurrence = Vec::with_capacity(old_keys.len());
    for key in old_keys {
        let next = occurrences.entry(key).or_insert(0);
        old_occurrence.push(*next);
        *next += 1;
    }
    let mut positions: std::collections::HashMap<&K, Vec<usize>> =
        std::collections::HashMap::with_capacity(new_keys.len());
    for (index, key) in new_keys.iter().enumerate() {
        positions.entry(key).or_default().push(index);
    }
    let mut remapped: Vec<usize> = selection
        .iter()
        .filter_map(|&index| {
            let key = old_keys.get(index)?;
            let occurrence = old_occurrence.get(index)?;
            positions.get(key)?.get(*occurrence).copied()
        })
        .collect();
    remapped.sort_unstable();
    remapped.dedup();
    *selection = remapped;
}

/// The exact inverse of [`remap_removed_indices`]: shift a selection back down
/// after `indices` (ascending, the positions they held before) are put back.
pub fn remap_reinserted_indices(selection: &mut [usize], indices: &[usize]) {
    for index in selection.iter_mut() {
        for &back in indices {
            if back <= *index {
                *index += 1;
            }
        }
    }
}
