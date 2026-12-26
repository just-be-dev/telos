# What the language server does with unusual input

The tests are `lsp/protocol_tests.blood` and `lsp/lsp_tests.blood`.

| Input                                                                                             | Answer                                                                                                                        |
| ------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------- |
| A message that is not JSON, not UTF-8, or no request, notification or response (a batch included) | An error answer with `id` null, code -32700 or -32600, and the session goes on. The header says where the next message starts |
| `\ud83d` alone in a string, which `JSON.stringify` writes for a text with half an emoji           | U+FFFD, as wide in UTF-16                                                                                                     |
| A `Content-Length` larger than memory                                                             | Reads what arrives; status 1 when the input ends                                                                              |
| A URI that is not escaped (`file:///my work/a.telos`, `/ä.telos`)                                 | A URI is a key: any string opens a document                                                                                   |
| Hover and definition on an error or effect in a pattern (`Err(Gone(id))`, `Ask.Get =>`)           | The declaration, as everywhere else the name stands                                                                           |
| The same on `Counter`, the effect `machine counter` declares inline                               | `effect Counter`, declared at the machine's `effect` keyword, which stands for the name                                       |

Only objects are messages and parameters. When the editor closes the server's output, the server ends by SIGPIPE.

## How the names are found

`ModuleGraph.link_with_references` links the entry a second time as an ordinary module, whose names all get a suffix, and walks the result.
So the linker itself needs to tell nobody which names it resolves.
