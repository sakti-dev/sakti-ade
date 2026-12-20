//! Myers O(ND) diff primitives ported from `/tmp/oh-my-pi/crates/diff/src/lib.rs` (`d2bc257862`).

use std::{collections::HashMap, hash::Hash};

/// A run of tokens sharing one edit classification, in forward order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    /// Number of tokens in this run.
    pub count: u32,
    /// True when this run exists only in the new input.
    pub added: bool,
    /// True when this run exists only in the old input.
    pub removed: bool,
}

const NO_COMPONENT: u32 = u32::MAX;

#[derive(Clone, Copy)]
struct ComponentNode {
    count: u32,
    prev: u32,
    refs: u32,
    added: bool,
    removed: bool,
}

struct ComponentArena {
    nodes: Vec<ComponentNode>,
    free_head: u32,
}

impl ComponentArena {
    fn with_capacity(capacity: usize) -> Self {
        Self {
            nodes: Vec::with_capacity(capacity),
            free_head: NO_COMPONENT,
        }
    }

    #[inline]
    fn alloc(&mut self, count: u32, prev: u32, added: bool, removed: bool) -> u32 {
        if self.free_head == NO_COMPONENT {
            let idx = self.nodes.len() as u32;
            self.nodes.push(ComponentNode {
                count,
                prev,
                refs: 1,
                added,
                removed,
            });
            idx
        } else {
            let idx = self.free_head;
            let slot = &mut self.nodes[idx as usize];
            self.free_head = slot.prev;
            *slot = ComponentNode {
                count,
                prev,
                refs: 1,
                added,
                removed,
            };
            idx
        }
    }

    #[inline]
    fn clone_ref(&mut self, idx: u32) -> u32 {
        if idx != NO_COMPONENT {
            self.nodes[idx as usize].refs += 1;
        }
        idx
    }

    #[inline]
    fn release(&mut self, mut idx: u32) {
        while idx != NO_COMPONENT {
            let node = &mut self.nodes[idx as usize];
            node.refs -= 1;
            if node.refs > 0 {
                break;
            }
            let prev = node.prev;
            node.prev = self.free_head;
            self.free_head = idx;
            idx = prev;
        }
    }
}

#[derive(Clone, Copy)]
struct PathState {
    old_pos: isize,
    last: u32,
}

fn extract_common(
    arena: &mut ComponentArena,
    path: &mut PathState,
    new: &[u32],
    old: &[u32],
    diagonal: isize,
) -> isize {
    let new_len = new.len() as isize;
    let old_len = old.len() as isize;
    let mut old_pos = path.old_pos;
    let mut new_pos = old_pos - diagonal;
    let mut common = 0u32;
    while new_pos + 1 < new_len
        && old_pos + 1 < old_len
        && old[(old_pos + 1) as usize] == new[(new_pos + 1) as usize]
    {
        new_pos += 1;
        old_pos += 1;
        common += 1;
    }
    if common > 0 {
        path.last = arena.alloc(common, path.last, false, false);
    }
    path.old_pos = old_pos;
    new_pos
}

fn add_to_path(
    arena: &mut ComponentArena,
    path: PathState,
    added: bool,
    removed: bool,
    old_pos_inc: isize,
) -> PathState {
    let last_idx = path.last;
    let new_last = if last_idx == NO_COMPONENT {
        arena.alloc(1, NO_COMPONENT, added, removed)
    } else {
        let last = arena.nodes[last_idx as usize];
        if last.added == added && last.removed == removed {
            if last.refs == 1 {
                arena.nodes[last_idx as usize].count = last.count + 1;
                last_idx
            } else {
                arena.nodes[last_idx as usize].refs -= 1;
                let prev = arena.clone_ref(last.prev);
                arena.alloc(last.count + 1, prev, added, removed)
            }
        } else {
            arena.alloc(1, last_idx, added, removed)
        }
    };
    PathState {
        old_pos: path.old_pos + old_pos_inc,
        last: new_last,
    }
}

fn build_runs(arena: &ComponentArena, last: u32) -> Vec<Run> {
    let mut runs = Vec::new();
    let mut cursor = last;
    while cursor != NO_COMPONENT {
        let component = arena.nodes[cursor as usize];
        runs.push(Run {
            count: component.count,
            added: component.added,
            removed: component.removed,
        });
        cursor = component.prev;
    }
    runs.reverse();
    runs
}

pub fn myers_diff(old: &[u32], new: &[u32]) -> Vec<Run> {
    myers_diff_within(old, new, old.len() + new.len())
        .expect("Myers diff terminates within oldLen + newLen edits")
}

