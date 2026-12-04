//! `WrapMap`: view-line counts per model line, blocked so that every operation touches a bounded
//! amount of data even for millions of lines.
//!
//! Lines live in blocks of about [`BLOCK_LINES`] lines. Each block holds its counts and, sparsely
//! and sorted by block-local line, the break offsets of its lines that wrap. A Fenwick tree over
//! the block sums gives O(log blocks) view-line prefix sums; inside a block the counts are summed
//! linearly (at most `2 * BLOCK_LINES` values). Editing lines touches one block (or the few it
//! spans), splitting or merging at 2x and 1/4 of the nominal size, then rebuilds the small
//! per-block arrays. Nothing is re-keyed globally.

use crate::breaks::LineBreaks;

/// Nominal lines per block.
pub const BLOCK_LINES: usize = 2048;
const MAX_BLOCK: usize = 2 * BLOCK_LINES;
const MIN_BLOCK: usize = BLOCK_LINES / 4;

#[derive(Clone, Debug, Default)]
struct Block {
    counts: Vec<u32>,
    /// `(block-local line, breaks)` for lines with more than one view line, ascending.
    breaks: Vec<(u32, LineBreaks)>,
    sum: u32,
}

impl Block {
    fn resum(&mut self) {
        self.sum = self.counts.iter().sum();
    }

    fn append(&mut self, other: Block) {
        let base = u32::try_from(self.counts.len()).unwrap_or(u32::MAX);
        self.counts.extend(other.counts);
        self.breaks
            .extend(other.breaks.into_iter().map(|(k, b)| (k + base, b)));
    }

    fn find_break(&self, local: u32) -> Result<usize, usize> {
        self.breaks.binary_search_by_key(&local, |(k, _)| *k)
    }
}

/// View-line counts per model line (at least 1 each) with prefix sums, plus the break offsets of
/// the lines that wrap.
#[derive(Clone, Debug, Default)]
pub struct WrapMap {
    blocks: Vec<Block>,
    /// First model line of each block; one extra entry at the end holds the line count.
    line_start: Vec<u32>,
    /// 1-based Fenwick tree over the block sums.
    fen: Vec<u32>,
}

impl WrapMap {
    /// `lines` model lines, each one view line.
    #[must_use]
    pub fn unwrapped(lines: u32) -> Self {
        let mut blocks = Vec::new();
        let mut left = lines as usize;
        while left > 0 {
            let n = left.min(BLOCK_LINES);
            blocks.push(Block {
                counts: vec![1; n],
                breaks: Vec::new(),
                sum: u32::try_from(n).unwrap_or(u32::MAX),
            });
            left -= n;
        }
        let mut m = Self {
            blocks,
            line_start: Vec::new(),
            fen: Vec::new(),
        };
        m.reindex();
        m
    }

    /// Builds from per-line counts and the breaks of the lines that wrap, ascending by line.
    #[must_use]
    pub fn from_parts(counts: &[u32], breaks: Vec<(u32, LineBreaks)>) -> Self {
        let mut blocks = Vec::new();
        let mut breaks = breaks.into_iter().peekable();
        let mut start = 0usize;
        while start < counts.len() {
            let end = (start + BLOCK_LINES).min(counts.len());
            let mut b = Block {
                counts: counts[start..end].iter().map(|&c| c.max(1)).collect(),
                breaks: Vec::new(),
                sum: 0,
            };
            while let Some((k, _)) = breaks.peek() {
                if (*k as usize) >= end {
                    break;
                }
                if let Some((k, br)) = breaks.next() {
                    b.breaks.push((k - u32::try_from(start).unwrap_or(0), br));
                }
            }
            b.resum();
            blocks.push(b);
            start = end;
        }
        let mut m = Self {
            blocks,
            line_start: Vec::new(),
            fen: Vec::new(),
        };
        m.reindex();
        m
    }

