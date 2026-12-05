import { describe, it, expect } from 'vitest';
import {
    extractDisplayName,
    truncateUserId,
    suggestFilename,
    buildTransferFilename,
    isExactSameUserId,
    isSameIdentity,
} from '../userIdHelper';

describe('userIdHelper', () => {
    const rootId = 'did:key:z6MkpTHR8VNsBxYqzFoHqi1oMrY';

    describe('extractDisplayName', () => {
        it('extracts start of key from root ID', () => {
            expect(extractDisplayName(rootId)).toBe('z6MkpTHR');
        });

        it('returns placeholder for empty ID', () => {
            expect(extractDisplayName('')).toBe('Unknown');
        });

        it('returns trimmed plain label when non-DID', () => {
            expect(extractDisplayName('plain-label')).toBe('plain-label');
        });
    });

    describe('truncateUserId', () => {
        it('truncates root ID correctly', () => {
            expect(truncateUserId(rootId)).toBe('did:key:z6MkpTHR8VNsBxYqzFoH...1oMrY');
        });

        it('handles empty, short DID, and non-DID inputs', () => {
            const shortRoot = 'did:key:zShort12345';

            expect(truncateUserId('')).toBe('');
            expect(truncateUserId(shortRoot)).toBe(shortRoot);
            expect(truncateUserId('abcdefghijklmnopqrstuvwxyz')).toBe('abcdefghij...uvwxyz');
        });
    });

    describe('suggestFilename', () => {
        it('suggests key part from root ID', () => {
            expect(suggestFilename(rootId)).toBe('z6MkpTHR');
        });

        it('returns fallback for empty or non-DID input', () => {
            expect(suggestFilename('')).toBe('transfer');
            expect(suggestFilename('plain-no-did')).toBe('transfer');
        });
    });

    describe('identity comparison helpers', () => {
        const bobId = 'did:key:z6MkOtherPerson123456789';

        it('isExactSameUserId matches exact trimmed IDs', () => {
            expect(isExactSameUserId(rootId, ` ${rootId} `)).toBe(true);
            expect(isExactSameUserId(rootId, bobId)).toBe(false);
            expect(isExactSameUserId('', '')).toBe(false);
        });

        it('isSameIdentity matches identical canonical DIDs case-insensitively on did:key prefix only', () => {
            expect(isSameIdentity(rootId, rootId)).toBe(true);
            expect(isSameIdentity(rootId, bobId)).toBe(false);
            expect(isSameIdentity('', rootId)).toBe(false);
            expect(isSameIdentity('alice:abc@did:key:z6MkpTHR8VNsBxYqzFoHqi1oMrY', rootId)).toBe(false);
        });
    });

    describe('buildTransferFilename', () => {
        it('disambiguates transfers within the same minute using seconds and short bundleId suffix', () => {
            const first = buildTransferFilename(rootId, '2026-12-01T07:15:04.000Z', 'bundle11aa22');
            const second = buildTransferFilename(rootId, '2026-12-01T07:15:39.000Z', 'bundle99zz88');
            const sameSecondDiffBundle = buildTransferFilename(rootId, '2026-12-01T07:15:04.000Z', 'xyz987654');

            expect(first).toBe('z6MkpTHR_20261201_071504_bundle.transfer');
            expect(second).toBe('z6MkpTHR_20261201_071539_bundle.transfer');
            expect(sameSecondDiffBundle).toBe('z6MkpTHR_20261201_071504_xyz987.transfer');
            expect(first).not.toBe(sameSecondDiffBundle);
        });

        it('falls back cleanly when bundleId is absent or timestamp is invalid', () => {
            const fallback = buildTransferFilename(rootId, 'not-a-date', null);
            expect(fallback).toMatch(/^z6MkpTHR_\d{8}_\d{6}\.transfer$/);
        });
    });
});
