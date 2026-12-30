//! Line diff: Myers' O(ND) algorithm as the exact core, with
//! unique-anchor (patience-style) splitting so large files with scattered
//! edits do not pay the quadratic worst case, and a work-capped fallback
//! so large anchorless segments cannot blow up time or memory.
//!
//! Guarantees, in order of strength:
//!
//! * **Reconstruction always holds.** Applying the returned ops to `a`
//!   (keep `Equal`/`Insert` lines from `b`, skip `Delete` lines) yields
//!   `b` exactly, byte for byte. This is property-tested on thousands of
//!   random cases and is the equivalence checked against system
//!   `diff -u` and Python `difflib` in `bench/`.
//! * **Minimality holds when the Myers core runs to completion** —
//!   segments of at most [`EXACT_SEGMENT_MAX`] lines, and larger
//!   anchorless segments whose edit distance stays under the caps.
//!   There the edit count equals `n + m - 2 * LCS`, checked against a
//!   brute-force LCS in tests and against `diff --minimal` in the oracle.
//! * **Anchor-split and fallback diffs may be non-minimal.** Splitting a
//!   large segment on lines unique to both sides (patience diff) can
//!   miss a shorter script, and a segment that exceeds the Myers caps
//!   falls back to delete-all + insert-all. Both still reconstruct `b`;
//!   neither is presented as minimal.
//!
//! Lines are byte slices including their trailing `\n` when present, so
//! a final line without a newline is a different line from the same text
//! with one — exactly as `diff(1)` treats it — and CRLF endings are part
//! of the line content. Nothing here requires UTF-8.

use std::collections::HashMap;

/// One step of an edit script. Indices are line numbers (0-based) into
/// the `a` and `b` slices passed to [`diff`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Equal { a: usize, b: usize },
    Delete { a: usize },
    Insert { b: usize },
}

/// Segments with at most this many lines (a + b) always go through the
/// exact Myers core. The trace it stores is O(D^2) i32s where D is the
/// edit distance, so this also bounds exact-core trace memory.
pub const EXACT_SEGMENT_MAX: usize = 2_000;

/// In a large anchorless segment the Myers core is abandoned (and the
/// segment falls back to delete-all + insert-all) once the edit distance
/// exceeds this, bounding trace memory at roughly D^2 i32s.
const CAPPED_D_MAX: i32 = 2_000;

/// Same fallback once the Myers core has done this many elementary steps
/// (k-iterations plus snake steps) in one segment. This is what stops
/// the O(N*D) quadratic worst case — large files that differ almost
/// everywhere with no unique lines to split on — from hanging.
const CAPPED_WORK_MAX: u64 = 100_000_000;

/// Recursion guard for anchor splitting. Each level consumes at least
/// one anchor line, so real inputs stay far below this.
const MAX_DEPTH: usize = 100;

/// Split `data` into lines, each slice including its trailing `\n` if it
/// has one. `b""` yields no lines; `b"a\n"` yields one; `b"a"` yields
/// one line without a newline; `b"a\n\n"` yields `b"a\n"` and `b"\n"`.
pub fn split_lines(data: &[u8]) -> Vec<&[u8]> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (i, &byte) in data.iter().enumerate() {
        if byte == b'\n' {
            lines.push(&data[start..=i]);
            start = i + 1;
        }
    }
    if start < data.len() {
        lines.push(&data[start..]);
    }
    lines
}

/// True if `data` contains a NUL byte — the same binary test `diff(1)`
/// applies before refusing to produce a line diff.
pub fn is_binary(data: &[u8]) -> bool {
    data.contains(&0)
}

/// Number of `Delete` + `Insert` ops in a script.
pub fn edit_count(ops: &[Op]) -> usize {
    ops.iter()
        .filter(|op| !matches!(op, Op::Equal { .. }))
        .count()
}

/// Compute an edit script turning `a` into `b`. See the crate docs for
/// exactly which guarantees hold on which inputs.
pub fn diff(a: &[&[u8]], b: &[&[u8]]) -> Vec<Op> {
    // Intern lines to ids so every comparison in the core is an i32
    // compare, never a byte-slice compare.
    fn intern<'a>(
        line: &'a [u8],
        ids: &mut HashMap<&'a [u8], u32>,
        next_id: &mut u32,
    ) -> u32 {
        *ids.entry(line).or_insert_with(|| {
            let id = *next_id;
            *next_id += 1;
            id
        })
    }
    let mut ids: HashMap<&[u8], u32> = HashMap::new();
    let mut next_id = 0u32;
    let a_ids: Vec<u32> = a
        .iter()
        .map(|line| intern(line, &mut ids, &mut next_id))
        .collect();
    let b_ids: Vec<u32> = b
        .iter()
        .map(|line| intern(line, &mut ids, &mut next_id))
        .collect();

    let mut ops = Vec::new();
    solve(&a_ids, &b_ids, 0, 0, &mut ops, 0);
    ops
}

