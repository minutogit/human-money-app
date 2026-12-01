import { describe, it, expect, vi, beforeEach } from 'vitest';
import { open, save } from '@tauri-apps/plugin-dialog';
import { readFile, writeFile } from '@tauri-apps/plugin-fs';

vi.unmock('../settingsUtils');

import {
    canRevealInDir,
    mapFileIoError,
    openFileAsBytes,
    pickDirectoryPath,
    pickFileOrDirectoryPath,
    saveBytesToFile,
} from '../fileIo';
import { copyToClipboard, readFromClipboard } from '../clipboard';
import { getDirectoryFromPath, isContentUri, updateLastUsedDirectory } from '../settingsUtils';
import { authService } from '../../services/authService';
import { settingsService } from '../../services/settingsService';

vi.mock('@tauri-apps/plugin-dialog', () => ({
    open: vi.fn(),
    save: vi.fn(),
}));

vi.mock('@tauri-apps/plugin-fs', () => ({
    readFile: vi.fn(),
    writeFile: vi.fn(),
}));

vi.mock('../../services/authService', () => ({
    authService: {
        getSessionStatus: vi.fn(),
    },
}));

vi.mock('../../services/settingsService', () => ({
    settingsService: {
        patchUiPreferences: vi.fn(),
    },
}));

