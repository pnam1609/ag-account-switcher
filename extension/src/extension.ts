import * as vscode from 'vscode';
import { registerCommands } from './commands/registerCommands';
import { ConfigStore } from './controllers/configStore';
import { SwitcherController } from './controllers/switcherController';
import { CoreClient } from './core/coreClient';
import { ActivityService } from './services/activityService';
import { initPricingCatalog } from './services/litellmPricing';
import { ActivityExplorerPanel } from './ui/activityExplorerPanel';
import { SidebarProvider } from './ui/sidebarProvider';
import { SwitcherStatusBar } from './ui/statusBar';
import { appendSafeLog, attachOutputChannel } from './utils/logger';

export function activate(context: vscode.ExtensionContext): void {
  const output = vscode.window.createOutputChannel('AG Account Switcher');
  const loggerAttachment = attachOutputChannel(output);

  const core = new CoreClient(context);
  const config = new ConfigStore(context);
  const statusBar = new SwitcherStatusBar();
  const activityService = new ActivityService(core, context.globalStorageUri);
  activityService.updateUserPricing(config.getModelPricing());

  let controller!: SwitcherController;

  const sidebar = new SidebarProvider(
    context.extensionUri,
    {
      onReady: async () => {
        controller.pushSnapshots(true);
      },
      onRefresh: async () => {
        await controller.refreshState(true);
        void controller.refreshActivity(undefined, true);
      },
      onCaptureCurrent: async () => {
        await vscode.commands.executeCommand('antigravitySwitcher.captureCurrent');
      },
      onAddAccount: async () => {
        await vscode.commands.executeCommand('antigravitySwitcher.addAccountOAuth');
      },
      onAddAccountByToken: async () => {
        await vscode.commands.executeCommand('antigravitySwitcher.addAccountByToken');
      },
      onImportBackup: async () => {
        await vscode.commands.executeCommand('antigravitySwitcher.importBackup');
      },
      onSwitchAccount: async (accountId) => {
        const account = controller.findAccount(accountId);
        if (account) await controller.runSwitch(account, false);
      },
      onReauthAccount: async (accountId) => {
        await controller.verifyOrReauthAccount(accountId);
      },
      onSetAccountLabel: async (accountId) => {
        await vscode.commands.executeCommand('antigravitySwitcher.setAccountLabel', { accountId });
      },
      onAddAccountChannel: async (accountId) => {
        await vscode.commands.executeCommand('antigravitySwitcher.addAccountChannel', { accountId });
      },
      onCopyAccountToken: async (accountId) => {
        await vscode.commands.executeCommand('antigravitySwitcher.copyAccountToken', { accountId });
      },
      onRemoveAccount: async (accountId) => {
        await vscode.commands.executeCommand('antigravitySwitcher.removeAccount', { accountId });
      },
      onUpdateAutoSwitch: async (patch) => {
        await controller.updateAutoSwitch(patch);
      },
      onSetActivityRange: async (range) => {
        await controller.refreshActivity(range, false);
      },
      onOpenActivityExplorer: async () => {
        controller.openActivityExplorer();
      },
      onSetPollInterval: async (ms) => {
        await controller.setPollInterval(ms);
      },
    },
    (line) => appendSafeLog(output, line),
  );

  const explorer = new ActivityExplorerPanel(
    context.extensionUri,
    {
      onReady: async () => {
        controller.pushSnapshots(true);
      },
      onRefresh: async () => {
        await controller.refreshActivity(undefined, true);
      },
      onSetActivityRange: async (range) => {
        await controller.refreshActivity(range, false);
      },
      onExportActivity: async (format) => {
        await controller.exportActivity(format);
      },
    },
    (line) => appendSafeLog(output, line),
  );

  controller = new SwitcherController(
    core,
    config,
    statusBar,
    activityService,
    sidebar,
    explorer,
    output,
  );

  const webviewRegistration = vscode.window.registerWebviewViewProvider(
    SidebarProvider.viewType,
    sidebar,
    { webviewOptions: { retainContextWhenHidden: false } },
  );

  const extensionVersion =
    typeof (context.extension.packageJSON as { version?: unknown } | undefined)?.version === 'string'
      ? ((context.extension.packageJSON as { version: string }).version)
      : 'unknown';

  const windowFocusSub =
    typeof vscode.window.onDidChangeWindowState === 'function'
      ? vscode.window.onDidChangeWindowState((e) => controller.handleWindowStateChange(e))
      : { dispose: () => undefined };

  context.subscriptions.push(
    loggerAttachment,
    output,
    statusBar,
    sidebar,
    explorer,
    controller,
    webviewRegistration,
    windowFocusSub,
    vscode.workspace.onDidChangeConfiguration((e) => controller.handleConfigurationChange(e)),
    ...registerCommands(controller, context.extension.id, extensionVersion),
  );

  void initPricingCatalog(context.globalStorageUri).catch(() => undefined);
  void controller.initializeRuntime();
}

export function deactivate(): void {
  // All disposables and timers are owned by context.subscriptions
}
