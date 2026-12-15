//! One-shot tokens for suspended work (spec §10, "Suspend" and "Complete"; §10.6).
//!
//! When a run suspends on work it cannot finish itself (a host operation, later a
//! parked task), it stores what it needs to resume in a [`TokenTable`] and hands the
//! host an opaque [`Token`]. Completing or cancelling consumes the token with
//! [`TokenTable::take`]. Each token can be taken once: a duplicate or stale token
//! fails with [`TokenError::Consumed`], and a token this table never issued fails
//! with [`TokenError::Unknown`]. A slot is reused only under a new generation, so an
//! old token never reaches a newer entry.
//!
//! Tokens are process-local handles. They are never durable operation IDs (§10.1).

use std::fmt;

/// An opaque handle to one entry of a [`TokenTable`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Token {
    slot: u32,
    generation: u32,
}

impl Token {
    /// The token as one integer, for hosts that pass it through a C or Wasm boundary.
    #[must_use]
    pub const fn to_bits(self) -> u64 {
        ((self.generation as u64) << 32) | self.slot as u64
    }

    /// The token [`to_bits`](Self::to_bits) produced. Any value is accepted here;
    /// [`TokenTable::take`] rejects values the table did not issue.
    #[must_use]
    #[allow(clippy::cast_possible_truncation)] // the two halves of the u64
    pub const fn from_bits(bits: u64) -> Self {
        Self { slot: bits as u32, generation: (bits >> 32) as u32 }
    }
}

/// Why a [`Token`] could not be taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TokenError {
    /// The table issued this token and it was already completed or cancelled.
    Consumed,
    /// The table never issued this token.
    Unknown,
}

impl fmt::Display for TokenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Consumed => "token was already completed or cancelled",
            Self::Unknown => "token was not issued by this run",
        })
    }
}

impl std::error::Error for TokenError {}

#[derive(Debug)]
struct Slot<T> {
    generation: u32,
    value: Option<T>,
}

/// Pending entries addressed by one-shot [`Token`]s.
#[derive(Debug)]
pub struct TokenTable<T> {
    slots: Vec<Slot<T>>,
    /// Empty slots whose generation can still advance.
    free: Vec<u32>,
    live: usize,
}

impl<T> Default for TokenTable<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> TokenTable<T> {
    /// An empty table.
    #[must_use]
    pub const fn new() -> Self {
        Self { slots: Vec::new(), free: Vec::new(), live: 0 }
    }

    /// Store `value` and return the only token that can take it.
    ///
    /// # Panics
    ///
    /// If more than `u32::MAX` entries are pending at once.
    pub fn issue(&mut self, value: T) -> Token {
        self.live += 1;
        if let Some(slot) = self.free.pop() {
            let entry = &mut self.slots[slot as usize];
            entry.value = Some(value);
            return Token { slot, generation: entry.generation };
        }
        let slot = u32::try_from(self.slots.len()).expect("fewer than 2^32 pending tokens");
        self.slots.push(Slot { generation: 0, value: Some(value) });
        Token { slot, generation: 0 }
    }

    /// The pending value of `token`, without consuming it.
    #[must_use]
    pub fn get(&self, token: Token) -> Option<&T> {
        let entry = self.slots.get(token.slot as usize)?;
        if entry.generation == token.generation { entry.value.as_ref() } else { None }
    }

    /// Consume `token` and return its value.
    ///
    /// # Errors
    ///
    /// [`TokenError::Consumed`] if it was already taken, [`TokenError::Unknown`] if this
    /// table never issued it.
    pub fn take(&mut self, token: Token) -> Result<T, TokenError> {
        let Some(entry) = self.slots.get_mut(token.slot as usize) else {
            return Err(TokenError::Unknown);
        };
        if token.generation > entry.generation {
            return Err(TokenError::Unknown);
        }
        if token.generation < entry.generation {
            return Err(TokenError::Consumed);
        }
        let value = entry.value.take().ok_or(TokenError::Consumed)?;
        self.live -= 1;
        // Retire a slot whose generation is exhausted instead of ever reusing a token.
        if let Some(next) = entry.generation.checked_add(1) {
            entry.generation = next;
            self.free.push(token.slot);
        }
        Ok(value)
    }

    /// Consume every pending token, oldest slot first: for shutting down a run.
    pub fn take_all(&mut self) -> Vec<(Token, T)> {
        let pending: Vec<Token> = self
            .slots
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.value.is_some())
            .map(|(slot, entry)| Token {
                slot: u32::try_from(slot).unwrap_or(u32::MAX),
                generation: entry.generation,
            })
            .collect();
        pending.into_iter().filter_map(|t| self.take(t).ok().map(|v| (t, v))).collect()
    }

    /// Number of pending tokens.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.live
    }

    /// Whether no token is pending.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.live == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_completes_once() {
        let mut table = TokenTable::new();
        let t = table.issue("answer");
        assert_eq!(table.get(t), Some(&"answer"));
        assert_eq!(table.take(t), Ok("answer"));
        assert_eq!(table.take(t), Err(TokenError::Consumed));
        assert_eq!(table.get(t), None);
        assert!(table.is_empty());
    }

    #[test]
    fn stale_tokens_never_reach_a_reused_slot() {
        let mut table = TokenTable::new();
        let old = table.issue(1);
        assert_eq!(table.take(old), Ok(1));
        let new = table.issue(2);
        assert_ne!(old, new);
        assert_eq!(table.take(old), Err(TokenError::Consumed));
        assert_eq!(table.take(new), Ok(2));
    }

    #[test]
    fn foreign_tokens_are_unknown() {
        let mut table: TokenTable<()> = TokenTable::new();
        assert_eq!(table.take(Token::from_bits(7)), Err(TokenError::Unknown));
        let t = table.issue(());
        let forged = Token { slot: t.slot, generation: t.generation + 1 };
        assert_eq!(table.take(forged), Err(TokenError::Unknown));
        assert_eq!(table.len(), 1);
    }

    #[test]
    fn bits_round_trip() {
        let t = Token { slot: 3, generation: u32::MAX };
        assert_eq!(Token::from_bits(t.to_bits()), t);
    }

    #[test]
    fn exhausted_slots_are_retired() {
        let mut table = TokenTable::new();
        let t = table.issue('a');
        table.slots[0].generation = u32::MAX;
        let last = Token { slot: t.slot, generation: u32::MAX };
        assert_eq!(table.take(last), Ok('a'));
        assert_eq!(table.take(last), Err(TokenError::Consumed));
        let fresh = table.issue('b');
        assert_eq!(fresh.slot, 1, "slot 0 is not reused");
    }

    #[test]
    fn take_all_consumes_everything_pending() {
        let mut table = TokenTable::new();
        let a = table.issue('a');
        let b = table.issue('b');
        assert_eq!(table.take(a), Ok('a'));
        let c = table.issue('c');
        assert_eq!(table.take_all(), vec![(c, 'c'), (b, 'b')]);
        assert!(table.is_empty());
        assert_eq!(table.take(b), Err(TokenError::Consumed));
    }
}
