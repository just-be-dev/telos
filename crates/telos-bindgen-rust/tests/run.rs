//! The recorded bindings (`tests/fixtures/*.rs`, kept current by `tests/generate.rs`)
//! compiled against `telos-host` and run against their scripts: typed calls, host
//! traits answering requests, failure and cleanup, and the contract check.

#[allow(dead_code, unreachable_pub)]
#[rustfmt::skip]
#[path = "fixtures/checkers.rs"]
mod checkers;
#[allow(dead_code, unreachable_pub)]
#[rustfmt::skip]
#[path = "fixtures/inventory.rs"]
mod inventory;
#[allow(dead_code, unreachable_pub)]
#[rustfmt::skip]
#[path = "fixtures/session.rs"]
mod session;

use std::collections::{BTreeMap, VecDeque};

use telos_host::{Cleanup, Codec, Error, HostFailure, HostResult, HostValue, Int, RequestFailure};

const MAIN: &str = include_str!("../../telos-cli/tests/fixtures/inventory/main.telos");
const LEDGER: &str = include_str!("../../telos-cli/tests/fixtures/inventory/ledger.telos");
const CHECKERS: &str = include_str!("../../../examples/checkers/checkers.telos");
const SESSION: &str = include_str!("fixtures/session.telos");

fn int(n: i64) -> Int {
    Int::from(n)
}

// --- inventory: generic and included effects, an opaque type, errors -------------

#[derive(Default)]
struct Shop {
    stock: BTreeMap<String, Int>,
    log: Vec<String>,
    broken: bool,
}

impl inventory::Reader<String, Int> for Shop {
    fn get(&mut self, key: String) -> HostResult<Option<Int>> {
        Ok(self.stock.get(&key).cloned())
    }
}

impl inventory::Store<String, Int> for Shop {
    fn put(&mut self, key: String, value: Int) -> HostResult<()> {
        if self.broken {
            return Err(HostFailure::msg("the store is read-only"));
        }
        self.stock.insert(key, value);
        Ok(())
    }

    fn get(&mut self, key: String) -> HostResult<Option<Int>> {
        Ok(self.stock.get(&key).cloned())
    }
}

impl inventory::Log for Shop {
    fn info(&mut self, message: String) -> HostResult<()> {
        self.log.push(message);
        Ok(())
    }
}

fn inventory() -> inventory::Script {
    inventory::Script::load(&[("main", MAIN), ("ledger", LEDGER)]).expect("loads")
}

#[test]
fn inventory_pure_entries_take_and_return_typed_values() {
    let s = inventory();
    assert_eq!(s.charge(int(5)).expect("runs"), Ok(int(5)));
    let refused = s.charge(int(200)).expect("runs");
    assert_eq!(refused, Err(inventory::Overdrawn { by: int(200) }));
    assert_eq!(refused.expect_err("overdrawn").to_string(), "Overdrawn(200)");
    let lines = vec![
        inventory::Line::Line { sku: "a".to_owned(), quantity: int(2), note: "gift".to_owned() },
        inventory::Line::Void,
    ];
    assert_eq!(s.lines(lines).expect("runs"), int(2));
    // An opaque value comes back whole and goes back in unchanged.
    let account = s.account("ada".to_owned()).expect("runs");
    assert_eq!(inventory::Account::decode(account.encode()), Ok(account));
}

#[test]
fn inventory_requests_reach_the_host_traits() {
    let s = inventory();
    let mut shop = Shop::default();
    shop.stock.insert("a".to_owned(), int(1));
    assert_eq!(s.restock(&mut shop, "a".to_owned(), int(2)).expect("runs"), Ok(int(3)));
    assert_eq!(shop.stock["a"], int(3));
    assert_eq!(shop.log, ["restock"]);
    let missing = s.restock(&mut shop, "b".to_owned(), int(1)).expect("runs");
    assert_eq!(missing, Err(inventory::Missing { sku: "b".to_owned() }));
    // A generic entry: the host picks the key and value types.
    let peeked: Option<Int> = s.peek(&mut shop, "a".to_owned()).expect("runs");
    assert_eq!(peeked, Some(int(3)));
}

