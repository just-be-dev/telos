// Telos in VS Code: `telos debug --dap` does the debugging (docs/debugging.md). This starts it, and asks you what the
// run asks its host.
const path = require("node:path");
const vscode = require("vscode");

/** What to debug when there's no launch.json: the file in front of you. */
const thisFile = () => ({ type: "telos", request: "launch", name: "This Telos file", program: "${file}" });

const configurations = {
  provideDebugConfigurations: () => [thisFile()],

  resolveDebugConfiguration(_folder, config) {
    if (!config.type && !config.request && !config.name) {
      if (vscode.window.activeTextEditor?.document.languageId !== "telos") return undefined;
      config = { ...config, ...thisFile() };
    }
    if (!config.program && !config.replay) config.program = "${file}";
    return { ...config, askInEvent: true };
  },
};

const adapters = {
  createDebugAdapterDescriptor({ configuration, workspaceFolder }) {
    // Paths in a launch configuration and in a recording start from here.
    const open = workspaceFolder ?? vscode.workspace.workspaceFolders?.[0];
    const folder = open?.uri.fsPath ?? path.dirname(configuration.program ?? configuration.replay);
    const command = vscode.workspace.getConfiguration("telos").get("command") || "telos";
    return new vscode.DebugAdapterExecutable(command, ["debug", "--dap"], { cwd: folder });
  },
};

/** VS Code says nothing when the command isn't there or doesn't talk back, so this does. */
const complain = async (what) => {
  const command = vscode.workspace.getConfiguration("telos").get("command");
  const settings = "Open Settings";
  const picked = await vscode.window.showErrorMessage(`${command} ${what}, or change the setting telos.command.`, settings);
  if (picked === settings) vscode.commands.executeCommand("workbench.action.openSettings", "telos.command");
};

/** A box for the answer to what a run asks. It goes away once the run stands somewhere else. */
class Question {
  constructor(session) {
    this.session = session;
  }

  ask(question) {
    this.close();
    const box = vscode.window.createInputBox();
    this.box = box;
    box.title = question;
    box.prompt = "What does the host answer? A Telos value, such as 80 or \"desk\"";
    box.ignoreFocusOut = true;
    box.onDidChangeValue(() => (box.validationMessage = undefined));
    box.onDidAccept(async () => {
      try {
        await this.session.customRequest("telosAnswer", { answer: box.value });
        if (this.box === box) this.close();
      } catch (refused) {
        box.validationMessage = refused.message;
      }
    });
    // VS Code moves to the program once it knows where the run stands. A box from before that loses the keyboard, and
    // the answer would go into the program.
    this.arriving = vscode.debug.onDidChangeActiveStackItem((item) => {
      if (item?.session !== this.session || item.frameId === undefined) return;
      this.arriving.dispose();
      box.show();
    });
  }

  close() {
    this.arriving?.dispose();
    this.box?.dispose();
    this.box = undefined;
  }
}

const trackers = {
  createDebugAdapterTracker(session) {
    const question = new Question(session);
    let answered = false;
    return {
      onDidSendMessage(message) {
        answered = true;
        if (message.type !== "event") return;
        if (message.event === "telosAsks") question.ask(message.body.question);
        else if (["stopped", "continued", "terminated"].includes(message.event)) question.close();
      },
      onError: (error) => {
        if (error.code === "ENOENT" || /ENOENT/.test(error.message)) complain("isn't there, and it's what debugs a Telos program. Put it on your PATH");
      },
      onExit() {
        question.close();
        if (!answered) complain("doesn't know how to debug from an editor yet. Get a newer one");
      },
    };
  },
};

const debug = (configuration) => vscode.debug.startDebugging(undefined, { ...thisFile(), ...configuration });

exports.activate = (context) =>
  context.subscriptions.push(
    // For the list of what to debug. A new launch.json starts with the initialConfigurations of package.json.
    vscode.debug.registerDebugConfigurationProvider("telos", configurations, vscode.DebugConfigurationProviderTriggerKind.Dynamic),
    vscode.debug.registerDebugAdapterDescriptorFactory("telos", adapters),
    vscode.debug.registerDebugAdapterTrackerFactory("telos", trackers),
    vscode.commands.registerCommand("telos.debugFile", (uri) => debug(uri ? { program: uri.fsPath } : {})),
    vscode.commands.registerCommand("telos.debugRecording", (uri) => {
      const file = uri ?? vscode.window.activeTextEditor?.document.uri;
      return debug({ name: path.basename(file.fsPath), program: undefined, replay: file.fsPath });
    }),
  );
