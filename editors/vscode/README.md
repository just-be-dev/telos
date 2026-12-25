# Telos for VS Code

Debug a Telos program in VS Code: breakpoints in the margin, steps both ways and values as you go. It also gives
`.telos` files their colors. It isn't on the marketplace, so you install it from this checkout.

![A run that stands at a breakpoint in VS Code](https://raw.githubusercontent.com/just-be-dev/telos/main/docs/screenshots/vscode.png)

## Install

You need Python 3 for the first line, and a `telos` that has `telos debug --dap`: `mise run build:telos` makes
`blood/out/telos`.

```sh
mise run editor:vscode
code --install-extension editors/vscode/telos.vsix
```

If `telos` isn't on your PATH, say where it is in the setting `telos.command`.

## Use

Open a `.telos` file, click left of a line number to set a breakpoint, and press F5. That runs `main`.

- When the run asks for something that its host would give, a box asks you for it: `80`, `"desk"`, or whatever fits.
- The two buttons next to "Step Out" go back: one step, or to the breakpoint before this one.
- The debug console shows a value by its name, and takes `why sum`, `handlers`, `effects` and `tasks`.
- To go through a run that the [devtools](../../docs/devtools.md) saved, right-click its `.telos-run.json` and pick
  "Debug This Telos Run".

For arguments, another entry or a recording with your edited program, add a `launch.json`. The
[debugging guide](../../docs/debugging.md#in-your-editor) has what goes in it.

## Work on it

`extension.js` is all of it, without a build. After a change, run the two lines from above again and reload the
window. `test/vscode.test.ts` plays the box for answers.