#[test]
fn a_failed_request_cancels_the_execution() {
    let s = inventory();
    let mut shop = Shop { broken: true, ..Shop::default() };
    shop.stock.insert("a".to_owned(), int(1));
    match s.restock(&mut shop, "a".to_owned(), int(2)) {
        Err(Error::Request { effect, op, failure: RequestFailure::Host(h), cleanup }) => {
            assert_eq!((effect.as_str(), op.as_str()), ("Store", "Put"));
            assert_eq!(h.to_string(), "the store is read-only");
            assert!(matches!(cleanup, Cleanup::Completed), "{cleanup:?}");
        }
        other => panic!("expected a failed request, got {other:?}"),
    }
    assert_eq!(shop.stock["a"], int(1));
}

#[test]
fn a_changed_contract_is_refused_at_load() {
    // A body change keeps the contract: the bindings still fit.
    let body = MAIN.replace("Log.Info(\"restock\")", "Log.Info(\"restocking\")");
    assert!(inventory::Script::load(&[("main", &body), ("ledger", LEDGER)]).is_ok());
    // A changed operation signature does not.
    let changed = MAIN
        .replace("Info(message: String)", "Info(message: String, level: Int)")
        .replace("Log.Info(\"restock\")", "Log.Info(\"restock\", 1)");
    match inventory::Script::load(&[("main", &changed), ("ledger", LEDGER)]) {
        Err(Error::Incompatible { expected, found, differences }) => {
            assert_eq!(expected, inventory::FINGERPRINT);
            assert_ne!(found, expected);
            assert_eq!(differences, ["effect Log changed at operations[0].params (length 1 -> 2)"]);
        }
        other => panic!("expected an incompatible contract, got {:?}", other.err()),
    }
    // A removed entry too, and a missing module is a load error.
    let removed = MAIN.replace("fn charge(", "fn charge_now(");
    match inventory::Script::load(&[("main", &removed), ("ledger", LEDGER)]) {
        Err(Error::Incompatible { differences, .. }) => {
            assert_eq!(differences, ["entry charge is gone"]);
        }
        other => panic!("expected an incompatible contract, got {:?}", other.err()),
    }
    assert!(matches!(inventory::Script::load(&[("main", MAIN)]), Err(Error::Load(_))));
    assert_eq!(inventory::MODULES, ["main", "ledger"]);
}

#[test]
fn stale_checkers_bindings_name_the_sections_as_the_typescript_ones_do() {
    // The same edits and the same lines as `test/bind.test.ts` ("stale bindings").
    let differences = |source: &str| match checkers::Script::load(&[("checkers", source)]) {
        Err(Error::Incompatible { differences, .. }) => differences,
        other => panic!("expected an incompatible contract, got {:?}", other.err()),
    };
    let from = "    | Write(text: String) -> Unit\n";
    assert!(CHECKERS.contains(from));
    let beep = CHECKERS.replace(from, "    | Write(text: String) -> Unit\n    | Beep -> Unit\n");
    assert_eq!(differences(&beep), ["effect Terminal changed at operations (length 2 -> 3)"]);
    assert_eq!(differences(&CHECKERS.replace("abs(", "absolute(")), ["entry abs is gone"]);
}

// --- checkers: records, recursive unions, error sets, a host-implemented game ------

fn checkers() -> checkers::Script {
    checkers::Script::load(&[("checkers", CHECKERS)]).expect("loads")
}

/// A terminal fed scripted lines; it records what the game writes.
struct Console {
    input: VecDeque<String>,
    output: Vec<String>,
}

impl checkers::Terminal for Console {
    fn read_line(&mut self) -> HostResult<Option<Vec<String>>> {
        Ok(self.input.pop_front().map(|l| l.chars().map(String::from).collect()))
    }

    fn write(&mut self, text: String) -> HostResult<()> {
        self.output.push(text);
        Ok(())
    }
}

fn square(col: i64, row: i64) -> checkers::Square {
    checkers::Square { col: int(col), row: int(row) }
}

/// A legal opening move for Black, found through the pure entries.
fn opening(s: &checkers::Script) -> (checkers::Square, checkers::Square) {
    let board = s.new_board().expect("runs");
    for row in 1..=8 {
        for col in 1..=8 {
            for (dc, dr) in [(-1, -1), (1, -1), (-1, 1), (1, 1)] {
                let (from, to) = (square(col, row), square(col + dc, row + dr));
                let path =
                    s.check_path(board.clone(), checkers::Player::Black, from.clone(), to.clone());
                if let Ok(Ok(checkers::Path::Step)) = path {
                    return (from, to);
                }
            }
        }
    }
    panic!("Black has no opening move")
}

