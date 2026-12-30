import * as vscode from 'vscode';

export function activate(context: vscode.ExtensionContext): void {
  const output = vscode.window.createOutputChannel('Antigravity Switcher');
  context.subscriptions.push(output);
}

export function deactivate(): void {
  // Disposables registered in context.subscriptions are cleaned up automatically by VS Code.
}
