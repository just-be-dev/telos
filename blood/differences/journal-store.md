# Where the journal's file store differs from Rust on purpose

`journal/file.blood` against `FileStore` of crates/telos-journal/src/store.rs. The file format is the same, and each side opens
the other's files. The tests are in `journal/file_tests.blood`; each fails without its fix. `tools/parity_journal_store.py scan`
predicts both sides' answers on damaged journals and lets only the entries marked (scan) differ.

## Records that a power loss could take back

- **Opening syncs the file.** A worker killed between its write and its sync leaves a whole frame in memory only. Rust's next
  open reports that record without a sync, so a host can act on it and lose it. Test: "power loss at every edge, then again at every
  edge of the recovery".
- **Opening writes the last frame again before that sync.** After a sync has failed, Linux takes the pages for written: a later
  sync succeeds and the bytes are still not on the disk. Test: "a failed sync loses pages that still read as written".
- **A failed append is cut off at once.** Rust leaves its frame in the file and the next open believes a record that was reported as
  failed. Should the cut fail too, the record may come back, but then it is durable. Test: "a record whose append failed is not
  believed later".
- **Every open syncs the folder.** In Rust only the open that made the file does, so if that worker dies first nobody does, and
  a power loss takes the whole file. Tests: "an opened journal keeps its name although its maker never synced the folder", "power
  loss at every edge ...".
- **The folder of a plain name is the current one; that of a link is the target's.** Rust syncs nothing for `run.journal`, and
  the link's folder for a link. Test: "the folder a linked journal is really in is synced".
- **A file deleted or replaced while it was being opened is opened again.** In Rust the new holder of the lock goes on
  appending to a file without a name. Test: "a journal deleted while it is opened is made again".

## Damage taken for an interrupted append (scan)

Rust cuts whatever looks shorter than its header says, so a damaged length throws away every record after it. Here a tail is cut
only if one interrupted append can have left it; anything else is `Corrupt` and stays in the file. That is, the tail begins with the
text of a header, exactly as it is written, and nothing follows the frame. A frame whose payload fits its checksum under another length
has a damaged length. So has one with whole frames after it up to the end of the file.
Tests: "a damaged length cuts nothing", "a header damaged past reading cuts nothing".

As in Rust, a final frame of the right length with a wrong checksum counts as interrupted and is cut.

## An interrupted append taken for damage (scan)

After a power loss the file may be longer than what was written, and sectors land in any order; what is missing reads as zeros.
Rust refuses such a journal from 96 zeros on, and the run cannot be recovered. Here zeros from the end of the header text to the end
of a sector are an append that did not finish. Tests: "a tail of zeros is an interrupted append", "sectors of an append land
in any order".

## Lengths (scan)

- **A length near 2^64 is damage or an interrupted append.** Rust's sum overflows and it panics. Test: "a length near the
  integer limit does not overflow".
- **A length with a `+` or more than 16 digits is damage.** Rust reads both; nothing writes them. Same test.

## What remains

- An interrupted append of a record that itself holds journal text is `Corrupt` when the file happens to end exactly where a frame of
  that text does: it looks like a damaged frame before a good one. Test: "an interrupted append may hold a journal's text".
- A file system that shows old disk contents in place of unwritten sectors, instead of zeros, leaves a tail that is `Corrupt`.
- Opening needs a disk that can be written: on a full copy-on-write file system it fails, where Rust reads the journal.
- The folders above the journal's are the host's to sync, and so is a link to it.
- The lock is `flock`, as in Rust: it binds only those who ask for it, and on network file systems it is as good as the server.