fn notation(sq: &checkers::Square) -> String {
    let col = u8::try_from(sq.col.to_i64().expect("small")).expect("a file");
    format!("{}{}", char::from(b'a' + col - 1), sq.row)
}

#[test]
fn checkers_pure_entries_round_trip_the_game_types() {
    let s = checkers();
    assert_eq!(s.opponent(checkers::Player::Black).expect("runs"), checkers::Player::White);
    let board = s.new_board().expect("runs");
    assert_eq!(board.len(), 8);
    let line: Vec<String> = "c3-d4".chars().map(String::from).collect();
    assert_eq!(s.parse(line).expect("runs"), checkers::Command::Move(square(3, 3), square(4, 4)));
    let won = checkers::Outcome::Won {
        winner: checkers::Player::White,
        reason: checkers::EndReason::Resignation,
    };
    assert_eq!(s.message(won).expect("runs"), "Black quits. White wins.");
    let far = s.check_squares(square(1, 1), square(9, 9)).expect("runs");
    assert!(far.is_err(), "off the board");
    let (from, to) = opening(&s);
    let ((turn, after), result) = s
        .apply_move(board, checkers::Player::Black, from.clone(), to.clone(), checkers::Path::Step)
        .expect("runs");
    assert_eq!(result, checkers::MoveResult::Moved);
    assert!(s.cell(after.clone(), from).expect("runs").is_none());
    assert_eq!(
        s.cell(after, to).expect("runs"),
        Some(checkers::Piece::Man(checkers::Player::Black))
    );
    assert!(matches!(turn, checkers::TurnState::Choosing { .. }), "{turn:?}");
}

#[test]
fn checkers_plays_through_the_terminal_trait() {
    let s = checkers();
    let (from, to) = opening(&s);
    let mut console = Console {
        input: [
            "?".to_owned(),
            "zz".to_owned(),
            format!("{}-{}", notation(&from), notation(&to)),
            "q".to_owned(),
        ]
        .into(),
        output: Vec::new(),
    };
    let outcome = s.play(&mut console).expect("runs");
    // Black moved, then White quit.
    assert_eq!(
        outcome,
        checkers::Outcome::Won {
            winner: checkers::Player::Black,
            reason: checkers::EndReason::Resignation
        }
    );
    let text = console.output.concat();
    assert!(text.contains("Type a move as two squares"), "help was shown");
    assert!(text.contains("Could not read that"), "the bad line was reported");
    assert!(text.ends_with("White quits. Black wins.\n"), "{text}");
}

/// A game the host runs itself: it implements `Game` instead of the script's machine.
struct Referee {
    turns: VecDeque<checkers::TurnState>,
    moves: Vec<(checkers::Square, checkers::Square)>,
}

impl checkers::Game for Referee {
    fn move_(
        &mut self,
        from: checkers::Square,
        to: checkers::Square,
    ) -> HostResult<Result<checkers::MoveResult, checkers::GameOverOrIllegalMove>> {
        self.moves.push((from, to));
        Ok(Err(checkers::IllegalMove { reason: "not on my watch".to_owned() }.into()))
    }

    fn resign(&mut self) -> HostResult<()> {
        Ok(())
    }

    fn turn(&mut self) -> HostResult<checkers::TurnState> {
        self.turns.pop_front().ok_or_else(|| HostFailure::msg("no more turns"))
    }

    fn snapshot(&mut self) -> HostResult<checkers::Board> {
        Ok(vec![vec![None; 8]; 8])
    }
}

#[test]
fn checkers_answers_a_host_implemented_game() {
    let s = checkers();
    let board = s.new_board().expect("runs");
    let turn = s.start_turn(board, checkers::Player::Black).expect("runs");
    let mut host = (
        Referee { turns: VecDeque::new(), moves: Vec::new() },
        Console { input: ["c3-d4".to_owned()].into(), output: Vec::new() },
    );
    s.step(&mut host, turn).expect("runs");
    assert_eq!(host.0.moves, [(square(3, 3), square(4, 4))]);
    assert!(host.1.output.concat().contains("not on my watch"));
    // `play_game` asks the host for turns until it fails one.
    match s.play_game(&mut host) {
        Err(Error::Request { effect, op, failure: RequestFailure::Host(_), .. }) => {
            assert_eq!((effect.as_str(), op.as_str()), ("Game", "Turn"));
        }
        other => panic!("expected the failed Turn, got {other:?}"),
    }
}