pub fn myers_diff_within(old: &[u32], new: &[u32], max_edits: usize) -> Option<Vec<Run>> {
    let old_len = old.len() as isize;
    let new_len = new.len() as isize;
    let max_edit = max_edits.min(old.len() + new.len()) as isize;
    let offset = max_edit + 1;
    let mut best: Vec<Option<PathState>> = vec![None; (2 * max_edit + 3) as usize];
    let mut arena = ComponentArena::with_capacity((old.len() + new.len()).clamp(16, 4096));

    let mut seed = PathState {
        old_pos: -1,
        last: NO_COMPONENT,
    };
    let seed_new_pos = extract_common(&mut arena, &mut seed, new, old, 0);
    if seed.old_pos + 1 >= old_len && seed_new_pos + 1 >= new_len {
        return Some(build_runs(&arena, seed.last));
    }
    best[offset as usize] = Some(seed);

    let mut min_diagonal = isize::MIN;
    let mut max_diagonal = isize::MAX;
    let mut edit_length: isize = 1;
    while edit_length <= max_edit {
        let mut diagonal = min_diagonal.max(-edit_length);
        while diagonal <= max_diagonal.min(edit_length) {
            let idx = (diagonal + offset) as usize;
            let remove_path = best[idx - 1].take();
            let add_path_old_pos = best[idx + 1].map(|path| path.old_pos);
            let can_add = add_path_old_pos.is_some_and(|old_pos| {
                let add_new_pos = old_pos - diagonal;
                add_new_pos >= 0 && add_new_pos < new_len
            });
            let can_remove = remove_path.is_some_and(|path| path.old_pos + 1 < old_len);
            if !can_add && !can_remove {
                if let Some(rem) = remove_path {
                    arena.release(rem.last);
                }
                if let Some(prev) = best[idx].take() {
                    arena.release(prev.last);
                }
                diagonal += 2;
                continue;
            }

            let mut base_path = if !can_remove
                || (can_add
                    && remove_path.is_some_and(|path| {
                        add_path_old_pos.is_some_and(|add_old| path.old_pos < add_old)
                    })) {
                if let Some(rem) = remove_path {
                    arena.release(rem.last);
                }
                let add_path = best[idx + 1].expect("canAdd implies a live addPath");
                let cloned = PathState {
                    old_pos: add_path.old_pos,
                    last: arena.clone_ref(add_path.last),
                };
                add_to_path(&mut arena, cloned, true, false, 0)
            } else {
                add_to_path(
                    &mut arena,
                    remove_path.expect("canRemove implies a live removePath"),
                    false,
                    true,
                    1,
                )
            };
            let new_pos = extract_common(&mut arena, &mut base_path, new, old, diagonal);
            if base_path.old_pos + 1 >= old_len && new_pos + 1 >= new_len {
                return Some(build_runs(&arena, base_path.last));
            }
            if base_path.old_pos + 1 >= old_len {
                max_diagonal = max_diagonal.min(diagonal - 1);
            }
            if new_pos + 1 >= new_len {
                min_diagonal = min_diagonal.max(diagonal + 1);
            }
            if let Some(prev) = best[idx].replace(base_path) {
                arena.release(prev.last);
            }
            diagonal += 2;
        }
        edit_length += 1;
    }
    None
}

pub fn intern<T: Eq + Hash>(old: &[T], new: &[T]) -> (Vec<u32>, Vec<u32>) {
    fn assign<T: Eq + Hash + Copy>(ids: &mut HashMap<T, u32>, token: T) -> u32 {
        let next = ids.len() as u32;
        *ids.entry(token).or_insert(next)
    }
    let mut ids = HashMap::with_capacity(old.len() + new.len());
    let old_ids = old.iter().map(|token| assign(&mut ids, token)).collect();
    let new_ids = new.iter().map(|token| assign(&mut ids, token)).collect();
    (old_ids, new_ids)
}

pub fn line_tokens_str(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

pub fn diff_line_tokens<T: Eq + Hash>(old_tokens: &[T], new_tokens: &[T]) -> Vec<Run> {
    let (old_ids, new_ids) = intern(old_tokens, new_tokens);
    myers_diff(&old_ids, &new_ids)
}

pub fn line_runs_str(old: &str, new: &str) -> Vec<Run> {
    let old_tokens = line_tokens_str(old);
    let new_tokens = line_tokens_str(new);
    diff_line_tokens(&old_tokens, &new_tokens)
}
