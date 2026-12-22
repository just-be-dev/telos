# Planned cases

Cases for behaviour the spec defines and Telos does not implement yet. They have the
layout and conventions of [`../extensions`](../extensions/README.md), with their own
`index.json`. `mise run conformance` and `mise run check` do not run them against
Telos. `../tests/planned.rs` checks that they are well formed.

```sh
mise run conformance:planned                            # every planned case; fails until implemented
mise run conformance:planned --positive integers/       # skip the rejection cases
```

| feature | positive | negative | spec |
| --- | ---: | ---: | --- |
| `sized-integers` | 8 | 14 | §2.3.9, §2.3.7, §10, 12.30 |

## Reading the results

- **Positive cases** fail today because the types are unknown.
- **Negative cases** already count as passing, for the wrong reason: the program is
  rejected because it names an unknown type. They say nothing until the feature exists.
  They have no `check` report yet, since the diagnostics are not decided.
- An `int` in a run is a value of the entry's declared integer type. The case format
  has no separate form for fixed-width values.

## When a case passes

`tests/planned.rs` fails when a positive case passes. Then, in the same change:

1. Move the case, and the negative cases that go with it, to `../extensions/cases`.
2. List them in `../extensions/index.json`, with `added` naming the commit that
   specified the feature. Update the counts in its README and in the tests.
3. Pin a `check` report for each negative case, after comparing it with the spec.
