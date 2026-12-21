//! The machine's frame stack, in segments so that capturing and reinstating a
//! continuation costs O(segments), not O(frames).
//!
//! Every installation's prompt starts a new segment ([`Stack::push_segment`]), so the
//! frames from a prompt to the top are whole segments: a request moves those `Vec`s
//! into its continuation ([`Stack::split_off`]) and `resume` moves them back
//! ([`Stack::append`]). A request from a body recursing n deep inside one installation
//! moves one segment, however deep.

use crate::machine::Frame;

/// Frames moved off a [`Stack`], bottom segment first.
pub(crate) type Segments = Vec<Vec<Frame>>;

#[derive(Debug, Default)]
pub(crate) struct Stack {
    /// The segments below the top one, bottom first, with their start positions.
    below: Vec<(usize, Vec<Frame>)>,
    /// The position of `top[0]`.
    top_start: usize,
    top: Vec<Frame>,
}

impl Stack {
    pub(crate) fn len(&self) -> usize {
        self.top_start + self.top.len()
    }

    pub(crate) fn push(&mut self, frame: Frame) {
        self.top.push(frame);
    }

    /// Start a new segment at the current top, unless the top one is empty.
    pub(crate) fn push_segment(&mut self) {
        if !self.top.is_empty() {
            let start = self.len();
            let top = std::mem::take(&mut self.top);
            self.below.push((self.top_start, top));
            self.top_start = start;
        }
    }

    pub(crate) fn pop(&mut self) -> Option<Frame> {
        loop {
            if let Some(frame) = self.top.pop() {
                return Some(frame);
            }
            let (start, segment) = self.below.pop()?;
            self.top_start = start;
            // Drop the empty top's allocation; reuse the segment's.
            self.top = segment;
        }
    }

    /// The top frame.
    pub(crate) fn last(&self) -> Option<&Frame> {
        self.top.last().or_else(|| self.below.iter().rev().find_map(|(_, s)| s.last()))
    }

    /// The frame at position `at`.
    pub(crate) fn get(&self, at: usize) -> Option<&Frame> {
        if at >= self.top_start {
            return self.top.get(at - self.top_start);
        }
        let i = self.below.partition_point(|(start, _)| *start <= at).checked_sub(1)?;
        let (start, segment) = &self.below[i];
        segment.get(at - start)
    }

    /// Move the frames from `at`, which must start a segment, to the top.
    pub(crate) fn split_off(&mut self, at: usize) -> Segments {
        let mut moved = Vec::new();
        if at < self.len() {
            moved.push(std::mem::take(&mut self.top));
            while self.top_start > at {
                let Some((start, segment)) = self.below.pop() else { break };
                moved.push(std::mem::replace(&mut self.top, segment));
                self.top_start = start;
            }
            if self.top_start < at {
                // Not a segment boundary (never for a prompt); fall back to copying.
                let rest = self.top.split_off(at - self.top_start);
                moved.push(rest);
            } else if self.top_start == at {
                moved.push(std::mem::take(&mut self.top));
                if let Some((start, segment)) = self.below.pop() {
                    self.top_start = start;
                    self.top = segment;
                }
            }
            moved.retain(|s| !s.is_empty());
            moved.reverse();
        }
        moved
    }

    /// Put `segments` on top.
    pub(crate) fn append(&mut self, segments: Segments) {
        for segment in segments {
            if segment.is_empty() {
                continue;
            }
            self.push_segment();
            if self.top.is_empty() {
                self.top = segment;
            } else {
                self.top.extend(segment);
            }
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &Frame> {
        self.below.iter().flat_map(|(_, s)| s.iter()).chain(self.top.iter())
    }

    pub(crate) fn iter_mut(&mut self) -> impl Iterator<Item = &mut Frame> {
        self.below.iter_mut().flat_map(|(_, s)| s.iter_mut()).chain(self.top.iter_mut())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::Frame;

    fn frames(n: usize) -> Vec<Frame> {
        (0..n).map(|_| Frame::Negate { node: 0 }).collect()
    }

    #[test]
    fn split_and_append_move_whole_segments() {
        let mut s = Stack::default();
        for f in frames(3) {
            s.push(f);
        }
        s.push_segment();
        let at = s.len();
        for f in frames(4) {
            s.push(f);
        }
        s.push_segment();
        for f in frames(2) {
            s.push(f);
        }
        assert_eq!(s.len(), 9);
        assert!(s.get(8).is_some() && s.get(9).is_none() && s.get(0).is_some());
        let moved = s.split_off(at);
        assert_eq!(moved.iter().map(Vec::len).collect::<Vec<_>>(), vec![4, 2]);
        assert_eq!(s.len(), 3);
        s.push(frames(1).remove(0));
        s.append(moved);
        assert_eq!(s.len(), 10);
        let mut n = 0;
        while s.pop().is_some() {
            n += 1;
        }
        assert_eq!((n, s.len()), (10, 0));
    }
}
