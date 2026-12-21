// Write telos.tmLanguage.json from src/grammar.ts.
import { writeFileSync } from "node:fs";
import { grammarJson } from "./grammar.ts";
import { GRAMMAR_PATH } from "./textmate.ts";

writeFileSync(GRAMMAR_PATH, grammarJson());
console.log(`wrote ${GRAMMAR_PATH}`);
