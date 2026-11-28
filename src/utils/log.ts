import { invoke } from "@tauri-apps/api/core";
import { isBackendError, stringifyError } from "./errorHelper";

let debugLoggingEnabled = false;
let handlingGlobalError = false;
let removeGlobalHandlers: (() => void) | null = null;

export function setFrontendDebugLogging(enabled: boolean): void {
    debugLoggingEnabled = enabled;
}

export function isFrontendDebugLoggingEnabled(): boolean {
    return debugLoggingEnabled;
}

function extractTopStackFrame(stack: string, errorName: string, errorMessage: string): string {
    const header = `${errorName}: ${errorMessage}`;
    const msgLines = new Set(
        errorMessage
            .split("\n")
            .map((l) => l.trim())
            .filter(Boolean),
    );
    const lines = stack
        .split("\n")
        .map((l) => l.trim())
        .filter(Boolean);

    for (const line of lines) {
        if (line === errorName || line === header || line.startsWith(`${errorName}:`)) {
            continue;
        }
        if (msgLines.has(line)) {
            continue;
        }
        if (line.startsWith("at ") || line.includes("@")) {
            return line;
        }
    }
    return "";
}

function formatErrorSuffix(err: unknown, includeStack: boolean): string {
    if (err === undefined) return "";
    if (isBackendError(err)) {
        return ` | [${err.code}] ${err.message}`;
    }
    if (err instanceof Error) {
        const stackLine =
            includeStack && err.stack
                ? extractTopStackFrame(err.stack, err.name, err.message)
                : "";
        return stackLine
            ? ` | ${err.name}: ${err.message} (${stackLine})`
            : ` | ${err.name}: ${err.message}`;
    }
    return ` | ${stringifyError(err)}`;
}

/**
 * Logs a message to the Tauri backend with a specified log level.
 * Never re-invokes `logger.*` on failure to prevent recursive error loops.
 */
async function logToBackend(level: string, message: string) {
    try {
        await invoke("log_to_backend", { level, message });
    } catch (e) {
        console.error(`Failed to log to backend: ${stringifyError(e)}`);
    }
}

export const logger = {
    debug: (message: string, err?: unknown) => {
        if (!debugLoggingEnabled) return Promise.resolve();
        return logToBackend("debug", `${message}${formatErrorSuffix(err, true)}`);
    },
    info: (message: string, err?: unknown) =>
        logToBackend("info", `${message}${formatErrorSuffix(err, false)}`),
    warn: (message: string, err?: unknown) =>
        logToBackend("warn", `${message}${formatErrorSuffix(err, false)}`),
    error: (message: string, err?: unknown) =>
        logToBackend("error", `${message}${formatErrorSuffix(err, true)}`),
};

/**
 * Installs global window `error` and `unhandledrejection` listeners (idempotent).
 * Captures uncaught runtime failures into the backend log with reentrancy protection.
 */
export function installGlobalErrorHandlers(): () => void {
    if (typeof window === "undefined") {
        return () => {};
    }
    if (removeGlobalHandlers) {
        return removeGlobalHandlers;
    }

    const onError = (event: ErrorEvent) => {
        if (handlingGlobalError) return;
        handlingGlobalError = true;
        try {
            const loc = event.filename
                ? ` (${event.filename.split(/[/\\]/).pop()}:${event.lineno}:${event.colno})`
                : "";
            const detail = event.error ?? event.message ?? "Unknown window error";
            void logger.error(`[UnhandledError]${loc}`, detail);
        } finally {
            handlingGlobalError = false;
        }
    };

    const onUnhandledRejection = (event: PromiseRejectionEvent) => {
        if (handlingGlobalError) return;
        handlingGlobalError = true;
        try {
            void logger.error("[UnhandledRejection]", event.reason);
        } finally {
            handlingGlobalError = false;
        }
    };

    window.addEventListener("error", onError);
    window.addEventListener("unhandledrejection", onUnhandledRejection);

    removeGlobalHandlers = () => {
        window.removeEventListener("error", onError);
        window.removeEventListener("unhandledrejection", onUnhandledRejection);
        removeGlobalHandlers = null;
    };
    return removeGlobalHandlers;
}