/// Solve one segment: `a`/`b` are id slices, `a_off`/`b_off` their line
/// offsets in the original files. Appends ops in order.
fn solve(a: &[u32], b: &[u32], a_off: usize, b_off: usize, ops: &mut Vec<Op>, depth: usize) {
    // Trim the common prefix and suffix first: scattered-edit files are
    // mostly equal at the edges of every segment, and trimming is what
    // keeps the Myers core's D small on the segments it does see.
    let mut prefix = 0;
    while prefix < a.len() && prefix < b.len() && a[prefix] == b[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < a.len() - prefix
        && suffix < b.len() - prefix
        && a[a.len() - 1 - suffix] == b[b.len() - 1 - suffix]
    {
        suffix += 1;
    }
    for i in 0..prefix {
        ops.push(Op::Equal {
            a: a_off + i,
            b: b_off + i,
        });
    }
    let a_mid = &a[prefix..a.len() - suffix];
    let b_mid = &b[prefix..b.len() - suffix];
    solve_middle(
        a_mid,
        b_mid,
        a_off + prefix,
        b_off + prefix,
        ops,
        depth,
    );
    for i in 0..suffix {
        ops.push(Op::Equal {
            a: a_off + a.len() - suffix + i,
            b: b_off + b.len() - suffix + i,
        });
    }
}

/// Solve a segment with no common prefix or suffix.
fn solve_middle(
    a: &[u32],
    b: &[u32],
    a_off: usize,
    b_off: usize,
    ops: &mut Vec<Op>,
    depth: usize,
) {
    if a.is_empty() {
        for j in 0..b.len() {
            ops.push(Op::Insert { b: b_off + j });
        }
        return;
    }
    if b.is_empty() {
        for i in 0..a.len() {
            ops.push(Op::Delete { a: a_off + i });
        }
        return;
    }
    if depth > MAX_DEPTH {
        delete_insert_all(a, b, a_off, b_off, ops);
        return;
    }
    if a.len() + b.len() <= EXACT_SEGMENT_MAX {
        // Exact core, uncapped: D <= a.len() + b.len() <= 2000 here, so
        // the trace stays bounded by construction.
        let script = myers(a, b, a_off, b_off, i32::MAX, u64::MAX)
            .expect("uncapped Myers always completes");
        ops.extend(script);
        return;
    }
    let anchors = unique_anchors(a, b);
    if anchors.is_empty() {
        // Large, no line unique to both sides to split on (totally
        // different files, or heavily repeated lines). Try the exact
        // core under caps; if the edit distance is huge the honest
        // fallback is delete-all + insert-all, which reconstructs b
        // and is optimal when the files share nothing.
        match myers(a, b, a_off, b_off, CAPPED_D_MAX, CAPPED_WORK_MAX) {
            Some(script) => ops.extend(script),
            None => delete_insert_all(a, b, a_off, b_off, ops),
        }
        return;
    }
    // Recurse on the gaps between anchors; anchors are Equal by
    // construction (unique in both, increasing in both via LIS).
    let mut prev_a = 0;
    let mut prev_b = 0;
    for &(ai, bi) in &anchors {
        solve(
            &a[prev_a..ai],
            &b[prev_b..bi],
            a_off + prev_a,
            b_off + prev_b,
            ops,
            depth + 1,
        );
        ops.push(Op::Equal {
            a: a_off + ai,
            b: b_off + bi,
        });
        prev_a = ai + 1;
        prev_b = bi + 1;
    }
    solve(
        &a[prev_a..],
        &b[prev_b..],
        a_off + prev_a,
        b_off + prev_b,
        ops,
        depth + 1,
    );
}

fn delete_insert_all(a: &[u32], b: &[u32], a_off: usize, b_off: usize, ops: &mut Vec<Op>) {
    for i in 0..a.len() {
        ops.push(Op::Delete { a: a_off + i });
    }
    for j in 0..b.len() {
        ops.push(Op::Insert { b: b_off + j });
    }
}

/// Lines occurring exactly once in `a` and exactly once in `b`, reduced
/// to a longest subsequence increasing in both files (patience diff's
/// anchor set). Returned as `(a_index, b_index)` pairs, increasing in
/// both coordinates.
fn unique_anchors(a: &[u32], b: &[u32]) -> Vec<(usize, usize)> {
    // id -> (count in a, first index in a, count in b, first index in b)
    let mut info: HashMap<u32, (u32, usize, u32, usize)> = HashMap::new();
    for (i, &id) in a.iter().enumerate() {
        let entry = info.entry(id).or_insert((0, i, 0, 0));
        entry.0 += 1;
    }
    for (j, &id) in b.iter().enumerate() {
        let entry = info.entry(id).or_insert((0, 0, 0, j));
        if entry.2 == 0 {
            entry.3 = j;
        }
        entry.2 += 1;
    }
    // Candidate pairs in a-order; the LIS runs over their b indices.
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    for (i, &id) in a.iter().enumerate() {
        let &(count_a, _, count_b, first_b) = &info[&id];
        if count_a == 1 && count_b == 1 {
            pairs.push((i, first_b));
        }
    }
    if pairs.is_empty() {
        return pairs;
    }
    // Patience LIS, strictly increasing in b, with parent pointers.
    // tails[l] = index into pairs of the smallest possible tail of an
    // increasing subsequence of length l+1.
    let mut tails: Vec<usize> = Vec::new();
    let mut parent: Vec<Option<usize>> = vec![None; pairs.len()];
    for (idx, &(_, bi)) in pairs.iter().enumerate() {
        let pos = tails.partition_point(|&t| pairs[t].1 < bi);
        if pos > 0 {
            parent[idx] = Some(tails[pos - 1]);
        }
        if pos == tails.len() {
            tails.push(idx);
        } else {
            tails[pos] = idx;
        }
    }
    let mut anchors = Vec::with_capacity(tails.len());
    let mut cursor = tails.last().copied();
    while let Some(idx) = cursor {
        anchors.push(pairs[idx]);
        cursor = parent[idx];
    }
    anchors.reverse();
    anchors
}

/// Myers' greedy O(ND) algorithm with trace backtracking. Returns the
/// minimal edit script for the segment, or `None` if `d_max` or
/// `work_max` is exceeded first (only possible when caps are finite).
///
/// The trace stores, per D, only the k-window `[-D-1, D+1]` of the V
/// array as it stood before that D's iteration — the state after D-1 —
/// which is all backtracking reads. Total trace is O(D^2) i32s, not
/// O(D * (N+M)).
fn myers(
    a: &[u32],
    b: &[u32],
    a_off: usize,
    b_off: usize,
    d_max: i32,
    work_max: u64,
) -> Option<Vec<Op>> {
    let n = a.len() as i32;
    let m = b.len() as i32;
    let max = n + m;
    let offset = max; // index of k=0 in v
    let mut v = vec![0i32; (2 * max + 1) as usize];
    // (lowest k stored, window) per D; the low end clamps at k = -max
    // when D approaches n + m, so it is recorded, not assumed.
    let mut trace: Vec<(i32, Vec<i32>)> = Vec::new();
    let mut work: u64 = 0;
    let mut found_d: Option<i32> = None;

    'outer: for d in 0..=max {
        if d > d_max {
            return None;
        }
        // Snapshot the window backtracking will need for this d.
        let lo = (offset - d - 1).max(0) as usize;
        let hi = (offset + d + 1).min(2 * max) as usize;
        trace.push((lo as i32 - offset, v[lo..=hi].to_vec()));
        let mut k = -d;
        while k <= d {
            work += 1;
            if work > work_max {
                return None;
            }
            // Down (insertion, from k+1) or right (deletion, from k-1).
            // k-1/k+1 have opposite parity to k, so they still hold the
            // previous D's values in v.
            let mut x = if k == -d || (k != d && v[(offset + k - 1) as usize] < v[(offset + k + 1) as usize]) {
                v[(offset + k + 1) as usize]
            } else {
                v[(offset + k - 1) as usize] + 1
            };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
                work += 1;
                if work > work_max {
                    return None;
                }
            }
            v[(offset + k) as usize] = x;
            if x >= n && y >= m {
                found_d = Some(d);
                break 'outer;
            }
            k += 2;
        }
    }
    let total_d = found_d.expect("Myers reaches (n, m) by D = n + m at the latest");

    // Backtrack from (n, m) to (0, 0). trace[d] is the V window as it
    // stood before iteration d, i.e. after d-1 edits; its stored range
    // starts at k = -d-1 (clamped at the array edge, which only binds
    // when d is within 1 of max, where k = x - y is far from the edge).
    let mut reversed: Vec<Op> = Vec::new();
    let (mut x, mut y) = (n, m);
    for d in (0..=total_d).rev() {
        if d == 0 {
            while x > 0 {
                reversed.push(Op::Equal {
                    a: a_off + (x - 1) as usize,
                    b: b_off + (y - 1) as usize,
                });
                x -= 1;
                y -= 1;
            }
            break;
        }
        let (window_lo_k, window) = &trace[d as usize];
        let at = |k: i32| -> i32 { window[(k - window_lo_k) as usize] };
        let k = x - y;
        let prev_k = if k == -d || (k != d && at(k - 1) < at(k + 1)) {
            k + 1 // arrived by a down move: an insertion
        } else {
            k - 1 // arrived by a right move: a deletion
        };
        let prev_x = at(prev_k);
        let prev_y = prev_x - prev_k;
        while x > prev_x && y > prev_y {
            reversed.push(Op::Equal {
                a: a_off + (x - 1) as usize,
                b: b_off + (y - 1) as usize,
            });
            x -= 1;
            y -= 1;
        }
        if x == prev_x {
            reversed.push(Op::Insert {
                b: b_off + (y - 1) as usize,
            });
            y -= 1;
        } else {
            reversed.push(Op::Delete {
                a: a_off + (x - 1) as usize,
            });
            x -= 1;
        }
    }
    reversed.reverse();
    Some(reversed)
}

