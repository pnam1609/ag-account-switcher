#!/usr/bin/env node
/**
 * Zero-Focus-Steal Cross-OS Playwright Electron E2E Launcher.
 *
 * Why this exists:
 *   Electron (`Code.exe` / `Antigravity IDE.exe`) does not support `--headless`. Launching
 *   Electron directly on a developer's interactive Windows desktop pops up windows and steals
 *   keyboard/mouse focus via Win32 `SetForegroundWindow()`.
 *
 * What this launcher does:
 *   - Windows (local, when `!CI && !AG_E2E_HEADED`): creates an isolated kernel-level Win32
 *     Hidden Desktop (`user32.dll!CreateDesktopW("ag_e2e_hidden_<pid>")`) and spawns the
 *     Playwright test runner onto `winsta0\ag_e2e_hidden_<pid>` with inherited stdio handles
 *     (`STARTF_USESTDHANDLES`). Electron renders full DOM, focus, and PNG screenshots in the
 *     background while 0 windows, 0 taskbar icons, and 0 focus changes ever touch the user's screen.
 *   - Linux (when `!AG_E2E_HEADED` and `xvfb-run` is available): wraps Playwright in `xvfb-run -a`.
 *   - macOS / CI / `AG_E2E_HEADED=1` / `--headed`: invokes Playwright CLI directly via `node`
 *     (`shell: false`, with `app.dock.hide()` applied automatically by `vscode-harness.ts` on local macOS).
 *
 * CRLF-safe: uses `/\r?\n/` exclusively (never raw `.split('\n')`).
 */

import { spawnSync } from 'node:child_process';
import * as path from 'node:path';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const extDir = path.resolve(__dirname, '..', 'extension');
const playwrightCliJs = path.join(extDir, 'node_modules', '@playwright', 'test', 'cli.js');
const rawArgs = process.argv.slice(2);
let headedFlag = false;
const extraArgs = [];
for (const arg of rawArgs) {
  if (arg === '--headed') {
    headedFlag = true;
  } else {
    extraArgs.push(arg);
  }
}

const WIN32_HIDDEN_DESKTOP_PS1 = `
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @"
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;

public static class AgHiddenDesktopRunner {
    private const uint GENERIC_ALL = 0x10000000;
    private const uint STARTF_USESTDHANDLES = 0x00000100;
    private const uint CREATE_UNICODE_ENVIRONMENT = 0x00000400;
    private const uint HANDLE_FLAG_INHERIT = 0x00000001;
    private const uint INFINITE = 0xFFFFFFFF;
    private const int STD_INPUT_HANDLE = -10;
    private const int STD_OUTPUT_HANDLE = -11;
    private const int STD_ERROR_HANDLE = -12;

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct STARTUPINFOW {
        public int cb;
        public string lpReserved;
        public string lpDesktop;
        public string lpTitle;
        public int dwX;
        public int dwY;
        public int dwXSize;
        public int dwYSize;
        public int dwXCountChars;
        public int dwYCountChars;
        public int dwFillAttribute;
        public uint dwFlags;
        public short wShowWindow;
        public short cbReserved2;
        public IntPtr lpReserved2;
        public IntPtr hStdInput;
        public IntPtr hStdOutput;
        public IntPtr hStdError;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct PROCESS_INFORMATION {
        public IntPtr hProcess;
        public IntPtr hThread;
        public uint dwProcessId;
        public uint dwThreadId;
    }

    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr CreateDesktopW(
        string lpszDesktop,
        IntPtr lpszDevice,
        IntPtr pDevmode,
        uint dwFlags,
        uint dwDesiredAccess,
        IntPtr lpsa);

    [DllImport("user32.dll", SetLastError = true)]
    private static extern bool CloseDesktop(IntPtr hDesktop);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern IntPtr GetStdHandle(int nStdHandle);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool SetHandleInformation(IntPtr hObject, uint dwMask, uint dwFlags);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool CreateProcessW(
        string lpApplicationName,
        string lpCommandLine,
        IntPtr lpProcessAttributes,
        IntPtr lpThreadAttributes,
        bool bInheritHandles,
        uint dwCreationFlags,
        IntPtr lpEnvironment,
        string lpCurrentDirectory,
        ref STARTUPINFOW lpStartupInfo,
        out PROCESS_INFORMATION lpProcessInformation);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern uint WaitForSingleObject(IntPtr hHandle, uint dwMilliseconds);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetExitCodeProcess(IntPtr hProcess, out uint lpExitCode);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool CloseHandle(IntPtr hObject);

    public static int RunOnHiddenDesktop(string desktopName, string commandLine, string workDir) {
        IntPtr hDesk = CreateDesktopW(desktopName, IntPtr.Zero, IntPtr.Zero, 0, GENERIC_ALL, IntPtr.Zero);
        if (hDesk == IntPtr.Zero) {
            // Return special code 241 so caller falls back cleanly if Session 0 / restricted WinSta
            return 241;
        }
        try {
            IntPtr hIn = GetStdHandle(STD_INPUT_HANDLE);
            IntPtr hOut = GetStdHandle(STD_OUTPUT_HANDLE);
            IntPtr hErr = GetStdHandle(STD_ERROR_HANDLE);
            if (hIn != IntPtr.Zero && hIn != new IntPtr(-1)) SetHandleInformation(hIn, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
            if (hOut != IntPtr.Zero && hOut != new IntPtr(-1)) SetHandleInformation(hOut, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
            if (hErr != IntPtr.Zero && hErr != new IntPtr(-1)) SetHandleInformation(hErr, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);

            STARTUPINFOW si = new STARTUPINFOW();
            si.cb = Marshal.SizeOf(typeof(STARTUPINFOW));
            si.lpDesktop = "winsta0\\\\" + desktopName;
            si.dwFlags = STARTF_USESTDHANDLES;
            si.hStdInput = hIn;
            si.hStdOutput = hOut;
            si.hStdError = hErr;

            PROCESS_INFORMATION pi;
            bool ok = CreateProcessW(
                null,
                commandLine,
                IntPtr.Zero,
                IntPtr.Zero,
                true,
                CREATE_UNICODE_ENVIRONMENT,
                IntPtr.Zero,
                workDir,
                ref si,
                out pi);
            if (!ok) {
                throw new Win32Exception(Marshal.GetLastWin32Error(), "CreateProcessW on hidden desktop failed");
            }
            try {
                WaitForSingleObject(pi.hProcess, INFINITE);
                uint exitCode = 1;
                GetExitCodeProcess(pi.hProcess, out exitCode);
                return (int)exitCode;
            } finally {
                CloseHandle(pi.hThread);
                CloseHandle(pi.hProcess);
            }
        } finally {
            CloseDesktop(hDesk);
        }
    }
}
"@

$desk = $env:AG_E2E_DESK_NAME
$cmd = $env:AG_E2E_INNER_CMD
$wd = $env:AG_E2E_WORK_DIR
$code = [AgHiddenDesktopRunner]::RunOnHiddenDesktop($desk, $cmd, $wd)
exit $code
`;

