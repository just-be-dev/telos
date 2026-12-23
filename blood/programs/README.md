# Programs only this port runs

Telos programs that use what is built here first, so the Rust checker refuses them. They have the form of `test/std`: each `test_` function
has its result in the `// expect:` comment before it. `blood test cli` runs them all (`cli/programs_tests.blood`). They belong in `test/std` once the
Rust is gone.