describe('fileIo & settingsUtils Android content:// safety', () => {
    beforeEach(() => {
        vi.clearAllMocks();
        vi.mocked(authService.getSessionStatus).mockResolvedValue({
            hasCachedSession: true,
            isUnlocked: true,
        } as Awaited<ReturnType<typeof authService.getSessionStatus>>);
    });

    it('detects Android content:// URIs case-insensitively and returns empty directory', () => {
        expect(isContentUri('content://com.android.externalstorage.documents/document/123')).toBe(true);
        expect(isContentUri('  CONTENT://media/external/file/42')).toBe(true);
        expect(isContentUri('/home/user/humoco/backup.hmcbackup')).toBe(false);

        expect(getDirectoryFromPath('content://com.android.providers.downloads/document/42')).toBe('');
        expect(getDirectoryFromPath('/home/user/humoco/backup.hmcbackup')).toBe('/home/user/humoco');
    });

    it('never persists content:// URI into lastUsedDirectory', async () => {
        const protectAction = vi.fn(async (fn) => fn('pw'));

        await updateLastUsedDirectory(
            'content://com.android.externalstorage.documents/document/tx.transfer',
            { lastUsedDirectory: '/tmp' },
            protectAction,
        );
        expect(protectAction).not.toHaveBeenCalled();
        expect(settingsService.patchUiPreferences).not.toHaveBeenCalled();

        await updateLastUsedDirectory(
            '/home/alice/exports/tx.transfer',
            { lastUsedDirectory: '/tmp' },
            protectAction,
        );
        expect(settingsService.patchUiPreferences).toHaveBeenCalledWith(
            { lastUsedDirectory: '/home/alice/exports' },
            'pw',
        );
    });

    it('drops polluted content:// lastUsedDirectory when building defaultPath in save/open dialogs', async () => {
        const contentUri = 'content://com.android.externalstorage.documents/document/99';
        vi.mocked(save).mockResolvedValueOnce(contentUri);
        vi.mocked(writeFile).mockResolvedValueOnce(undefined);
        const protectAction = vi.fn(async (fn) => fn('pw'));

        const res = await saveBytesToFile([1, 2, 3], {
            defaultFilename: 'payment.transfer',
            uiPreferences: { lastUsedDirectory: 'content://stale/dir' },
            protectAction,
        });

        expect(save).toHaveBeenCalledWith({
            defaultPath: 'payment.transfer',
            filters: undefined,
        });
        expect(writeFile).toHaveBeenCalledWith(contentUri, new Uint8Array([1, 2, 3]));
        expect(settingsService.patchUiPreferences).not.toHaveBeenCalled();
        expect(res).toEqual({ path: contentUri, downloaded: false });

        vi.mocked(open).mockResolvedValueOnce(contentUri);
        vi.mocked(readFile).mockResolvedValueOnce(new Uint8Array([9, 8]));
        const opened = await openFileAsBytes({
            uiPreferences: { lastUsedDirectory: 'content://stale/dir' },
            protectAction,
        });
        expect(open).toHaveBeenCalledWith({
            multiple: false,
            defaultPath: undefined,
            filters: undefined,
        });
        expect(opened).toEqual({ path: contentUri, bytes: [9, 8] });
        expect(settingsService.patchUiPreferences).not.toHaveBeenCalled();
    });

    it('gates reveal-in-folder strictly to non-empty local filesystem paths (excludes Android content:// URIs)', () => {
        expect(canRevealInDir('/home/alice/tx.transfer')).toBe(true);
        expect(canRevealInDir('C:\\Users\\Alice\\tx.transfer')).toBe(true);

        expect(canRevealInDir('content://com.android.externalstorage.documents/document/42')).toBe(false);
        expect(canRevealInDir('  CONTENT://media/external/file/99 ')).toBe(false);
        expect(canRevealInDir('')).toBe(false);
        expect(canRevealInDir('   ')).toBe(false);
        expect(canRevealInDir(null)).toBe(false);
        expect(canRevealInDir(undefined)).toBe(false);
    });

    it('rethrows Tauri save() errors instead of faking browser download or returning null', async () => {
        const win = window as unknown as Record<string, unknown>;
        const hadTauriInternals = '__TAURI_INTERNALS__' in win;
        const prevTauriInternals = win.__TAURI_INTERNALS__;
        const prevCreateObjectURL = URL.createObjectURL;
        const prevRevokeObjectURL = URL.revokeObjectURL;
        win.__TAURI_INTERNALS__ = {};
        Object.defineProperty(URL, 'createObjectURL', {
            value: vi.fn(() => 'blob:mock-url'),
            configurable: true,
        });
        Object.defineProperty(URL, 'revokeObjectURL', {
            value: vi.fn(),
            configurable: true,
        });
        try {
            vi.mocked(save).mockRejectedValueOnce(new Error('SAF permission denied'));
            await expect(
                saveBytesToFile([1, 2, 3], { defaultFilename: 'payment.transfer' }),
            ).rejects.toThrow('SAF permission denied');
            expect(URL.createObjectURL).not.toHaveBeenCalled();
        } finally {
            Object.defineProperty(URL, 'createObjectURL', {
                value: prevCreateObjectURL,
                configurable: true,
            });
            Object.defineProperty(URL, 'revokeObjectURL', {
                value: prevRevokeObjectURL,
                configurable: true,
            });
            if (hadTauriInternals) {
                win.__TAURI_INTERNALS__ = prevTauriInternals;
            } else {
                delete win.__TAURI_INTERNALS__;
            }
        }
    });

    it('rethrows save() error outside Tauri when browser Blob download is unavailable', async () => {
        const prevCreateObjectURL = URL.createObjectURL;
        Object.defineProperty(URL, 'createObjectURL', {
            value: undefined,
            configurable: true,
        });
        try {
            vi.mocked(save).mockRejectedValueOnce(new Error('Dialog plugin missing'));
            await expect(
                saveBytesToFile([1, 2, 3], { defaultFilename: 'payment.transfer' }),
            ).rejects.toThrow('Dialog plugin missing');
        } finally {
            Object.defineProperty(URL, 'createObjectURL', {
                value: prevCreateObjectURL,
                configurable: true,
            });
        }
    });

    it('omits polluted content:// defaultPath in pickDirectoryPath', async () => {
        vi.mocked(open).mockResolvedValueOnce('/tmp/chosen');
        const dir = await pickDirectoryPath('content://com.android.externalstorage/tree/1');
        expect(open).toHaveBeenCalledWith({
            directory: true,
            multiple: false,
            defaultPath: undefined,
        });
        expect(dir).toBe('/tmp/chosen');
    });

    it('routes E2E dialog overrides by kind without invoking native dialogs while still reading/writing files', async () => {
        window.__HUMOCO_E2E_DIALOG_QUEUE__ = [
            { kind: 'save', path: '/tmp/humoco-sim/exchange/out.transfer' },
            { kind: 'open', path: '/tmp/humoco-sim/exchange/in.transfer' },
            { kind: 'open', path: null },
        ];
        try {
            vi.mocked(writeFile).mockResolvedValueOnce(undefined);
            vi.mocked(readFile).mockResolvedValueOnce(new Uint8Array([9, 8, 7]));

            // Open skips ahead past the queued 'save' entry and consumes only the matching 'open' entry
            const opened = await openFileAsBytes();
            expect(open).not.toHaveBeenCalled();
            expect(readFile).toHaveBeenCalledWith('/tmp/humoco-sim/exchange/in.transfer');
            expect(opened).toEqual({
                path: '/tmp/humoco-sim/exchange/in.transfer',
                bytes: [9, 8, 7],
            });

            // Queued 'save' entry is still intact and consumed by saveBytesToFile
            const saved = await saveBytesToFile([1, 2, 3], { defaultFilename: 'out.transfer' });
            expect(save).not.toHaveBeenCalled();
            expect(writeFile).toHaveBeenCalledWith(
                '/tmp/humoco-sim/exchange/out.transfer',
                new Uint8Array([1, 2, 3]),
            );
            expect(saved).toEqual({ path: '/tmp/humoco-sim/exchange/out.transfer', downloaded: false });

            // Explicit null override simulates user cancelling the open picker
            const cancelled = await pickFileOrDirectoryPath({ directory: false });
            expect(open).not.toHaveBeenCalled();
            expect(cancelled).toBeNull();
            expect(window.__HUMOCO_E2E_DIALOG_QUEUE__).toEqual([]);
        } finally {
            delete window.__HUMOCO_E2E_DIALOG_QUEUE__;
        }
    });

    it('isolates virtual E2E clipboard reads and writes from system clipboard plugins', async () => {
        window.__HUMOCO_E2E_CLIPBOARD__ = { enabled: true, text: '' };
        try {
            expect(await copyToClipboard('humoco://quick-contact?id=alice')).toBe(true);
            expect(await readFromClipboard()).toEqual({
                text: 'humoco://quick-contact?id=alice',
                error: false,
            });
        } finally {
            delete window.__HUMOCO_E2E_CLIPBOARD__;
        }
    });

    it('replaces unconsumed same-kind override entries cleanly when queue entries share kind', async () => {
        window.__HUMOCO_E2E_DIALOG_QUEUE__ = [
            { kind: 'save', path: '/tmp/humoco-sim/exchange/new.ask' },
            { kind: 'open', path: '/tmp/humoco-sim/exchange/latest.transfer' },
        ];
        try {
            vi.mocked(readFile).mockResolvedValueOnce(new Uint8Array([4, 5]));
            vi.mocked(writeFile).mockResolvedValueOnce(undefined);

            const opened = await openFileAsBytes();
            expect(opened?.path).toBe('/tmp/humoco-sim/exchange/latest.transfer');
            expect(window.__HUMOCO_E2E_DIALOG_QUEUE__).toEqual([
                { kind: 'save', path: '/tmp/humoco-sim/exchange/new.ask' },
            ]);

            const saved = await saveBytesToFile([7], { defaultFilename: 'fallback.ask' });
            expect(saved?.path).toBe('/tmp/humoco-sim/exchange/new.ask');
            expect(window.__HUMOCO_E2E_DIALOG_QUEUE__).toEqual([]);
        } finally {
            delete window.__HUMOCO_E2E_DIALOG_QUEUE__;
        }
    });

    it('maps raw OS / Tauri fs errors to localized error.file.* BackendError codes on read and write', async () => {
        expect(
            mapFileIoError(new Error('failed to open file at path: /missing (os error 2)'), 'read'),
        ).toEqual({
            code: 'error.file.notFound',
            message: 'failed to open file at path: /missing (os error 2)',
        });
        expect(
            mapFileIoError('Permission denied (EACCES)', 'write'),
        ).toEqual({
            code: 'error.file.permissionDenied',
            message: 'Permission denied (EACCES)',
        });
        expect(
            mapFileIoError(
                new Error('The system cannot find the path specified. (os error 3)'),
                'read',
            ),
        ).toEqual({
            code: 'error.file.notFound',
            message: 'The system cannot find the path specified. (os error 3)',
        });
        expect(
            mapFileIoError(new Error('Access is denied. (os error 5)'), 'write'),
        ).toEqual({
            code: 'error.file.permissionDenied',
            message: 'Access is denied. (os error 5)',
        });

        vi.mocked(open).mockResolvedValueOnce('/tmp/missing.hmcrec');
        vi.mocked(readFile).mockRejectedValueOnce(new Error('No such file or directory (os error 2)'));
        await expect(openFileAsBytes()).rejects.toMatchObject({
            code: 'error.file.notFound',
            message: 'No such file or directory (os error 2)',
        });

        vi.mocked(save).mockResolvedValueOnce('/tmp/readonly/out.hmc');
        vi.mocked(writeFile).mockRejectedValueOnce(new Error('Read-only file system'));
        await expect(saveBytesToFile([1, 2], { defaultFilename: 'out.hmc' })).rejects.toMatchObject({
            code: 'error.file.permissionDenied',
            message: 'Read-only file system',
        });

        vi.mocked(save).mockResolvedValueOnce('/tmp/disk-full.hmc');
        vi.mocked(writeFile).mockRejectedValueOnce(new Error('No space left on device'));
        await expect(saveBytesToFile([1, 2], { defaultFilename: 'disk-full.hmc' })).rejects.toMatchObject({
            code: 'error.file.writeFailed',
            message: 'No space left on device',
        });

        // Positive control: readable file returns bytes without throwing
        vi.mocked(open).mockResolvedValueOnce('/tmp/valid.hmcrec');
        vi.mocked(readFile).mockResolvedValueOnce(new Uint8Array([9, 8, 7]));
        await expect(openFileAsBytes()).resolves.toEqual({
            path: '/tmp/valid.hmcrec',
            bytes: [9, 8, 7],
        });
    });

    it('omits file extension filters on Android SAF open dialogs while preserving them on desktop', async () => {
        const filters = [{ name: 'HuMoCo Visitenkarte (.hmcard)', extensions: ['hmcard', 'json'] }];
        const originalUserAgentDescriptor = Object.getOwnPropertyDescriptor(
            window.navigator,
            'userAgent',
        );
        const setUserAgent = (ua: string) => {
            Object.defineProperty(window.navigator, 'userAgent', {
                value: ua,
                configurable: true,
            });
        };

        try {
            // Positive baseline (desktop Linux): filters are preserved cleanly
            setUserAgent('Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Chrome/131.0.0.0 Safari/537.36');
            vi.mocked(open).mockResolvedValueOnce('/home/alice/bob.hmcard');
            vi.mocked(readFile).mockResolvedValueOnce(new Uint8Array([1, 2]));
            await openFileAsBytes({ filters });
            expect(vi.mocked(open).mock.calls[0]?.[0]).toEqual({
                multiple: false,
                filters,
            });

            vi.mocked(open).mockResolvedValueOnce('/home/alice/bob.hmcard');
            await pickFileOrDirectoryPath({ filters });
            expect(vi.mocked(open).mock.calls[1]?.[0]).toEqual({
                multiple: false,
                filters,
            });

            // Android SAF: known extensions like .json cause PickActivity to grey out .hmcard; filters must be omitted
            setUserAgent(
                'Mozilla/5.0 (Linux; Android 10; BKL-L09) AppleWebKit/537.36 Mobile Safari/537.36',
            );
            vi.mocked(open).mockResolvedValueOnce('content://com.android.externalstorage/document/bob.hmcard');
            vi.mocked(readFile).mockResolvedValueOnce(new Uint8Array([3, 4]));
            await openFileAsBytes({ filters });
            const androidOpenBytesArgs = vi.mocked(open).mock.calls[2]?.[0];
            expect(androidOpenBytesArgs).toEqual({ multiple: false });
            expect('filters' in (androidOpenBytesArgs ?? {})).toBe(false);

            vi.mocked(open).mockResolvedValueOnce('content://com.android.externalstorage/document/alice.wot');
            await pickFileOrDirectoryPath({ filters });
            const androidPickArgs = vi.mocked(open).mock.calls[3]?.[0];
            expect(androidPickArgs).toEqual({ multiple: false });
            expect('filters' in (androidPickArgs ?? {})).toBe(false);
        } finally {
            if (originalUserAgentDescriptor) {
                Object.defineProperty(window.navigator, 'userAgent', originalUserAgentDescriptor);
            } else {
                Reflect.deleteProperty(window.navigator, 'userAgent');
            }
        }
    });
});
