import { createServer } from "node:http";
import { existsSync, mkdirSync, readFileSync, writeFileSync, appendFileSync } from "node:fs";
import { extname, join } from "node:path";
import { gzipSync } from "node:zlib";
import { headersFor, parseHeaders } from "../repl/headers.ts";
import { openChrome } from "../test/support/chrome.ts";
import { ui } from "../site/tour/ui.ts";
const dist = "dist"; mkdirSync("shots", { recursive: true });
const log = (s: string) => { console.log(s); appendFileSync("shots/log.txt", s + "\n"); };
const rules = parseHeaders(readFileSync(join(dist, "_headers"), "utf8"));
const T: any = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml", ".wasm": "application/wasm", ".woff2": "font/woff2" };
const server = createServer((q, r) => { const { pathname } = new URL(q.url!, "http://x"); const f = join(dist, pathname.endsWith("/") ? pathname + "index.html" : pathname);
  if (!existsSync(f)) { log("404 " + pathname); return void r.writeHead(404).end(); }
  r.writeHead(200, { ...headersFor(rules, pathname), "content-type": T[extname(f)] ?? "application/octet-stream" }).end(readFileSync(f)); });
await new Promise<void>((d) => server.listen(4555, "127.0.0.1", d));
for (const f of ["tour/main.js", "tour/style.css", "tour/live/frame.js", "tour/live/worker.js", "tour/live/style.css", "repl/worker.js"]) { const b = readFileSync(join(dist, f)); log(`size ${f} ${b.length} gz ${gzipSync(b, { level: 9 }).length}`); }
const c = await openChrome();
await c.send("Log.enable");
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const size = (w: number, h: number, mobile: boolean) => c.send("Emulation.setDeviceMetricsOverride", { width: w, height: h, deviceScaleFactor: 1.5, mobile });
const scheme = (v: string) => c.send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: v }] });
const shot = async (name: string) => { const { data } = await c.send<any>("Page.captureScreenshot", { format: "png" }); writeFileSync(`shots/${name}.png`, Buffer.from(data, "base64")); };
const status = async (s: string) => { const t = performance.now(); while (await c.page(`document.querySelector(".status")?.textContent`) !== s) { if (performance.now() - t > 20000) throw new Error("no " + s + ": " + await c.page("document.body.innerText")); await sleep(20); } return Math.round(performance.now() - t); };
const click = async (text: string) => { await c.page(`[...document.querySelector("iframe").contentDocument.querySelectorAll("button")].find(b => b.textContent === ${JSON.stringify(text)}).click()`); await sleep(120); };
const write = async (source: string) => { await c.page(`document.querySelector(".editor").shadowRoot.querySelector(".cm-content").focus()`); const all = { key: "a", code: "KeyA", windowsVirtualKeyCode: 65, modifiers: 2 }; await c.send("Input.dispatchKeyEvent", { type: "keyDown", ...all }); await c.send("Input.dispatchKeyEvent", { type: "keyUp", ...all }); await c.send("Input.insertText", { text: source }); };
const violations = `window.__v = []; document.addEventListener("securitypolicyviolation", (e) => __v.push(e.violatedDirective + " " + e.blockedURI));`;
await c.send("Page.addScriptToEvaluateOnNewDocument", { source: violations });
const check = async (name: string) => log(name + " " + await c.page(`JSON.stringify({ csp: [...__v, ...(document.querySelector("iframe")?.contentWindow.__v ?? [])], wide: document.documentElement.scrollWidth - innerWidth, frame: [document.querySelector("iframe")?.offsetWidth, document.querySelector("iframe")?.offsetHeight], inner: document.querySelector("iframe")?.contentDocument.documentElement.scrollWidth })`));
const use: any = { ui: async () => { await click("Add a loaf"); await click("Add a loaf"); }, messages: async () => { await click("One more"); }, forms: async () => { await c.page(`document.querySelector("iframe").contentDocument.querySelector("button").click()`); await sleep(100); }, components: async () => { await click("Serve Bo"); await click("Serve Bo"); await click("Cy is full"); await click("Turn the table"); }, waiting: async () => { await c.page(`document.querySelector("iframe").contentDocument.querySelector("input").focus()`); for (const l of "pe") await c.type(l); await sleep(300); } };
for (const [name, w, h, mobile, dark] of [["desktop", 1280, 1000, false, false], ["phone", 390, 844, true, false], ["desktop-dark", 1280, 1000, false, true], ["phone-dark", 390, 844, true, true]] as const) {
  await size(w, h, mobile); await scheme(dark ? "dark" : "light");
  for (const { slug } of ui) {
    await c.goto(`http://127.0.0.1:4555/tour/${slug}/`);
    const ms = await status("Live"); await use[slug]();
    log(`${name} ${slug} live after ${ms} ms`);
    await check(`${name} ${slug}`);
    await shot(`${name}-${slug}`);
    if (mobile) { await c.page(`document.querySelector(".live").scrollIntoView()`); await sleep(100); await shot(`${name}-${slug}-view`); }
  }
}
await size(1280, 1000, false); await scheme("light");
await c.goto("http://127.0.0.1:4555/tour/ui/"); await status("Live"); await click("Add a loaf");
const src = ui[0]!.source;
for (let i = 0; i < 4; i++) { const t = performance.now(); await write(src.replace("Bread", "Rolls" + i)); while (!(await c.page<string>(`document.querySelector("iframe").contentDocument.body.textContent`)).includes("Rolls" + i)) await sleep(10); log(`edit to drawn ${Math.round(performance.now() - t)} ms`); }
await click("Add a loaf");
await write(src.replace("loaves + 1", "loave + 1")); await sleep(300); await shot("error-typing"); await status("Error"); await sleep(150); await shot("error-desktop"); await check("error");
await c.page(`[...document.querySelectorAll("button")].find(b => b.textContent === "Stop").click()`); await status("Stopped"); await sleep(150); await shot("stopped-desktop");
await write("fn main() {\n    3\n}"); await status("Finished"); await sleep(100); await shot("value-desktop");
await size(390, 844, true); await write(src.replace("loaves + 1", "loave + 1")); await status("Error"); await c.page(`document.querySelector(".live").scrollIntoView()`); await sleep(150); await shot("error-phone");
log("problems " + JSON.stringify(c.problems));
await c.goto("http://127.0.0.1:4555/tour/values/"); await sleep(1500); log("values asks for " + JSON.stringify(c.requests.map((u) => new URL(u).pathname)));
await size(1280, 1000, false); await c.goto("http://127.0.0.1:4555/tour/machines/"); await sleep(2500); await shot("desktop-machines");
await c.goto("http://127.0.0.1:4555/"); await sleep(2500); await shot("desktop-home"); log("problems " + JSON.stringify(c.problems));
await c.close(); server.close();