/// Render a unified diff of `a_data` to `b_data` with `context` lines of
/// context per hunk, `---`/`+++` headers carrying the given labels (no
/// timestamps, so output is reproducible). Returns empty bytes when the
/// inputs are identical. Hunk headers follow `diff -u` conventions: a
/// count of 1 is written without `,1`, and a count of 0 names the line
/// before the hunk. A line without a trailing newline is followed by
/// the `\ No newline at end of file` marker.
pub fn unified_diff(
    a_data: &[u8],
    b_data: &[u8],
    label_a: &str,
    label_b: &str,
    context: usize,
) -> Vec<u8> {
    let a_lines = split_lines(a_data);
    let b_lines = split_lines(b_data);
    let ops = diff(&a_lines, &b_lines);
    if ops.iter().all(|op| matches!(op, Op::Equal { .. })) {
        return Vec::new();
    }

    // Group ops into hunks: each hunk covers a change plus up to
    // `context` equal ops on either side; hunks whose context would
    // touch or overlap merge.
    let mut hunks: Vec<(usize, usize)> = Vec::new(); // op index ranges
    for (i, op) in ops.iter().enumerate() {
        if matches!(op, Op::Equal { .. }) {
            continue;
        }
        let start = i.saturating_sub(context);
        let end = (i + context + 1).min(ops.len());
        match hunks.last_mut() {
            Some(last) if start <= last.1 => {
                last.1 = last.1.max(end);
            }
            _ => hunks.push((start, end)),
        }
    }

    // Line numbers (1-based) of the first a/b line at each op index,
    // plus a sentinel for the end.
    let mut a_at = vec![0usize; ops.len() + 1];
    let mut b_at = vec![0usize; ops.len() + 1];
    let (mut a_line, mut b_line) = (1usize, 1usize);
    for (i, op) in ops.iter().enumerate() {
        a_at[i] = a_line;
        b_at[i] = b_line;
        match op {
            Op::Equal { .. } => {
                a_line += 1;
                b_line += 1;
            }
            Op::Delete { .. } => a_line += 1,
            Op::Insert { .. } => b_line += 1,
        }
    }
    a_at[ops.len()] = a_line;
    b_at[ops.len()] = b_line;

    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(format!("--- {label_a}\n+++ {label_b}\n").as_bytes());
    for &(start, end) in &hunks {
        let a_count = a_at[end] - a_at[start];
        let b_count = b_at[end] - b_at[start];
        out.extend_from_slice(
            format!(
                "@@ -{} +{} @@\n",
                range_spec(a_at[start], a_count),
                range_spec(b_at[start], b_count)
            )
            .as_bytes(),
        );
        for op in &ops[start..end] {
            match *op {
                Op::Equal { a, .. } => emit_line(&mut out, b' ', a_lines[a]),
                Op::Delete { a } => emit_line(&mut out, b'-', a_lines[a]),
                Op::Insert { b } => emit_line(&mut out, b'+', b_lines[b]),
            }
        }
    }
    out
}

/// `diff -u` range spelling: `start` alone for a single line,
/// `start-1,0` for an empty range, `start,count` otherwise.
fn range_spec(start: usize, count: usize) -> String {
    match count {
        0 => format!("{},0", start - 1),
        1 => format!("{start}"),
        _ => format!("{start},{count}"),
    }
}

fn emit_line(out: &mut Vec<u8>, prefix: u8, line: &[u8]) {
    out.push(prefix);
    out.extend_from_slice(line);
    if !line.ends_with(b"\n") {
        out.extend_from_slice(b"\n\\ No newline at end of file\n");
    }
}
