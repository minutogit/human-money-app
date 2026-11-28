// src/utils/fileIo.ts
import { open, save } from '@tauri-apps/plugin-dialog';
import { readFile, writeFile } from '@tauri-apps/plugin-fs';
import type { UiPreferences } from '../types';
import { stringifyError } from './errorHelper';
import { logger } from './log';
import { updateLastUsedDirectory } from './settingsUtils';

// Kept local because test setups mock `./settingsUtils` with `updateLastUsedDirectory` only.
const isContentUri = (path: string | null | undefined): boolean =>
    typeof path === 'string' && path.trim().toLowerCase().startsWith('content://');

function isTauriRuntime(): boolean {
    return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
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

/**
 * Prompts the user for a destination path using Tauri's save dialog.
 * Returns `null` when cancelled.
 */
export async function pickSaveFilePath(options: {
    defaultFilename: string;
    filters?: FileDialogFilter[];
    uiPreferences?: Pick<UiPreferences, 'lastUsedDirectory'> | null;
}): Promise<string | null> {
    const selected = await save({
        defaultPath: buildDefaultPath(options.defaultFilename, options.uiPreferences),
        filters: options.filters,
    });
    return typeof selected === 'string' && selected.length > 0 ? selected : null;
}

/**
 * Prompts the user to select a directory using Tauri's open dialog.
 * Returns `null` when cancelled.
 */
export async function pickDirectoryPath(defaultPath?: string): Promise<string | null> {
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

    if (filePath) {
        await writeFile(filePath, bytes);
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
    const lastDir = options.uiPreferences?.lastUsedDirectory;
    const defaultPath = lastDir && !isContentUri(lastDir) ? lastDir : undefined;
    const selectedPath = await open({
        multiple: false,
        defaultPath,
        filters: options.filters,
    });
    if (typeof selectedPath !== 'string' || selectedPath.length === 0) {
        return null;
    }
    await persistLastUsedDirectory(selectedPath, options.uiPreferences, options.protectAction);
    const fileUint8Array = await readFile(selectedPath);
    return {
        path: selectedPath,
        bytes: Array.from(fileUint8Array),
    };
}