function quoteWinArg(arg) {
  if (!/[\s"&|<>^()]/.test(arg)) {
    return arg;
  }
  return `"${arg.replace(/"/g, '\\"')}"`;
}

function hasCommandOnPath(bin) {
  const probe = process.platform === 'win32' ? 'where' : 'which';
  const res = spawnSync(probe, [bin], { stdio: 'ignore', windowsHide: true });
  return res.status === 0;
}

const isCI = Boolean(process.env.CI);
const isHeaded = headedFlag || Boolean(process.env.AG_E2E_HEADED);

function runDirectPlaywright(envOverrides = {}) {
  const res = spawnSync(process.execPath, [playwrightCliJs, 'test', ...extraArgs], {
    cwd: extDir,
    env: {
      ...process.env,
      ...(isHeaded ? { AG_E2E_HEADED: '1' } : {}),
      ...envOverrides,
    },
    stdio: 'inherit',
    shell: false,
    windowsHide: !isHeaded,
  });
  process.exit(res.status ?? 1);
}

if (
  process.platform === 'win32' &&
  !isCI &&
  !isHeaded &&
  process.env.AG_E2E_IN_HIDDEN_DESKTOP !== '1'
) {
  const deskName = `ag_e2e_hidden_${process.pid}`;
  const innerCmd = [
    quoteWinArg(process.execPath),
    quoteWinArg(playwrightCliJs),
    'test',
    ...extraArgs.map(quoteWinArg),
  ].join(' ');

  const pwshBin = hasCommandOnPath('pwsh.exe') ? 'pwsh.exe' : 'powershell.exe';
  const encoded = Buffer.from(WIN32_HIDDEN_DESKTOP_PS1, 'utf16le').toString('base64');
  const res = spawnSync(
    pwshBin,
    ['-NoProfile', '-NonInteractive', '-EncodedCommand', encoded],
    {
      cwd: extDir,
      env: {
        ...process.env,
        AG_E2E_IN_HIDDEN_DESKTOP: '1',
        AG_E2E_DESK_NAME: deskName,
        AG_E2E_INNER_CMD: innerCmd,
        AG_E2E_WORK_DIR: extDir,
      },
      stdio: 'inherit',
      windowsHide: true,
    },
  );

  if (res.status !== 241) {
    process.exit(res.status ?? 1);
  }
  console.warn('[run-e2e-hidden] Hidden Win32 desktop unavailable; falling back to standard session.');
  runDirectPlaywright({ AG_E2E_IN_HIDDEN_DESKTOP: '1' });
} else if (
  process.platform === 'linux' &&
  !isHeaded &&
  process.env.AG_E2E_IN_XVFB !== '1' &&
  !process.env.DISPLAY &&
  hasCommandOnPath('xvfb-run')
) {
  const res = spawnSync(
    'xvfb-run',
    [
      '-a',
      '--server-args=-screen 0 1440x900x24',
      process.execPath,
      playwrightCliJs,
      'test',
      ...extraArgs,
    ],
    {
      cwd: extDir,
      env: { ...process.env, AG_E2E_IN_XVFB: '1' },
      stdio: 'inherit',
      shell: false,
    },
  );
  process.exit(res.status ?? 1);
} else {
  const macOverrides =
    process.platform === 'darwin' && !isHeaded ? { AG_E2E_HIDE_MACOS_DOCK: '1' } : {};
  runDirectPlaywright(macOverrides);
}
