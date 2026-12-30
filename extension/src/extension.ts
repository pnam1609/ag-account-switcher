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
  attachOutputChannel(output);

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
      onSwitchAccount: async (accountId) => {
        const account = controller.findAccount(accountId);
        if (account) await controller.runSwitch(account, 'all', false);
      },
      onReauthAccount: async (accountId) => {
        await controller.runInteractiveOAuth('standard', accountId);
      },
      onAttachToken: async (accountId) => {
        await vscode.commands.executeCommand('antigravitySwitcher.addAccountByToken', { accountId });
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
      onForceDeferredSwitch: async () => {
        await controller.forceDeferredSwitch();
      },
      onCancelDeferredSwitch: async () => {
        controller.cancelDeferredSwitch();
      },
      onToggleCleanRestart: async () => {
        await controller.toggleCleanRestart();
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

  const explorer = new ActivityExplorerPanel(context.extensionUri, {
    onReady: async () => {
      controller.pushSnapshots(true);
    },
    onRefresh: async () => {
      await controller.refreshActivity(undefined, true);
    },
    onSetActivityRange: async (range) => {
      await controller.refreshActivity(range, false);
    },
  });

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

  context.subscriptions.push(
    output,
    statusBar,
    sidebar,
    explorer,
    controller,
    webviewRegistration,
    vscode.workspace.onDidChangeConfiguration((e) => controller.handleConfigurationChange(e)),
    ...registerCommands(controller, context.extension.id),
  );

  void initPricingCatalog().catch(() => undefined);
  void controller.initializeRuntime();
}

export function deactivate(): void {
  // All disposables and timers are owned by context.subscriptions
}