impl checkers::Game for (Referee, Console) {
    fn move_(
        &mut self,
        from: checkers::Square,
        to: checkers::Square,
    ) -> HostResult<Result<checkers::MoveResult, checkers::GameOverOrIllegalMove>> {
        self.0.move_(from, to)
    }

    fn resign(&mut self) -> HostResult<()> {
        self.0.resign()
    }

    fn turn(&mut self) -> HostResult<checkers::TurnState> {
        self.0.turn()
    }

    fn snapshot(&mut self) -> HostResult<checkers::Board> {
        self.0.snapshot()
    }
}

impl checkers::Terminal for (Referee, Console) {
    fn read_line(&mut self) -> HostResult<Option<Vec<String>>> {
        self.1.read_line()
    }

    fn write(&mut self, text: String) -> HostResult<()> {
        self.1.write(text)
    }
}

// --- session: cleanup after a failed request, Never answers, recursion -------------

#[derive(Default)]
struct Desk {
    notes: Vec<String>,
    answer: Option<i64>,
}

impl session::Journal for Desk {
    fn note(&mut self, text: String) -> HostResult<()> {
        self.notes.push(text);
        Ok(())
    }
}

impl session::Ask for Desk {
    fn question(&mut self, prompt: String) -> HostResult<Int> {
        self.notes.push(format!("asked {prompt}"));
        self.answer.map(int).ok_or_else(|| HostFailure::msg("no answer"))
    }

    fn stop(&mut self) -> HostResult<std::convert::Infallible> {
        Err(HostFailure::msg("stopped"))
    }
}

fn session() -> session::Script {
    session::Script::load(&[("session", SESSION)]).expect("loads")
}

#[test]
fn a_session_releases_its_resource_after_a_failed_request() {
    let s = session();
    let mut desk = Desk { answer: Some(21), ..Desk::default() };
    assert_eq!(s.session(&mut desk, "n?".to_owned()).expect("runs"), Ok(int(42)));
    assert_eq!(desk.notes, ["open", "asked n?", "close"]);
    let mut desk = Desk { answer: Some(-1), ..Desk::default() };
    let refused = s.session(&mut desk, "n?".to_owned()).expect("runs");
    assert_eq!(refused, Err(session::Refused { reason: "negative".to_owned() }));
    // The host fails the question: the run is cancelled there and `close` still runs.
    let mut desk = Desk::default();
    match s.session(&mut desk, "n?".to_owned()) {
        Err(Error::Request { op, cleanup: Cleanup::Completed, .. }) => assert_eq!(op, "Question"),
        other => panic!("expected a cancelled run with its cleanup, got {other:?}"),
    }
    assert_eq!(desk.notes, ["open", "asked n?", "close"]);
    // An operation answering `Never` can only fail.
    let err = s.halt(&mut desk).expect_err("stopped");
    assert!(err.to_string().contains("request Ask.Stop failed"), "{err}");
}

#[test]
fn recursive_generic_and_record_types_round_trip() {
    let s = session();
    let tree = session::Tree::Node {
        left: Box::new(session::Tree::Leaf(int(1))),
        right: Box::new(session::Tree::Node {
            left: Box::new(session::Tree::Leaf(int(2))),
            right: Box::new(session::Tree::Leaf(int(3))),
        }),
    };
    assert_eq!(s.sum(tree).expect("runs"), int(6));
    let swapped = s.swap(session::Pair::Pair(int(1), "one".to_owned())).expect("runs");
    assert_eq!(swapped, session::Pair::Pair("one".to_owned(), int(1)));
    let origin = s.origin().expect("runs");
    assert_eq!((origin.x, origin.y), (int(0), int(0)));
}

#[test]
fn a_value_of_the_wrong_shape_does_not_decode() {
    let wrong = HostValue::string("Black");
    let e = checkers::Player::decode(wrong).expect_err("a string is not a Player");
    assert_eq!(e.to_string(), "expected Player, found \"Black\"");
    let square = HostValue::Record([("col".to_owned(), HostValue::int(1))].into());
    assert!(checkers::Square::decode(square).is_err(), "a missing field");
    let piece = checkers::Piece::Man(checkers::Player::White).encode();
    assert_eq!(checkers::Piece::decode(piece), Ok(checkers::Piece::Man(checkers::Player::White)));
}
