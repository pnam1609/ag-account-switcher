import * as os from 'node:os';
import * as path from 'node:path';
import * as vscode from 'vscode';
import { CoreError } from '../core/coreClient';
import { hasActiveTokenButNotInVault } from '../core/externalSyncWatcher';
import type { SwitcherController } from '../controllers/switcherController';
import type { AccountView } from '../core/types';
import { formatTierBadge } from '../shared/helpers';
import { showAccountQuickPick } from '../ui/quickPick';
import { resolveAccountIdFromCommandArg } from '../ui/sidebarProvider';

export function registerCommands(
  ctrl: SwitcherController,
  extensionId?: string,
): vscode.Disposable[] {
  const resolveAccount = (arg: unknown) => ctrl.findAccount(resolveAccountIdFromCommandArg(arg));
  const runVaultMutation = <T>(fn: () => Promise<T>): Promise<T> =>
    typeof ctrl.runVaultMutation === 'function' ? ctrl.runVaultMutation(fn) : fn();

  const resolveOrPickAccount = async (
    arg: unknown,
    placeHolder: string,
  ): Promise<AccountView | undefined> => {
    const explicitId = resolveAccountIdFromCommandArg(arg);
    if (explicitId) {
      const direct = ctrl.findAccount(explicitId);
      if (direct) return direct;
      if (!ctrl.getLastList()) {
        await ctrl.refreshState(false);
        return ctrl.findAccount(explicitId);
      }
      return undefined;
    }
    const state = ctrl.getLastList() ?? (await ctrl.refreshState(false));
    if (!state || state.accounts.length === 0) {
      void vscode.window.showInformationMessage('No saved accounts available.');
      return undefined;
    }
    const items = state.accounts.map((account) => {
      const tier = formatTierBadge(account.quota?.subscription_tier)?.label || 'Free';
      const status = ctrl.isAccountActive(account) ? 'Active' : 'Standby';
      return {
        label: account.email,
        description: `${tier} · ${status}`,
        account,
      };
    });
    const picked = await vscode.window.showQuickPick(items, { placeHolder });
    return picked?.account;
  };

  return [
    vscode.commands.registerCommand('antigravitySwitcher.openQuickPick', async () => {
      const state = ctrl.getLastList() ?? (await ctrl.refreshState(false));
      const choice = await showAccountQuickPick(state, ctrl.config.getQuotaAlertThreshold());
      if (!choice) return;
      if (choice.action === 'switch') await ctrl.runSwitch(choice.account, 'all', false);
      else if (choice.action === 'reauth') await ctrl.verifyOrReauthAccount(choice.account.id);
      else if (choice.action === 'copyToken') await vscode.commands.executeCommand('antigravitySwitcher.copyAccountToken', choice.account.id);
      else if (choice.action === 'remove') await vscode.commands.executeCommand('antigravitySwitcher.removeAccount', choice.account.id);
      else if (choice.action === 'addOAuth') await vscode.commands.executeCommand('antigravitySwitcher.addAccountOAuth');
      else if (choice.action === 'addByToken') await vscode.commands.executeCommand('antigravitySwitcher.addAccountByToken');
      else if (choice.action === 'capture') await vscode.commands.executeCommand('antigravitySwitcher.captureCurrent');
      else if (choice.action === 'refresh') await vscode.commands.executeCommand('antigravitySwitcher.refreshAll');
      else if (choice.action === 'openSettings') await vscode.commands.executeCommand('antigravitySwitcher.openSettings');
    }),

    vscode.commands.registerCommand('antigravitySwitcher.switchAccount', async (arg?: unknown) => {
      const account = resolveAccount(arg);
      if (account) {
        await ctrl.runSwitch(account, 'all', false);
        return;
      }
      await vscode.commands.executeCommand('antigravitySwitcher.openQuickPick');
    }),

    vscode.commands.registerCommand('antigravitySwitcher.switchAccountTarget', async (arg?: unknown) => {
      const account = resolveAccount(arg);
      if (!account) return;
      const target = await vscode.window.showQuickPick(
        [
          { label: 'All Clients (Sync All)', target: 'all' as const },
          { label: 'Antigravity IDE / VS Code Hub only', target: 'ide' as const },
          { label: 'Antigravity Desktop App only', target: 'classic' as const },
          { label: 'agy CLI only', target: 'agy' as const },
        ],
        { placeHolder: `Choose target client for ${account.email}` },
      );
      if (target) {
        await ctrl.runSwitch(account, target.target, false);
      }
    }),

    vscode.commands.registerCommand('antigravitySwitcher.addAccountOAuth', async () => {
      await ctrl.runInteractiveOAuth('standard');
    }),

    vscode.commands.registerCommand('antigravitySwitcher.addAccountByToken', async (arg?: unknown) => {
      const account = resolveAccount(arg);
      const rawToken = await vscode.window.showInputBox({
        title: account ? `Attach Token to ${account.email}` : 'Add Antigravity Account by Token',
        prompt:
          'Paste a Google refresh_token (1//...) or JSON credential (oauth_creds.json / antigravity-oauth-token). Channel is auto-detected.',
        placeHolder: '1//0g... or {"refresh_token": "1//0g..."}',
        password: true,
        ignoreFocusOut: true,
        validateInput: (val) => {
          const trimmed = val.trim();
          if (!trimmed) return 'Token cannot be empty';
          if (trimmed.startsWith('ya29.')) {
            return 'Short-lived access_token (ya29...) is not supported; paste a refresh_token (1//...) or JSON with refresh_token.';
          }
          return undefined;
        },
      });
      if (!rawToken?.trim()) return;

      const submitToken = async (email?: string) =>
        vscode.window.withProgress(
          {
            location: vscode.ProgressLocation.Notification,
            title: 'Verifying token & loading account info…',
            cancellable: false,
          },
          () =>
            runVaultMutation(() =>
              ctrl.core.addAccountByToken(rawToken.trim(), {
                channel: 'auto',
                accountId: account?.id,
                email,
              }),
            ),
        );

      try {
        let res;
        try {
          res = await submitToken();
        } catch (err) {
          if (err instanceof CoreError && err.code === 'EMAIL_REQUIRED') {
            const email = await vscode.window.showInputBox({
              title: 'Account Email Required',
              prompt:
                'Token verified! Enter the Google email for this account (Unified 2.40+ tokens do not return email from userinfo).',
              placeHolder: 'user@gmail.com',
              ignoreFocusOut: true,
              validateInput: (val) =>
                val.trim().includes('@') ? undefined : 'Please enter a valid email address',
            });
            if (!email?.trim()) return;
            res = await submitToken(email.trim());
          } else {
            throw err;
          }
        }

        void vscode.window.showInformationMessage(
          `${res.created ? 'Added' : 'Updated'} Antigravity account: ${res.account.email} (${res.account.channels.join('+')}).`,
        );
        await ctrl.refreshState(true);
      } catch (err) {
        ctrl.handleCommandError('Add account by token failed', err);
      }
    }),

    vscode.commands.registerCommand('antigravitySwitcher.copyAccountToken', async (arg?: unknown) => {
      const account = await resolveOrPickAccount(arg, 'Select an account to copy refresh token');
      if (!account) return;
      try {
        const res = await ctrl.core.copyAccountToken(account.id);
        void vscode.window.showInformationMessage(
          `Copied refresh token for ${res.email} to clipboard.`,
        );
      } catch (err) {
        ctrl.handleCommandError('Copy account token failed', err);
      }
    }),

    vscode.commands.registerCommand('antigravitySwitcher.addAccountChannel', async (arg?: unknown) => {
      const account = resolveAccount(arg);
      const channel = await vscode.window.showQuickPick(
        [
          { label: 'Antigravity Unified (Personal, 2.40+)', id: 'unified' as const },
          { label: 'Google Cloud / Vertex AI (Enterprise)', id: 'gcp' as const },
          { label: 'Antigravity Standard (IDE / CLI)', id: 'standard' as const },
        ],
        { placeHolder: 'Choose OAuth channel to authorize' },
      );
      if (!channel) return;
      await ctrl.runInteractiveOAuth(channel.id, account?.id);
    }),

    vscode.commands.registerCommand('antigravitySwitcher.captureCurrent', async () => {
      ctrl.statusBar.setLoading('Capturing local account…');
      try {
        const res = await runVaultMutation(() => ctrl.core.captureCurrent());
        if (res.captured.length > 0) {
          const names = [...new Set(res.captured.map((c) => c.email))].join(', ');
          void vscode.window.showInformationMessage(
            `Captured ${res.captured.length} credential(s) for: ${names}.`,
          );
        } else {
          void vscode.window.showWarningMessage(
            'No signed-in local Antigravity account detected. Use "Add Account (Google OAuth)" to sign in.',
          );
        }
        const fastList = await ctrl.refreshState(false);
        ctrl.maybePromptWindowReloadAfterUpgrade(fastList);
        await ctrl.refreshState(true);
      } catch (err) {
        ctrl.handleCommandError('Capture current account failed', err);
        await ctrl.refreshState(false);
      }
    }),

    vscode.commands.registerCommand('antigravitySwitcher.refreshAll', async () => {
      ctrl.statusBar.setLoading('Refreshing quotas…');
      if (ctrl.config.isAutoCaptureOnStartupEnabled()) {
        try {
          const st = await ctrl.core.status();
          const hasUncaptured =
            hasActiveTokenButNotInVault(st.ide) ||
            hasActiveTokenButNotInVault(st.classic) ||
            hasActiveTokenButNotInVault(st.agy);
          if (hasUncaptured) {
            await runVaultMutation(() => ctrl.core.captureCurrent(true));
          }
        } catch {
          // Proceed with quota refresh
        }
      }
      const list = await ctrl.refreshState(true);
      ctrl.maybePromptWindowReloadAfterUpgrade(list);
      void ctrl.refreshActivity(undefined, true);
    }),

    vscode.commands.registerCommand('antigravitySwitcher.removeAccount', async (arg?: unknown) => {
      const account = await resolveOrPickAccount(arg, 'Select an account to delete');
      if (!account) return;
      const isActive = ctrl.isAccountActive(account);
      const fallback = isActive ? ctrl.getFallbackAccountForDeletion(account.id) : undefined;
      const message = isActive
        ? fallback
          ? `Delete active account ${account.email}? Your active session will automatically switch to ${fallback.email}.`
          : `Delete active account ${account.email} from ~/.antigravity-switcher/? No other saved accounts remain to switch to.`
        : `Delete ${account.email} from ~/.antigravity-switcher/?`;
      const confirm = await vscode.window.showWarningMessage(
        message,
        { modal: true },
        'Delete',
      );
      if (confirm !== 'Delete') return;
      await ctrl.removeAccount(account, isActive ? fallback : undefined);
    }),

    vscode.commands.registerCommand('antigravitySwitcher.openActivityExplorer', () => {
      ctrl.openActivityExplorer();
    }),

    vscode.commands.registerCommand('antigravitySwitcher.exportBackup', async () => {
      const defaultDir = ctrl.config.getWorkspaceDir() || os.homedir();
      const target = await vscode.window.showSaveDialog({
        defaultUri: vscode.Uri.file(path.join(defaultDir, 'antigravity-accounts-backup.json')),
        filters: { JSON: ['json'] },
      });
      if (!target) return;
      try {
        const res = await ctrl.core.exportBackup(target.fsPath);
        void vscode.window.showInformationMessage(`Exported ${res.count} account(s) to ${res.path}.`);
      } catch (err) {
        ctrl.handleCommandError('Export backup failed', err);
      }
    }),

    vscode.commands.registerCommand('antigravitySwitcher.importBackup', async () => {
      const picked = await vscode.window.showOpenDialog({
        canSelectMany: false,
        filters: { JSON: ['json'] },
      });
      if (!picked?.[0]) return;
      try {
        const summary = await runVaultMutation(() => ctrl.core.importBackup(picked[0].fsPath));
        void vscode.window.showInformationMessage(
          `Restored ${summary.imported} new, merged ${summary.merged} existing account(s) from backup.`,
        );
        await ctrl.refreshState(true);
      } catch (err) {
        ctrl.handleCommandError('Import backup failed', err);
      }
    }),

    vscode.commands.registerCommand('antigravitySwitcher.openSettings', async () => {
      await vscode.commands.executeCommand(
        'workbench.action.openSettings',
        extensionId ? `@ext:${extensionId}` : 'antigravitySwitcher',
      );
    }),
  ];
}
