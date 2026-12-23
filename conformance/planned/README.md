# Planned cases

Cases for behaviour the spec defines and Telos does not implement yet. They have the
layout and conventions of [`../extensions`](../extensions/README.md), with their own
`index.json`. `mise run conformance` and `mise run check` do not run them against
Telos. `blood/conformance/extensions_tests.blood` checks that they are well formed.

```sh
mise run conformance:planned                            # every planned case; fails until implemented
mise run conformance:planned --positive <area>/          # skip the rejection cases
```

There are none at the moment.

## Reading the results

- **Positive cases** fail until the feature exists.
- **Negative cases** may already count as passing, for the wrong reason: the program is
  rejected because it uses something unknown. They say nothing until the feature exists.
  They have no `check` report yet, since the diagnostics are not decided.

## When a case passes

`blood test telos.conformance` fails when a positive case passes. Then, in the same change:

1. Move the case, and the negative cases that go with it, to `../extensions/cases`.
2. List them in `../extensions/index.json`, with `added` naming the commit that
   specified the feature. Update the counts in its README and in the tests.
3. Pin a `check` report for each negative case, after comparing it with the spec.
