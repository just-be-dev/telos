# How a run goes where it isn't obvious

## `?` in the body of a `given`

`?` leaves the body as `return` does, which ends its installation and restores the context around it:

    effect Counter =
        | Next -> Int
    impl CountingFrom(start: Int) for Counter {
        mut current = start
        Next => {
            current = current + 1
            current
        }
    }
    fn half(n: Int) -> Int? { n % 2 == 0 ? { Some(n / 2) } ?? { None } }
    fn opt(n: Int) -> Int? requires Counter {
        let a = {
            let x = half(n)?
            x + Counter.Next
        } given CountingFrom(10)
        Some(a + Counter.Next)
    }
    fn main() { (opt(4), opt(3), Counter.Next) given CountingFrom(100) }

This gives `(Some(114), None, 102)`.

Test: "leaving a given body ends its installation" in `runtime/engine_tests.blood`.

## A child fails while the parent waits for its sibling

The failure cancels the sibling (spec §9 rule 4), so the parent's join never gets a value:

    effect Api =
        | User -> String
    error PostsDown
    fn posts() -> Result<String, PostsDown> { PostsDown }
    fn main() requires Api {
        Task.scope(fn {
            let user = Task.Fork(fn { Api.User })
            let posts = Task.Fork(fn { posts() })
            (user.Join, posts.Join!)
        })!
    }

This gives `Err(PostsDown)`, as when `posts` is joined first. The parent leaves the scope's callback at the join, and the
scope gives the failure of its child.

Tests: "a failed child gives its scope its error while the parent waits for a sibling" in `embed/embed_tests.blood`, and `tasks/`.

## A release when its task is cancelled

A release finishes once it has begun, also when its task is cancelled while the release waits on the host. An actor serves such a
release before it stops. The release has its answers, everything else unwinds meanwhile, and the run ends as cancelled or with the
failure.

Tests: the ones on releases and actors in `embed/embed_tests.blood`, and `scopes/`.

## Where a limit on frames or scopes stops a run

- Frames. A call takes one frame: a function that calls itself reaches 2,097,151 levels under the default limit.
- Scopes. These are the closures and shared variables that a run holds. They are counted at a collection, which a low limit brings
  forward.

Tests: "a limit on scopes counts the closures a run holds" and "tail calls take no frames" in `runtime/engine_tests.blood`.