    fn reindex(&mut self) {
        let nb = self.blocks.len();
        self.line_start.clear();
        self.line_start.reserve(nb + 1);
        let mut at = 0u32;
        for b in &self.blocks {
            self.line_start.push(at);
            at += u32::try_from(b.counts.len()).unwrap_or(u32::MAX);
        }
        self.line_start.push(at);
        self.fen.clear();
        self.fen.resize(nb + 1, 0);
        for (i, b) in self.blocks.iter().enumerate() {
            self.fen[i + 1] = b.sum;
        }
        for i in 1..=nb {
            let j = i + i.isolate_lowest_one();
            if j <= nb {
                self.fen[j] += self.fen[i];
            }
        }
    }

    /// Sum of the sums of blocks `0..b`.
    fn fen_prefix(&self, b: usize) -> u32 {
        let mut i = b.min(self.blocks.len());
        let mut sum = 0u32;
        while i > 0 {
            sum += self.fen[i];
            i &= i - 1;
        }
        sum
    }

    fn fen_add(&mut self, block: usize, new: u32, old: u32) {
        let n = self.blocks.len();
        let mut idx = block + 1;
        while idx <= n {
            self.fen[idx] = self.fen[idx].wrapping_add(new.wrapping_sub(old));
            idx += idx.isolate_lowest_one();
        }
    }

    /// Block index and block-local line of a model line (clamped into the last block).
    fn block_of(&self, line: u32) -> (usize, u32) {
        let nb = self.blocks.len();
        if nb == 0 {
            return (0, line);
        }
        let b = self.line_start[1..]
            .partition_point(|&end| end <= line)
            .min(nb - 1);
        (b, line - self.line_start[b])
    }

    /// Number of model lines.
    #[must_use]
    pub fn line_count(&self) -> u32 {
        self.line_start.last().copied().unwrap_or(0)
    }

    /// Number of blocks (for diagnostics and tests).
    #[must_use]
    pub fn block_count(&self) -> usize {
        self.blocks.len()
    }

    /// View lines of model lines `0..line` (the view line at which `line` starts).
    #[must_use]
    pub fn prefix(&self, line: u32) -> u32 {
        if line >= self.line_count() {
            return self.total();
        }
        let (b, local) = self.block_of(line);
        let within: u32 = self.blocks[b].counts[..local as usize].iter().sum();
        self.fen_prefix(b) + within
    }

    /// Total number of view lines.
    #[must_use]
    pub fn total(&self) -> u32 {
        self.fen_prefix(self.blocks.len())
    }

    /// View lines of one model line (1 past the end).
    #[must_use]
    pub fn count(&self, line: u32) -> u32 {
        if line >= self.line_count() {
            return 1;
        }
        let (b, local) = self.block_of(line);
        self.blocks[b].counts[local as usize]
    }

    /// Break offsets of a model line that wraps.
    #[must_use]
    pub fn breaks(&self, line: u32) -> Option<&LineBreaks> {
        if line >= self.line_count() {
            return None;
        }
        let (b, local) = self.block_of(line);
        let blk = &self.blocks[b];
        blk.find_break(local).ok().map(|i| &blk.breaks[i].1)
    }

    /// Model line and segment index of a view line (clamped to the last view line).
    #[must_use]
    pub fn locate(&self, view_line: u32) -> (u32, u32) {
        let nb = self.blocks.len();
        if self.line_count() == 0 {
            return (0, 0);
        }
        let mut pos = 0usize;
        let mut rem = view_line;
        let mut step = 1usize << (usize::BITS - 1 - nb.leading_zeros());
        while step > 0 {
            let next = pos + step;
            if next <= nb && self.fen[next] <= rem {
                pos = next;
                rem -= self.fen[next];
            }
            step >>= 1;
        }
        if pos >= nb {
            let last = self.line_count() - 1;
            return (last, self.count(last) - 1);
        }
        let base = self.line_start[pos];
        for (i, &c) in self.blocks[pos].counts.iter().enumerate() {
            if rem < c {
                return (base + u32::try_from(i).unwrap_or(0), rem);
            }
            rem -= c;
        }
        // an empty block can only be the sole block
        (base, 0)
    }

