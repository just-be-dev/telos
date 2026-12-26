// A page in headless Chrome, driven with real input over the DevTools protocol. No browser package is needed.

import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { once } from "node:events";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

/** The browser on this machine, if there is one. $CHROME names another. GitHub's x64 Linux machines have one. */
export const CHROME = [
  process.env["CHROME"],
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/usr/bin/google-chrome",
  "/usr/bin/chromium",
].find((path) => path !== undefined && existsSync(path));

/** A DevTools message, as JSON.parse gives it (untyped: each caller states its shape). */
type Message = ReturnType<typeof JSON.parse>;

export interface Chrome {
  /** Any command of the protocol. */
  send<A = unknown>(method: string, params?: object): Promise<A>;
  goto(url: string): Promise<void>;
  /** Evaluates `expression` in the page and gives its value. */
  page<A>(expression: string): Promise<A>;
  /** Waits until `expression` is truthy, since a render follows an event later. */
  until(expression: string, what: string): Promise<void>;
  click(selector: string): Promise<void>;
  key(name: string, code: string, keyCode: number, text?: string): Promise<void>;
  /** Types into the focused element one character at a time, as a person would. */
  type(text: string): Promise<void>;
  /** Exceptions and logged errors so far. */
  readonly problems: ReadonlyArray<string>;
  /** What the page in it has asked for. */
  readonly requests: ReadonlyArray<string>;
  close(): Promise<void>;
}

export const openChrome = async (width = 900, height = 1000): Promise<Chrome> => {
  if (CHROME === undefined) throw new Error("There is no Chrome: set CHROME");
  const profile = mkdtempSync(join(tmpdir(), "telos-chrome-"));
  const browser = spawn(
    CHROME,
    [
      "--headless=new",
      "--remote-debugging-port=0",
      `--user-data-dir=${profile}`,
      "--no-first-run",
      "--no-default-browser-check",
      "--disable-background-networking",
      "--disable-component-update",
      "--disable-dev-shm-usage",
      "--disable-extensions",
      "--disable-gpu",
      // Ubuntu lets no downloaded Chromium set up its sandbox; Playwright leaves it out too.
      ...(process.platform === "linux" ? ["--no-sandbox"] : []),
      "about:blank",
    ],
    { stdio: ["ignore", "ignore", "pipe"] },
  );
  let said = "";
  browser.stderr.on("data", (text) => (said += String(text)));
  const portFile = join(profile, "DevToolsActivePort");
  // The first start on a busy machine takes its time.
  for (let i = 0; !existsSync(portFile); i++) {
    if (i === 450 || browser.exitCode !== null) {
      browser.kill();
      throw new Error(`${CHROME} doesn't start: ${said}`);
    }
    await sleep(100);
  }
  const [port] = readFileSync(portFile, "utf8").split("\n");
  const opened = await fetch(`http://127.0.0.1:${port}/json/new?about:blank`, { method: "PUT" });
  const target: { webSocketDebuggerUrl: string } = await opened.json();
  const socket = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    socket.onopen = resolve;
    socket.onerror = reject;
  });

  let nextId = 1;
  const pending = new Map<number, (data: Message) => void>();
  const problems: Array<string> = [];
  const requests: Array<string> = [];
  /** The documents that have loaded, by the id of what loaded them. */
  const loaded = new Set<string>();
  socket.onmessage = (message) => {
    const data: Message = JSON.parse(String(message.data));
    if (typeof data.id === "number") {
      pending.get(data.id)?.(data);
      pending.delete(data.id);
    } else if (data.method === "Runtime.exceptionThrown") {
      const { text, exception } = data.params?.exceptionDetails ?? {};
      problems.push(`exception: ${exception?.description ?? text}`);
    } else if (data.method === "Runtime.consoleAPICalled" && data.params?.type === "error") {
      const args: Array<{ value?: unknown }> = data.params.args ?? [];
      problems.push(`console.error: ${JSON.stringify(args.map((a) => a.value))}`);
    } else if (data.method === "Network.requestWillBeSent") {
      requests.push(data.params?.request?.url);
    } else if (data.method === "Page.frameNavigated") {
      // Until now the last page could still ask for something.
      requests.length = 0;
    } else if (data.method === "Page.lifecycleEvent" && data.params?.name === "load") {
      loaded.add(data.params.loaderId);
    }
  };
  const send = <A = unknown>(method: string, params: object = {}): Promise<A> =>
    new Promise((resolve, reject) => {
      const id = nextId++;
      pending.set(id, (data: Message) => {
        if (data.error === undefined) resolve(data.result);
        else reject(new Error(String(data.error.message)));
      });
      socket.send(JSON.stringify({ id, method, params }));
    });
  for (const domain of ["Runtime", "Page", "Network"]) await send(`${domain}.enable`);
  await send("Page.setLifecycleEventsEnabled", { enabled: true });
  const size = { width, height, deviceScaleFactor: 1, mobile: false };
  await send("Emulation.setDeviceMetricsOverride", size);

  const page = async <A>(expression: string): Promise<A> => {
    const r = await send<{ result: { value: A }; exceptionDetails?: { text: string } }>(
      "Runtime.evaluate",
      { expression, returnByValue: true, awaitPromise: true },
    );
    if (r.exceptionDetails !== undefined)
      throw new Error(`${expression}: ${r.exceptionDetails.text}`);
    return r.result.value;
  };
  return {
    send,
    page,
    problems,
    requests,
    goto: async (url) => {
      const { loaderId } = await send<{ loaderId: string }>("Page.navigate", { url });
      while (!loaded.has(loaderId)) await sleep(10);
    },
    until: async (expression, what) => {
      for (let i = 0; i < 100; i++) {
        if (await page<boolean>(`!!(${expression})`)) return;
        await sleep(30);
      }
      throw new Error(`timed out waiting for ${what}: ${expression}`);
    },
    click: async (selector) => {
      const box = await page<{ x: number; y: number } | null>(`(() => {
        const el = document.querySelector(${JSON.stringify(selector)});
        if (!el) return null;
        el.scrollIntoViewIfNeeded();
        const r = el.getBoundingClientRect();
        return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
      })()`);
      if (box === null) throw new Error(`nothing matches ${selector}`);
      for (const type of ["mousePressed", "mouseReleased"])
        await send("Input.dispatchMouseEvent", { type, ...box, button: "left", clickCount: 1 });
    },
    key: async (key, code, windowsVirtualKeyCode, text) => {
      const pressed = { key, code, windowsVirtualKeyCode };
      await send("Input.dispatchKeyEvent", {
        type: "keyDown",
        ...pressed,
        ...(text === undefined ? {} : { text }),
      });
      await send("Input.dispatchKeyEvent", { type: "keyUp", ...pressed });
    },
    type: async (text) => {
      for (const character of text) await send("Input.insertText", { text: character });
    },
    close: async () => {
      socket.close();
      const ended = once(browser, "exit");
      browser.kill();
      await ended;
      rmSync(profile, { recursive: true, force: true, maxRetries: 5 });
    },
  };
};
