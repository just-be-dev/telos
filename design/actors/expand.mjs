// Prototype of `actor`: rewrites actor declarations into today's Telos. Not for real use.
import { readFileSync, writeFileSync } from "node:fs";
const [, , input, output] = process.argv;
let src = readFileSync(input, "utf8");
const close = (s, i) => { const o = s[i], c = { "{": "}", "(": ")", "<": ">", "[": "]" }[o]; let d = 0, q = false;
  for (let k = i; k < s.length; k++) { const h = s[k]; if (h === '"' && s[k - 1] !== "\\") q = !q; if (q) continue; if (h === o) d++; else if (h === c && !(c === ">" && (s[k - 1] === "-" || s[k - 1] === "="))) { if (--d === 0) return k; } } throw Error("unclosed " + o + " at " + s.slice(i, i + 60)); };
const openBack = (s, i) => { let d = 0; for (let k = i; k >= 0; k--) { if (s[k] === "}") d++; else if (s[k] === "{" && --d === 0) return k; } throw Error("no open"); };
const split = (s, sep = ",") => { const out = []; let d = 0, cur = ""; for (let k = 0; k < s.length; k++) { const h = s[k]; if ("([{<".includes(h)) d++; if (")]}".includes(h) || (h === ">" && s[k - 1] !== "-" && s[k - 1] !== "=")) d--; if (h === sep && d === 0) { out.push(cur); cur = ""; } else cur += h; } if (cur.trim()) out.push(cur); return out.map((x) => x.trim()).filter(Boolean); };
const low = (n) => n[0].toLowerCase() + n.slice(1);
const actors = [];
for (;;) {
  const m = /^(pub )?actor (\w+)(\(([^)]*)\))? ?\{/m.exec(src); if (!m) break;
  const at = m.index + m[0].length - 1, end = close(src, at), body = src.slice(at + 1, end);
  const A = m[2], params = split(m[4] ?? "");
  // messages
  const mm = /^\s*message =([\s\S]*?)\n\s*\n/m.exec(body); const messages = split(mm[1], "|").map((t) => {
    const x = /^(\w+)(?:\(([\s\S]*?)\))?(?:\s*->\s*([\s\S]+))?$/.exec(t.trim()); return { name: x[1], args: split(x[2] ?? ""), answer: x[3]?.trim() }; });
  let rest = body.slice(mm.index + mm[0].length);
  const lines = rest.split("\n"); const fields = [], setup = [], clauses = []; let given = null;
  for (let i = 0; i < lines.length; i++) { const l = lines[i], t = l.trim(); if (!t || t.startsWith("//")) continue; let x;
    if ((x = /^mut (\w+): (.+?) = (.*)$/.exec(t))) fields.push({ name: x[1], type: x[2], init: x[3] });
    else if ((x = /^temp (\w+): (.+?) = (.*)$/.exec(t))) setup.push(`mut ${x[1]}: ${x[2]} = ${x[3]}`);
    else if (/^let /.test(t)) setup.push(t);
    else if ((x = /^given (\w+)(\((.*)\))? as (\w+)$/.exec(t))) given = { machine: x[1], args: x[3], alias: x[4] };
    else if ((x = /^(\w+)(\(([^)]*)\))?(, (\w+))? => (.*)$/.exec(t))) { let text = x[6]; if (text.endsWith("{")) { const ind = /^\s*/.exec(l)[0]; const b = []; while (lines[++i] !== ind + "}") b.push(lines[i]); text = "{\n" + b.join("\n") + "\n" + ind + "}"; } clauses.push({ name: x[1], args: x[3] ?? "", reply: x[5], text }); }
    else throw Error("actor " + A + ": can't read `" + t + "`"); }
  actors.push({ A, params, messages, fields, setup, clauses, given });
  src = src.slice(0, m.index) + `//@${A}@` + src.slice(end + 1);
}
const names = actors.map((a) => a.A);
// calls: Room(..).Say(..), x.Say(..) where x is known to be a ref
const calls = (s, selfOf) => { for (const { A, params, messages, given } of actors) {
    const vars = new Set([...s.matchAll(new RegExp(`\\b(\\w+): ${A}\\b`, "g")), ...s.matchAll(new RegExp(`\\blet (\\w+) = ${A}\\b(?=\\(|$|\\n)`, "g"))].map((m) => m[1])); if (selfOf === A) vars.add("self");
    for (const { name } of messages) { const re = params.length ? new RegExp(`\\b(${A}\\([^()]*\\)|${[...vars, "NONE_"].join("|")})\\.${name}\\b(\\()?`, "g") : new RegExp(`\\b(${A}${[...vars].map((v) => "|" + v).join("")})\\.${name}\\b(\\()?`, "g");
      s = s.replace(re, (_, r, p) => `${A}_.${name}(${r === A ? A + "Ref" : r}${p ? ", " : ")"}`); }
    for (;;) { const g = new RegExp(`\\} given ${A}\\b(?!_)`).exec(s); if (!g) break; const o = openBack(s, g.index); s = s.slice(0, o) + `${low(A)}_home(fn ` + s.slice(o, g.index + 1) + ")" + s.slice(g.index + g[0].length); }
  } return s; };
