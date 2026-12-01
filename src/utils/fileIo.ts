// src/utils/fileIo.ts
import { open, save } from '@tauri-apps/plugin-dialog';
import { readFile, writeFile } from '@tauri-apps/plugin-fs';
import type { UiPreferences } from '../types';
import { stringifyError } from './errorHelper';
import { logger } from './log';
import { isAndroidPlatform } from './platform';
import { updateLastUsedDirectory } from './settingsUtils';

// Kept local because test setups mock `./settingsUtils` with `updateLastUsedDirectory` only.
const isContentUri = (path: string | null | undefined): boolean =>
    typeof path === 'string' && path.trim().toLowerCase().startsWith('content://');

export function mapFileIoError(
    err: unknown,
    mode: 'read' | 'write',
): { code: string; message: string } {
    const message = stringifyError(err);
    const lower = message.toLowerCase();
    if (
        lower.includes('enoent') ||
        lower.includes('no such file') ||
        lower.includes('cannot find the') ||
        lower.includes('os error 2)') ||
        lower.includes('os error 3)') ||
        lower.includes('not found')
    ) {
        return { code: 'error.file.notFound', message };
    }
    if (
        lower.includes('eacces') ||
        lower.includes('eperm') ||
        lower.includes('permission denied') ||
        lower.includes('access is denied') ||
        lower.includes('os error 5)') ||
        lower.includes('os error 13)') ||
        lower.includes('read-only')
    ) {
        return { code: 'error.file.permissionDenied', message };
    }
    return {
        code: mode === 'read' ? 'error.file.readFailed' : 'error.file.writeFailed',
        message,
    };
}

