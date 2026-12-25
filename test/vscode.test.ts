// The VS Code extension (editors/vscode) with a stand-in for VS Code: when the box for answers is there, and what is
// said when the debugger can't start.

import { assert, describe, it } from "@effect/vitest";
import { readFileSync } from "node:fs";
import manifest from "../editors/vscode/package.json" with { type: "json" };

type Listener = (...values: unknown[]) => unknown;

/** The extension as VS Code sees it: what it registers, and what it shows. */
function started() {
  const shown: string[] = [];
  const answers: string[] = [];
  const stackItem = new Set<Listener>();
  const box = { value: "", title: "", validationMessage: "", accept: async () => {} };
  const registered: Record<string, Record<string, Listener>> = {};
  const triggers: unknown[] = [];
  const session = {
    customRequest: async (command: string, { answer }: { answer: string }) => {
      if (answer === "x") throw new Error("Expected Int");
      answers.push(`${command} ${answer}`);
    },
  };
  const vscode = {
    DebugConfigurationProviderTriggerKind: { Initial: 1, Dynamic: 2 },
    commands: { registerCommand: () => ({}), executeCommand: () => {} },
    workspace: { getConfiguration: () => ({ get: () => "telos" }) },
    window: {
      activeTextEditor: { document: { languageId: "telos" } },
      showErrorMessage: async (message: string) => void shown.push(message),
      createInputBox: () =>
        Object.assign(box, {
          show: () => shown.push(`box: ${box.title}`),
          dispose: () => shown.push("no box"),
          onDidChangeValue: () => {},
          onDidAccept: (accept: () => Promise<void>) => (box.accept = accept),
        }),
    },
    debug: {
      registerDebugConfigurationProvider: (
        _: string,
        it: Record<string, Listener>,
        trigger: unknown = 1,
      ) => {
        triggers.push(trigger);
        registered.configurations = it;
      },
      registerDebugAdapterDescriptorFactory: () => ({}),
      registerDebugAdapterTrackerFactory: (_: string, it: Record<string, Listener>) =>
        (registered.trackers = it),
      onDidChangeActiveStackItem: (listener: Listener) => {
        stackItem.add(listener);
        return { dispose: () => stackItem.delete(listener) };
      },
    },
  };
  const source = readFileSync(new URL("../editors/vscode/extension.js", import.meta.url), "utf8");
  const extension = { activate: (_: { subscriptions: unknown[] }) => {} };
  // It asks for "vscode", which is there only inside VS Code.
  new Function("require", "exports", source)(
    (name: string) => (name === "vscode" ? vscode : process.getBuiltinModule(name)),
    extension,
  );
  extension.activate({ subscriptions: [] });
  const tracker: Record<string, Listener> = Object(
    registered.trackers?.createDebugAdapterTracker?.(session),
  );
  return {
    shown,
    answers,
    box,
    triggers,
    provided: () => registered.configurations?.provideDebugConfigurations?.(),
    resolve: (config: object) =>
      registered.configurations?.resolveDebugConfiguration?.(undefined, config),
    says: (event: string, body = {}) => tracker.onDidSendMessage?.({ type: "event", event, body }),
    fails: (error: Error) => tracker.onError?.(error),
    exits: () => tracker.onExit?.(1),
    arrives: () => [...stackItem].forEach((listener) => listener({ session, frameId: 1 })),
  };
}

describe("the VS Code extension", () => {
  it("asks once the editor is where the run stands, and until the answer fits", async () => {
    const code = started();
    code.says("stopped");
    code.says("telosAsks", { question: 'Prices.Of("desk")' });
    assert.deepStrictEqual(code.shown, []);
    code.arrives();
    code.arrives();
    assert.deepStrictEqual(code.shown, ['box: Prices.Of("desk")']);
    code.box.value = "x";
    await code.box.accept();
    assert.strictEqual(code.box.validationMessage, "Expected Int");
    code.box.value = "80";
    await code.box.accept();
    assert.deepStrictEqual(code.answers, ["telosAnswer 80"]);
    assert.deepStrictEqual(code.shown.slice(1), ["no box"]);
  });

  it("takes the box away when the run goes elsewhere", () => {
    const code = started();
    code.says("telosAsks", { question: "Now" });
    code.says("stopped");
    code.arrives();
    assert.deepStrictEqual(code.shown, ["no box"]);
  });

  it("debugs the file in front of you without a launch.json, or only runs it", () => {
    const here = {
      type: "telos",
      request: "launch",
      name: "This Telos file",
      program: "${file}",
      askInEvent: true,
    };
    assert.deepStrictEqual(started().resolve({}), here);
    assert.deepStrictEqual(started().resolve({ noDebug: true }), { noDebug: true, ...here });
  });

  it("offers that file once in a new launch.json, and in the list of what to debug", () => {
    const code = started();
    // VS Code puts what an Initial provider gives after the manifest's, and lists what a Dynamic one gives.
    assert.deepStrictEqual(code.triggers, [2]);
    assert.include(manifest.activationEvents, "onDebugDynamicConfigurations:telos");
    assert.deepStrictEqual(
      code.provided(),
      manifest.contributes.debuggers[0]?.initialConfigurations,
    );
  });

  it("says so when telos isn't there or is too old", () => {
    const code = started();
    code.fails(new Error("spawn telos ENOENT"));
    code.exits();
    assert.match(code.shown[0] ?? "", /^telos isn't there/);
    assert.match(code.shown[1] ?? "", /^telos doesn't know how to debug/);
    const other = started();
    other.says("initialized");
    other.exits();
    assert.deepStrictEqual(other.shown, []);
  });
});
