import { describe, it, expect, beforeEach, afterEach, vi, Mock } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import {
  logger,
  setFrontendDebugLogging,
  isFrontendDebugLoggingEnabled,
  installGlobalErrorHandlers,
} from '../log';

describe('frontend logger and global crash handlers', () => {
  let cleanupHandlers: (() => void) | null = null;

  beforeEach(() => {
    vi.clearAllMocks();
    (invoke as Mock).mockReset();
    (invoke as Mock).mockResolvedValue(undefined);
    setFrontendDebugLogging(false);
  });

  afterEach(() => {
    setFrontendDebugLogging(false);
    cleanupHandlers?.();
    cleanupHandlers = null;
  });

  it('skips backend IPC completely for logger.debug when disabled and sends when enabled', async () => {
    expect(isFrontendDebugLoggingEnabled()).toBe(false);

    await logger.debug('hidden debug message');
    expect(invoke).not.toHaveBeenCalled();

    setFrontendDebugLogging(true);
    expect(isFrontendDebugLoggingEnabled()).toBe(true);

    await logger.debug('visible debug message');
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledWith('log_to_backend', {
      level: 'debug',
      message: 'visible debug message',
    });
  });

  it('formats BackendError code and Error details when passed as second argument', async () => {
    await logger.error('Sync failed', {
      code: 'error.sync.transport',
      message: 'connection timed out',
      details: {},
    });

    expect(invoke).toHaveBeenCalledWith('log_to_backend', {
      level: 'error',
      message: 'Sync failed | [error.sync.transport] connection timed out',
    });
  });

  it('extracts the true top stack frame for both JavaScriptCore (WebKitGTK/WKWebView) and multi-line V8 errors', async () => {
    const jscErr = new Error('webkit failure');
    jscErr.stack = 'handlePay@tauri://localhost/assets/index.js:12:34\nasyncFunctionResume@[native code]';
    await logger.error('JSC crash', jscErr);
    expect(invoke).toHaveBeenCalledWith('log_to_backend', {
      level: 'error',
      message: 'JSC crash | Error: webkit failure (handlePay@tauri://localhost/assets/index.js:12:34)',
    });

    const multilineV8Err = new Error('line one\nline two');
    multilineV8Err.stack = 'Error: line one\nline two\n    at submitOrder (src/App.tsx:99:5)\n    at onClick (src/App.tsx:12:3)';
    await logger.error('V8 crash', multilineV8Err);
    expect(invoke).toHaveBeenCalledWith('log_to_backend', {
      level: 'error',
      message: 'V8 crash | Error: line one\nline two (at submitOrder (src/App.tsx:99:5))',
    });
  });

  it('forwards window error and unhandledrejection events to backend without recursing on invoke failure', async () => {
    const consoleErrorSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      cleanupHandlers = installGlobalErrorHandlers();
      (invoke as Mock).mockRejectedValueOnce(new Error('backend unavailable'));

      window.dispatchEvent(
        new ErrorEvent('error', {
          message: 'boom',
          filename: '/home/alice/src/App.tsx',
          lineno: 42,
          colno: 7,
          error: new TypeError('cannot read property'),
        }),
      );

      await Promise.resolve();
      await Promise.resolve();

      expect(invoke).toHaveBeenCalledTimes(1);
      expect(invoke).toHaveBeenCalledWith(
        'log_to_backend',
        expect.objectContaining({
          level: 'error',
          message: expect.stringContaining('[UnhandledError] (App.tsx:42:7) | TypeError: cannot read property'),
        }),
      );
      expect(consoleErrorSpy).toHaveBeenCalledTimes(1);

      const rejectionEvent = new Event('unhandledrejection') as PromiseRejectionEvent;
      Object.defineProperty(rejectionEvent, 'reason', {
        value: { code: 'error.auth.sessionTimeout', message: 'expired', details: {} },
      });
      window.dispatchEvent(rejectionEvent);

      await Promise.resolve();
      expect(invoke).toHaveBeenCalledWith('log_to_backend', {
        level: 'error',
        message: '[UnhandledRejection] | [error.auth.sessionTimeout] expired',
      });
    } finally {
      consoleErrorSpy.mockRestore();
    }
  });
});