function isTauriRuntime(): boolean {
    return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

interface E2eDialogOverrideItem {
    kind: 'open' | 'save';
    path: string | null;
}

declare global {
    interface Window {
        __HUMOCO_E2E_DIALOG_QUEUE__?: E2eDialogOverrideItem[];
    }
}

function consumeE2eDialogOverride(kind: 'open' | 'save'): { matched: boolean; path: string | null } {
    if (typeof window === 'undefined' || !Array.isArray(window.__HUMOCO_E2E_DIALOG_QUEUE__)) {
        return { matched: false, path: null };
    }
    const queue = window.__HUMOCO_E2E_DIALOG_QUEUE__;
    const idx = queue.findIndex((item) => item && item.kind === kind);
    if (idx < 0) {
        return { matched: false, path: null };
    }
    const [item] = queue.splice(idx, 1);
    return { matched: true, path: item.path ?? null };
}

/**
 * Returns true when `path` is a non-empty local filesystem path that can be
 * safely revealed in the OS file manager (excludes Android `content://` URIs).
 */
export function canRevealInDir(path: string | null | undefined): path is string {
    return typeof path === 'string' && path.trim().length > 0 && !isContentUri(path);
}

export interface FileDialogFilter {
    name: string;
    extensions: string[];
}

export type ProtectActionFn = <T>(
    action: (password: string | null) => Promise<T>,
    options?: { requireFullAccess?: boolean },
) => Promise<T | void>;

export interface SaveFileOptions {
    defaultFilename: string;
    filters?: FileDialogFilter[];
    uiPreferences?: Pick<UiPreferences, 'lastUsedDirectory'> | null;
    protectAction?: ProtectActionFn;
    mimeType?: string;
}

export interface SaveFileResult {
    path: string | null;
    downloaded: boolean;
}

export interface OpenFileOptions {
    filters?: FileDialogFilter[];
    uiPreferences?: Pick<UiPreferences, 'lastUsedDirectory'> | null;
    protectAction?: ProtectActionFn;
}

export interface OpenFileResult {
    path: string;
    bytes: number[];
}

function buildDefaultPath(
    defaultFilename: string,
    uiPreferences?: Pick<UiPreferences, 'lastUsedDirectory'> | null,
): string {
    const lastDir = uiPreferences?.lastUsedDirectory;
    if (!lastDir || isContentUri(lastDir)) {
        return defaultFilename;
    }
    return `${lastDir}/${defaultFilename}`;
}

function triggerBrowserDownload(
    bytes: Uint8Array,
    filename: string,
    mimeType: string = 'application/octet-stream',
): boolean {
    if (
        typeof window === 'undefined' ||
        typeof document === 'undefined' ||
        typeof URL === 'undefined' ||
        typeof URL.createObjectURL !== 'function'
    ) {
        return false;
    }
    const copy = new Uint8Array(bytes.byteLength);
    copy.set(bytes);
    const blob = new Blob([copy.buffer], { type: mimeType });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement('a');
    anchor.href = url;
    anchor.download = filename;
    anchor.click();
    URL.revokeObjectURL(url);
    return true;
}

async function persistLastUsedDirectory(
    filePath: string,
    uiPreferences?: Pick<UiPreferences, 'lastUsedDirectory'> | null,
    protectAction?: ProtectActionFn,
): Promise<void> {
    if (!uiPreferences || !protectAction || isContentUri(filePath)) {
        return;
    }
    await Promise.resolve(updateLastUsedDirectory(filePath, uiPreferences, protectAction)).catch(
        () => {},
    );
}

function resolveOpenDialogFilters(filters?: FileDialogFilter[]): FileDialogFilter[] | undefined {
    // Android SAF maps known extensions (like .json) to restrictive MIME types that grey out custom HuMoCo files.
    if (!filters || isAndroidPlatform()) {
        return undefined;
    }
    return filters;
}

/**
 * Prompts the user to select a file or directory path using Tauri's open dialog.
 * Returns `null` when cancelled.
 */
export async function pickFileOrDirectoryPath(options: {
    directory?: boolean;
    defaultPath?: string;
    filters?: FileDialogFilter[];
} = {}): Promise<string | null> {
    const override = consumeE2eDialogOverride('open');
    if (override.matched) {
        return override.path && override.path.length > 0 ? override.path : null;
    }
    const safeDefaultPath =
        options.defaultPath && !isContentUri(options.defaultPath) ? options.defaultPath : undefined;
    const resolvedFilters = resolveOpenDialogFilters(options.filters);
    const dialogOpts: Parameters<typeof open>[0] = {
        multiple: false,
        ...(options.directory ? { directory: true } : {}),
        ...(safeDefaultPath ? { defaultPath: safeDefaultPath } : {}),
        ...(resolvedFilters ? { filters: resolvedFilters } : {}),
    };
    const selected = await open(dialogOpts);
    if (!selected) return null;
    const resolved = typeof selected === 'string' ? selected : selected[0];
    return typeof resolved === 'string' && resolved.length > 0 ? resolved : null;
}

/**
 * Prompts the user to select a directory using Tauri's open dialog.
 * Returns `null` when cancelled.
 */
export async function pickDirectoryPath(defaultPath?: string): Promise<string | null> {
    const override = consumeE2eDialogOverride('open');
    if (override.matched) {
        return override.path && override.path.length > 0 ? override.path : null;
    }
    const safeDefaultPath = defaultPath && !isContentUri(defaultPath) ? defaultPath : undefined;
    const selected = await open({
        directory: true,
        multiple: false,
        defaultPath: safeDefaultPath,
    });
    return typeof selected === 'string' && selected.length > 0 ? selected : null;
}

/**
 * Saves file bytes via Tauri's save dialog + fs `writeFile`, falling back to
 * an `<a download>` Blob download when running in non-Tauri browser preview.
 * Returns `null` if the user cancels the save dialog.
 */
export async function saveBytesToFile(
    data: Uint8Array | number[],
    options: SaveFileOptions,
): Promise<SaveFileResult | null> {
    const bytes = data instanceof Uint8Array ? data : new Uint8Array(data);
    let filePath: string | null = null;
    let dialogUnavailable = false;
    let saveError: unknown = null;

    const override = consumeE2eDialogOverride('save');
    if (override.matched) {
        filePath = override.path && override.path.length > 0 ? override.path : null;
    } else {
        try {
            const selected = await save({
                defaultPath: buildDefaultPath(options.defaultFilename, options.uiPreferences),
                filters: options.filters,
            });
            filePath = typeof selected === 'string' && selected.length > 0 ? selected : null;
        } catch (err) {
            if (isTauriRuntime()) {
                throw err;
            }
            dialogUnavailable = true;
            saveError = err;
            logger.info(`Tauri save dialog not available, trying browser download: ${stringifyError(err)}`);
        }
    }

    if (filePath) {
        try {
            await writeFile(filePath, bytes);
        } catch (err) {
            throw mapFileIoError(err, 'write');
        }
        await persistLastUsedDirectory(filePath, options.uiPreferences, options.protectAction);
        return { path: filePath, downloaded: false };
    }

    if (dialogUnavailable) {
        const downloaded = triggerBrowserDownload(bytes, options.defaultFilename, options.mimeType);
        if (downloaded) {
            return { path: null, downloaded: true };
        }
        throw saveError;
    }

    return null;
}

/**
 * Opens a single file via Tauri's open dialog + fs `readFile`, updating
 * `lastUsedDirectory` when preferences and `protectAction` are provided.
 * Returns `null` when cancelled.
 */
export async function openFileAsBytes(options: OpenFileOptions = {}): Promise<OpenFileResult | null> {
    const override = consumeE2eDialogOverride('open');
    let selectedPath: string | null;
    if (override.matched) {
        selectedPath = override.path && override.path.length > 0 ? override.path : null;
    } else {
        const lastDir = options.uiPreferences?.lastUsedDirectory;
        const defaultPath = lastDir && !isContentUri(lastDir) ? lastDir : undefined;
        const resolvedFilters = resolveOpenDialogFilters(options.filters);
        const dialogOpts: Parameters<typeof open>[0] = {
            multiple: false,
            ...(defaultPath !== undefined ? { defaultPath } : {}),
            ...(resolvedFilters !== undefined ? { filters: resolvedFilters } : {}),
        };
        const selected = await open(dialogOpts);
        selectedPath = typeof selected === 'string' && selected.length > 0 ? selected : null;
    }
    if (!selectedPath) {
        return null;
    }
    await persistLastUsedDirectory(selectedPath, options.uiPreferences, options.protectAction);
    let fileUint8Array: Uint8Array;
    try {
        fileUint8Array = await readFile(selectedPath);
    } catch (err) {
        throw mapFileIoError(err, 'read');
    }
    return {
        path: selectedPath,
        bytes: Array.from(fileUint8Array),
    };
}
