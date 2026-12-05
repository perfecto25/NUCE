// Ported from VS Code `src/vs/editor/common/tokens/contiguousTokensEditing.ts` and
// `lineTokens.ts` (`findIndexInTokensArray`) (MIT, Copyright (c) Microsoft Corporation), at tag
// 1.149.0.

//! Per-line token arrays and the edits applied to them.
//!
//! A line's tokens are a `Box<[u32]>` of `(start byte, metadata)` pairs followed by one
//! sentinel pair `(line length in bytes, 0)`:
//!
//! - an empty box is a line that has not been tokenized (VS Code's `null`);
//! - a box holding only the sentinel is a tokenized empty line (`EMPTY_LINE_TOKENS`);
//! - otherwise the first token starts at 0 and token *i* covers `[start_i, start_{i+1})`, the
//!   last one up to the sentinel.
//!
//! VS Code stores end offsets. The edit helpers below are ports of its code and work on that
//! form, so each converts the line to end offsets and back. An edit touches O(tokens on the
//! line), as upstream does.

/// One line's tokens, in the form described in the module docs.
pub(crate) type LineTokens = Box<[u32]>;

/// A line that has not been tokenized.
#[must_use]
pub(crate) fn untokenized() -> LineTokens {
    Box::new([])
}

/// A tokenized empty line.
#[must_use]
pub(crate) fn empty_line() -> LineTokens {
    Box::new([0, 0])
}

#[must_use]
pub(crate) fn is_untokenized(line: &[u32]) -> bool {
    line.is_empty()
}

fn is_empty_line(line: &[u32]) -> bool {
    line.len() == 2
}

/// The tokens of `line` without the sentinel.
#[must_use]
pub(crate) fn tokens_of(line: &[u32]) -> &[u32] {
    &line[..line.len().saturating_sub(2)]
}

/// Builds the stored form from the engine's output (`(start, metadata)` pairs) for a line of
/// `len` bytes (VS Code's `_massageTokens`).
#[must_use]
pub(crate) fn massage(tokens: &[u32], len: u32, default_metadata: u32) -> LineTokens {
    if len == 0 {
        return empty_line();
    }
    let mut out = Vec::with_capacity(tokens.len().max(2) + 2);
    if tokens.is_empty() {
        out.extend_from_slice(&[0, default_metadata]);
    } else {
        out.extend_from_slice(tokens);
    }
    out.extend_from_slice(&[len, 0]);
    out.into_boxed_slice()
}

/// `[start, meta, ..., len, 0]` to `[end, meta, ...]`.
fn to_ends(line: &[u32]) -> Vec<u32> {
    let n = line.len() / 2 - 1;
    let mut ends = Vec::with_capacity(n * 2);
    for i in 0..n {
        ends.push(line[2 * (i + 1)]);
        ends.push(line[2 * i + 1]);
    }
    ends
}

/// `[end, meta, ...]` to `[start, meta, ..., len, 0]`.
fn from_ends(ends: &[u32]) -> LineTokens {
    let n = ends.len() / 2;
    let mut out = Vec::with_capacity(2 * n + 2);
    for i in 0..n {
        out.push(if i == 0 { 0 } else { ends[2 * (i - 1)] });
        out.push(ends[2 * i + 1]);
    }
    out.push(if n == 0 { 0 } else { ends[2 * (n - 1)] });
    out.push(0);
    out.into_boxed_slice()
}

/// `LineTokens.findIndexInTokensArray` over end offsets.
fn find_index(ends: &[u32], desired: u32) -> usize {
    if ends.len() <= 2 {
        return 0;
    }
    let mut low = 0usize;
    let mut high = ends.len() / 2 - 1;
    while low < high {
        let mid = low + (high - low) / 2;
        let end = ends[mid * 2];
        match end.cmp(&desired) {
            std::cmp::Ordering::Equal => return mid + 1,
            std::cmp::Ordering::Less => low = mid + 1,
            std::cmp::Ordering::Greater => high = mid,
        }
    }
    low
}

/// The line length in bytes. `line` must be tokenized.
fn text_len(line: &[u32]) -> u32 {
    line[line.len() - 2]
}

