/**
 * Ambient host-bridge declaration injected by VS Code inside Webview runtimes.
 */

declare interface WebviewBridge<T = unknown> {
  readonly postMessage: (payload: unknown) => void;
  readonly getState: () => T | undefined;
  readonly setState: <S extends T>(next: S) => S;
}

declare function acquireVsCodeApi<T = Record<string, unknown>>(): WebviewBridge<T>;