    /// Sets one line's count and breaks (`breaks` is ignored when the count is 1).
    pub fn set(&mut self, line: u32, count: u32, breaks: Option<LineBreaks>) {
        if line >= self.line_count() {
            return;
        }
        let count = count.max(1);
        let (b, local) = self.block_of(line);
        let blk = &mut self.blocks[b];
        let old = blk.counts[local as usize];
        if old != count {
            blk.counts[local as usize] = count;
            blk.sum = blk.sum.wrapping_add(count).wrapping_sub(old);
            self.fen_add(b, count, old);
        }
        let blk = &mut self.blocks[b];
        match (blk.find_break(local), breaks) {
            (Ok(i), Some(br)) if count > 1 => blk.breaks[i].1 = br,
            (Err(i), Some(br)) if count > 1 => blk.breaks.insert(i, (local, br)),
            (Ok(i), _) => {
                blk.breaks.remove(i);
            }
            _ => {}
        }
    }

    /// Replaces `old_len` lines at `start` with `new` lines. Only the block(s) containing the
    /// replaced lines are rebuilt, plus the O(blocks) index arrays.
    pub fn splice(&mut self, start: u32, old_len: u32, new: Vec<(u32, Option<LineBreaks>)>) {
        let total = self.line_count();
        let start = start.min(total);
        let old_len = old_len.min(total - start);
        if old_len as usize == new.len() {
            for (k, (count, br)) in new.into_iter().enumerate() {
                self.set(start + u32::try_from(k).unwrap_or(0), count, br);
            }
            return;
        }
        if self.blocks.is_empty() {
            self.blocks.push(Block::default());
            self.reindex();
        }
        let nb = self.blocks.len();
        let mut bs = self.block_of(start.min(total.saturating_sub(1))).0;
        let mut be = if old_len == 0 {
            bs
        } else {
            self.block_of(start + old_len - 1).0
        };
        let new_len = u32::try_from(new.len()).unwrap_or(u32::MAX);
        let span = self.line_start[be + 1] - self.line_start[bs];
        // Merge a neighbour into a block that would become too small.
        if ((span - old_len + new_len) as usize) < MIN_BLOCK {
            if be + 1 < nb {
                be += 1;
            } else {
                bs = bs.saturating_sub(1);
            }
        }
        let first_line = self.line_start[bs];
        let mut merged = std::mem::take(&mut self.blocks[bs]);
        for k in bs + 1..=be {
            merged.append(std::mem::take(&mut self.blocks[k]));
        }
        let ls = start - first_line;
        let le = ls + old_len;
        let lo = merged.breaks.partition_point(|(k, _)| *k < ls);
        let hi = merged.breaks.partition_point(|(k, _)| *k < le);
        let tail = merged.breaks.split_off(hi);
        merged.breaks.truncate(lo);
        let mut counts = Vec::with_capacity(new.len());
        for (k, (count, br)) in new.into_iter().enumerate() {
            let count = count.max(1);
            counts.push(count);
            if let (true, Some(b)) = (count > 1, br) {
                merged.breaks.push((ls + u32::try_from(k).unwrap_or(0), b));
            }
        }
        merged
            .breaks
            .extend(tail.into_iter().map(|(k, b)| (k - old_len + new_len, b)));
        merged.counts.splice(ls as usize..le as usize, counts);

        let mut pieces: Vec<Block> = Vec::new();
        if merged.counts.len() > MAX_BLOCK {
            let n = merged.counts.len();
            let parts = n.div_ceil(BLOCK_LINES);
            let each = n.div_ceil(parts);
            let mut counts = merged.counts.as_slice();
            let mut breaks = merged.breaks.into_iter().peekable();
            let mut base = 0usize;
            while !counts.is_empty() {
                let take = each.min(counts.len());
                let mut blk = Block {
                    counts: counts[..take].to_vec(),
                    breaks: Vec::new(),
                    sum: 0,
                };
                counts = &counts[take..];
                while let Some((k, _)) = breaks.peek() {
                    if (*k as usize) >= base + take {
                        break;
                    }
                    if let Some((k, b)) = breaks.next() {
                        blk.breaks.push((k - u32::try_from(base).unwrap_or(0), b));
                    }
                }
                blk.resum();
                pieces.push(blk);
                base += take;
            }
        } else if !merged.counts.is_empty() {
            merged.resum();
            pieces.push(merged);
        }
        self.blocks.splice(bs..=be, pieces);
        self.reindex();
    }
}