/// `ContiguousTokensEditing.deleteBeginning`.
#[must_use]
pub(crate) fn delete_beginning(line: LineTokens, to: u32) -> LineTokens {
    if is_untokenized(&line) || is_empty_line(&line) {
        return line;
    }
    delete(line, 0, to)
}

/// `ContiguousTokensEditing.deleteEnding`.
#[must_use]
pub(crate) fn delete_ending(line: LineTokens, from: u32) -> LineTokens {
    if is_untokenized(&line) || is_empty_line(&line) {
        return line;
    }
    let len = text_len(&line);
    delete(line, from, len)
}

/// `ContiguousTokensEditing.delete`: removes the bytes `[from, to)` from the line's text.
#[must_use]
pub(crate) fn delete(line: LineTokens, from: u32, to: u32) -> LineTokens {
    if is_untokenized(&line) || is_empty_line(&line) {
        return line;
    }
    let len = text_len(&line);
    let to = to.min(len);
    let from = from.min(to);
    if from == to {
        return line;
    }
    let mut t = to_ends(&line);
    let count = t.len() / 2;

    // Special case: deleting everything.
    if from == 0 && t[t.len() - 2] == to {
        return empty_line();
    }

    let from_ti = find_index(&t, from);
    let from_start = if from_ti > 0 { t[(from_ti - 1) * 2] } else { 0 };
    let from_end = t[from_ti * 2];
    let delta = to - from;

    if to < from_end {
        // The deleted range is inside a single token.
        for i in from_ti..count {
            t[i * 2] -= delta;
        }
        return from_ends(&t);
    }

    let (mut dest, mut last_end) = if from_start == from {
        (from_ti * 2, from_start)
    } else {
        t[from_ti * 2] = from;
        ((from_ti + 1) * 2, from)
    };
    for ti in (from_ti + 1)..count {
        let end = i64::from(t[ti * 2]) - i64::from(delta);
        if end > i64::from(last_end) {
            t[dest] = u32::try_from(end).unwrap_or(u32::MAX);
            t[dest + 1] = t[ti * 2 + 1];
            dest += 2;
            last_end = t[dest - 2];
        }
    }
    t.truncate(dest);
    from_ends(&t)
}

/// `ContiguousTokensEditing.append`: `other`'s text follows `line`'s.
#[must_use]
pub(crate) fn append(line: LineTokens, other: LineTokens) -> LineTokens {
    if is_empty_line(&other) {
        return line;
    }
    if is_empty_line(&line) {
        return other;
    }
    if is_untokenized(&line) {
        return line;
    }
    if is_untokenized(&other) {
        // The combined line length cannot be determined.
        return untokenized();
    }
    let mut ends = to_ends(&line);
    let delta = text_len(&line);
    let other_ends = to_ends(&other);
    for pair in other_ends.as_chunks::<2>().0 {
        ends.push(pair[0] + delta);
        ends.push(pair[1]);
    }
    from_ends(&ends)
}