src = calls(src); for (const A of names) src = src.replace(new RegExp(`(requires (?:\\{[^}]*)?)\\b${A}\\b`, "g"), `$1${A}_`);
for (const a of actors) { const { A, params, messages, fields, setup, clauses, given } = a; const has = params.length > 0; const Ref = has ? A : A + "Ref";
  const arg = (m) => m.args.map((p) => p.split(":")[0].trim());
  const res = (t) => { const x = /^Result<([\s\S]*)>$/.exec(t); if (!x) return `Result<${t}, Abandoned>`; const [ok, e] = split(x[1]); return `Result<${ok}, ${e} | Abandoned>`; };
  const timed = clauses.some((c) => /self\.After\(/.test(c.text)), stops = clauses.some((c) => /self\.Stop\b/.test(c.text));
  let o = ""; const w = (s) => (o += s + "\n");
  w(`type ${Ref} = | ${Ref}${has ? `(${params.join(", ")})` : ""}`);
  w(`effect ${A}_ =`); for (const m of messages) w(`    | ${m.name}(${[`to_: ${Ref}`, ...m.args].join(", ")}) -> ${m.answer ? res(m.answer) : "()"}`);
  const mail = (m, extra) => { const p = [...m.args, ...extra]; return `${A}${m.name}${p.length ? `(${p.join(", ")})` : ""}`; };
  w(`type ${A}Mail =`); for (const m of messages) w(`    | ${mail(m, m.answer ? [`reply_: Resolver<${m.answer}>`] : [])}`);
  // what the host keeps, and what it asks
  let gm = null; if (given) { const x = new RegExp(`^machine ${given.machine}(\\(([^)]*)\\))? for (\\w+) \\{`, "m").exec(src); const e = close(src, x.index + x[0].length - 1); let text = src.slice(x.index, e + 1); const E = x[3];
    const st = /state =([\s\S]*?)\n\s*\n/.exec(text); let S = st[1].trim(); if (/\|/.test(S)) { w(`type ${given.machine}State = ${S}`); S = given.machine + "State"; }
    const ef = new RegExp(`^effect ${E} =([\\s\\S]*?)\\n\\n`, "m").exec(src)[1];
    w(`effect ${E}_kept =${ef}\n    | Now_ -> ${S}`);
    w(text.replace(x[0], `machine ${given.machine}_kept(${[...split(x[2] ?? ""), `kept_: ${S}?`].join(", ")}) for ${E}_kept {`).replace(st[0], `state = ${S}\n\n`).replace(/initial (.*)/, "initial kept_ ?? $1").replace(/\}$/, "    s_, Now_ => (s_, s_)\n}"));
    gm = { S, ...given }; }
  const kept = [...fields, ...(gm ? [{ name: gm.alias, type: gm.S }] : [])];
  w(`effect ${A}Desk =`); w(`    | Next -> ${A}Letter?`);
  for (const f of kept) { w(`    | Load_${f.name} -> (${f.type})?`); w(`    | Save_${f.name}(value: ${f.type}) -> ()`); }
  for (const m of messages) if (m.answer) w(`    | Answer_${m.name}(id_: Int, value: Result<${m.answer}, Abandoned>) -> ()`); 
  const plain = messages.filter((m) => !m.answer);
  if (timed) w(`    | After(seconds: Int, message: ${A}Timed) -> ()`); if (stops) w(`    | Stop -> ()`);
  w(`type ${A}Letter =`); for (const m of messages) w(`    | L${mail(m, m.answer ? ["id_: Int"] : [])}`);
  if (timed) { w(`type ${A}Timed =`); for (const m of plain) w(`    | T${mail(m, [])}`); }
  const step = (c) => { const m = messages.find((m) => m.name === c.name); let t = calls(c.text, A).replace(/self\.After\((.+?), (\w+)/g, `${A}Desk.After($1, T${A}$2`).replace(/self\.Stop\b/g, `${A}Desk.Stop`);
    const saves = kept.filter((f) => new RegExp(gm && f.name === gm.alias ? `\\b${f.name}\\.` : `\\b${f.name}\\s*(\\[[^=]*)?[-+*]?=(?!=)`).test(t)).map((f) => `${A}Desk.Save_${f.name}(${gm && f.name === gm.alias ? f.name + ".Now_" : f.name})`);
    const args = [...split(c.args), ...(m.answer ? [c.reply ?? "reply_"] : [])]; const run = c.reply || !m.answer ? (t.startsWith("{") ? t.slice(1, -1).trim() : t) : `let answer_: ${m.answer} = (${`fn -> ${m.answer} ${t.startsWith("{") ? t : `{ ${t} }`}`})()`;
    return `${A}${c.name}${args.length ? `(${args.join(", ")})` : ""} => {\n${run}\n${saves.join("\n")}\n${m.answer && !c.reply ? "let _ = reply_(answer_)" : ""}\n}`; };
  // one actor: its fields, then one message after the other
  w(`fn ${low(A)}_run(self: ${Ref}, next: fn() -> ${A}Mail? ) {`);
  if (has) w(`    let ${A}(${params.map((p) => p.split(":")[0]).join(", ")}) = self`);
  for (const f of fields) w(`    mut ${f.name}: ${f.type} = ${A}Desk.Load_${f.name} ?? ${f.init}`);
  for (const s of setup) w("    " + s);
  if (gm) w("    {"); w(`    loop {\n        match next() {\n            None => break\n            Some(mail_) => match mail_ {`); for (const c of clauses) w(step(c)); w(`            }\n        }\n    }`); if (gm) w(`    } given ${gm.machine}_kept(${gm.args ? gm.args + ", " : ""}${A}Desk.Load_${gm.alias}) as ${gm.alias}`);
  w("}");
  // home 1: the host (a Durable Object, a page)
  w(`fn ${low(A)}_awake(self: ${Ref}) {\n    Task.scope(fn(tasks) {\n        ${low(A)}_run(self, fn {\n            match ${A}Desk.Next {\n                None => None\n                Some(letter_) => match letter_ {`);
  for (const m of messages) { const p = arg(m); if (!m.answer) w(`L${A}${m.name}${p.length ? `(${p.join(", ")})` : ""} => Some(${A}${m.name}${p.length ? `(${p.join(", ")})` : ""})`);
    else w(`L${A}${m.name}(${[...p, "id_"].join(", ")}) => {\nlet (answer_, reply_) = tasks.Delegate\nlet _ = tasks.Fork(fn { ${A}Desk.Answer_${m.name}(id_, answer_.Join) })\nSome(${A}${m.name}(${[...p, "reply_"].join(", ")}))\n}`); }
  w(`                }\n            }\n        })\n    })!\n}`);
  // home 2: `given ${A}`
  if (process.env.MEMORY !== "no") {
  const post = readFileSync(new URL("./post.telos", import.meta.url), "utf8"); let t = post.replace(/pub /g, "").replace(/^\/\/.*\n/, "");
  t = t.replace(/Post<K, M>/g, `${A}Post`).replace(/(?<!\w)Post\.Put/g, `${A}Post.Put`).replace(/Box<K, M>/g, `${A}Box`).replace(/\bBox\(/g, `${A}Box(`).replace(/Office<K, M>/g, `${A}Office`).replace(/\bOffice\(/g, `${A}Office(`)
    .replace(/\bK\?/g, Ref + "?").replace(/\bM\?/g, `${A}Mail?`).replace(/\(K, K\)/g, `(${Ref}, ${Ref})`).replace(/: K\b/g, ": " + Ref).replace(/: M\)/g, `: ${A}Mail)`).replace(/List<M>/g, `List<${A}Mail>`).replace(/List<K>/g, `List<${Ref}>`).replace(/fn\(K\)?/g, (x) => x.replace("K", Ref)).replace(/-> M\b/g, `-> ${A}Mail`)
    .replace(/ask<K, M, A>/, `${low(A)}_ask<A>`).replace(/home<K, M, A, R, U>/, `${low(A)}_serve<A, R, U>`).replace(/\bwait\b/g, `${low(A)}_wait`).replace(/: fn\((\w+), fn\(\) -> \w+\?\) -> \(\) requires R/, `: fn($1) -> () requires { ${A}Post, R }`).replace(/run\(name, fn \{.*\}\)/, "run(name)");
  w(t);
  w(`impl ${A}Client for ${A}_ requires ${A}Post {`); for (const m of messages) { const p = arg(m); const to = ["to_", ...p].join(", ");
    w(m.answer ? `${m.name}(${to}) => {\nlet value_ = ${low(A)}_ask(to_, fn(reply_: Resolver<${m.answer}>) { ${A}${m.name}(${[...p, "reply_"].join(", ")}) })!\n${/^Result</.test(m.answer) ? "value_!" : "value_"}\n}` : `${m.name}(${to}) => ${A}Post.Put(to_, ${A}${m.name}${p.length ? `(${p.join(", ")})` : ""})`); } w("}");
  w(`impl ${A}Forgets for ${A}Desk {\nNext => None`); for (const f of kept) w(`Load_${f.name} => None\nSave_${f.name}(_) => ()`); for (const m of messages) if (m.answer) w(`Answer_${m.name}(_, _) => ()`); if (timed) w(`After(_, _) => ()`); if (stops) w("Stop => ()"); w("}");
  w(`fn ${low(A)}_home<A, U>(use: fn() -> A requires { ${A}_, U }) requires U {\n    ${low(A)}_serve(fn(a: ${Ref}, b: ${Ref}) { a == b }, fn(self) { ${low(A)}_run(self, fn { ${low(A)}_wait(fn(give) { ${A}Post.Take(self, give) }) }) given ${A}Forgets }, fn { use() given ${A}Client })\n}`); }
  src = src.replace(`//@${A}@`, () => `//@${A}@`).concat("\n" + o); }
writeFileSync(output, src);
writeFileSync(output.replace(/\.telos$/, '.meta.json'), JSON.stringify(Object.fromEntries(actors.map((a) => [a.A, { entry: low(a.A) + '_awake', asks: a.messages.filter((m) => m.answer).map((m) => m.name), kept: [...a.fields.map((f) => f.name), ...(a.given ? [a.given.alias] : [])], timed: a.messages.filter((m) => !m.answer).map((m) => m.name) }]))));
