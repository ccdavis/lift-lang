import * as vscode from "vscode";
import {
  LanguageClient,
  LanguageClientOptions,
  ServerOptions,
  TransportKind,
} from "vscode-languageclient/node";

let client: LanguageClient | undefined;

export function activate(context: vscode.ExtensionContext): void {
  const config = vscode.workspace.getConfiguration("lift");
  const serverPath = config.get<string>("server.path", "lift-lsp");

  // lift-lsp speaks LSP over stdio.
  const serverOptions: ServerOptions = {
    run: { command: serverPath, transport: TransportKind.stdio },
    debug: { command: serverPath, transport: TransportKind.stdio },
  };

  const clientOptions: LanguageClientOptions = {
    documentSelector: [{ scheme: "file", language: "lift" }],
    synchronize: {
      fileEvents: vscode.workspace.createFileSystemWatcher("**/*.lt"),
    },
  };

  client = new LanguageClient(
    "lift",
    "Lift Language Server",
    serverOptions,
    clientOptions,
  );

  // Surfaces a clear message if the server binary can't be launched.
  client.start().catch((err) => {
    vscode.window.showErrorMessage(
      `Failed to start lift-lsp ("${serverPath}"). Build it with ` +
        `\`cargo build --features lsp --bin lift-lsp\` and set "lift.server.path". ` +
        `Details: ${err}`,
    );
  });

  context.subscriptions.push({
    dispose: () => {
      void client?.stop();
    },
  });
}

export function deactivate(): Thenable<void> | undefined {
  return client?.stop();
}