/// `ContiguousTokensEditing.insert`: `len` bytes of text are inserted at `at`. Text inserted
/// inside a token, or at the boundary after one, takes that token's metadata (at the start of
/// the line, the first token's).
#[must_use]
pub(crate) fn insert(line: LineTokens, at: u32, len: u32) -> LineTokens {
    if is_untokenized(&line) || is_empty_line(&line) {
        return line;
    }
    let mut t = to_ends(&line);
    let count = t.len() / 2;
    let mut from_ti = find_index(&t, at);
    if from_ti > 0 && t[(from_ti - 1) * 2] == at {
        from_ti -= 1;
    }
    for i in from_ti..count {
        t[i * 2] += len;
    }
    from_ends(&t)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Per-byte metadata of a tokenized line.
    fn expand(line: &[u32]) -> Vec<u32> {
        let mut out = Vec::new();
        let tokens = tokens_of(line);
        let len = text_len(line) as usize;
        for (i, pair) in tokens.as_chunks::<2>().0.iter().enumerate() {
            let end = tokens.get(2 * (i + 1)).map_or(len, |&e| e as usize);
            out.resize(end, pair[1]);
        }
        out
    }

    fn line(tokens: &[(u32, u32)], len: u32) -> LineTokens {
        let flat: Vec<u32> = tokens.iter().flat_map(|&(s, m)| [s, m]).collect();
        massage(&flat, len, 99)
    }

    struct Rng(u64);
    impl Rng {
        fn next(&mut self, n: u32) -> u32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            u32::try_from(self.0 % u64::from(n)).unwrap()
        }
    }

    #[test]
    fn insert_inside_a_token_takes_its_metadata() {
        // [0,4) = 1, [4,9) = 2, [9,12) = 3
        let l = line(&[(0, 1), (4, 2), (9, 3)], 12);
        let r = insert(l, 6, 1);
        assert_eq!(&*r, &[0, 1, 4, 2, 9 + 1, 3, 13, 0]);
    }

    #[test]
    fn insert_at_a_boundary_extends_the_previous_token() {
        let l = line(&[(0, 1), (4, 2)], 8);
        let r = insert(l, 4, 2);
        assert_eq!(&*r, &[0, 1, 6, 2, 10, 0]);
        let l = line(&[(0, 1), (4, 2)], 8);
        // At the line start, the first token.
        assert_eq!(&*insert(l, 0, 1), &[0, 1, 5, 2, 9, 0]);
    }

    #[test]
    fn untokenized_and_empty_lines_are_left_alone() {
        assert!(insert(untokenized(), 0, 3).is_empty());
        assert_eq!(&*insert(empty_line(), 0, 3), &[0, 0]);
        assert!(delete(untokenized(), 0, 3).is_empty());
        assert!(append(untokenized(), line(&[(0, 1)], 3)).is_empty());
        assert!(append(line(&[(0, 1)], 3), untokenized()).is_empty());
        let l = line(&[(0, 1)], 3);
        assert_eq!(&*append(l.clone(), empty_line()), &*l);
        assert_eq!(&*append(empty_line(), l.clone()), &*l);
    }

    #[test]
    fn deleting_everything_gives_the_empty_line() {
        let l = line(&[(0, 1), (2, 2)], 5);
        assert_eq!(&*delete(l, 0, 5), &[0, 0]);
    }

    #[test]
    fn edits_agree_with_a_per_byte_model() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for _ in 0..2000 {
            // A random tokenized line with 1..6 tokens.
            let n = 1 + rng.next(6);
            let mut starts = vec![0u32];
            for _ in 1..n {
                let last = *starts.last().unwrap();
                starts.push(last + 1 + rng.next(5));
            }
            let len = starts.last().unwrap() + 1 + rng.next(5);
            let toks: Vec<(u32, u32)> = starts.iter().map(|&s| (s, 100 + rng.next(4))).collect();
            let mut l = line(&toks, len);
            let mut model = expand(&l);
            assert_eq!(model.len(), len as usize);
            for _ in 0..4 {
                if model.is_empty() {
                    break;
                }
                let m_len = u32::try_from(model.len()).unwrap();
                if rng.next(2) == 0 {
                    let a = rng.next(m_len + 1);
                    let b = a + rng.next(m_len - a + 1);
                    l = delete(l, a, b);
                    model.drain(a as usize..b as usize);
                } else {
                    let at = rng.next(m_len + 1);
                    let ins = 1 + rng.next(3);
                    let meta = if at == 0 {
                        model[0]
                    } else {
                        model[at as usize - 1]
                    };
                    l = insert(l, at, ins);
                    for _ in 0..ins {
                        model.insert(at as usize, meta);
                    }
                }
                if is_empty_line(&l) {
                    // Everything was deleted; later edits are no-ops on an empty line.
                    assert!(model.is_empty());
                    break;
                }
                assert_eq!(expand(&l), model);
            }
        }
    }

    #[test]
    fn append_joins_two_lines() {
        let a = line(&[(0, 1), (2, 2)], 4);
        let b = line(&[(0, 3), (1, 4)], 3);
        let r = append(a, b);
        assert_eq!(expand(&r), [1, 1, 2, 2, 3, 4, 4]);
    }

    #[test]
    fn delete_across_tokens_trims_the_boundaries() {
        // [0,3)=1 [3,6)=2 [6,9)=3: delete [2,7)
        let l = line(&[(0, 1), (3, 2), (6, 3)], 9);
        let r = delete(l, 2, 7);
        assert_eq!(expand(&r), [1, 1, 3, 3]);
    }
}
