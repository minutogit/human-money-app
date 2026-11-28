import { describe, it, expect, vi, beforeEach } from 'vitest';
import { open, save } from '@tauri-apps/plugin-dialog';
import { readFile, writeFile } from '@tauri-apps/plugin-fs';

vi.unmock('../settingsUtils');

import { canRevealInDir, openFileAsBytes, saveBytesToFile } from '../fileIo';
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
});
