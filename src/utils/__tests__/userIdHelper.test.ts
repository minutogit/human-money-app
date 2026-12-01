import { describe, it, expect } from 'vitest';
import {
    extractDisplayName,
    truncateUserId,
    suggestFilename,
    buildTransferFilename,
    extractCanonicalDid,
    extractUserIdPrefix,
    isExactSameUserId,
    isSameRootIdentity,
} from '../userIdHelper';

describe('userIdHelper', () => {
    const saiId = 'alice:abc123@did:key:z6MkpTHR8VNsBxYqzFoHqi1oMrY';
    const rootId = 'did:key:z6MkpTHR8VNsBxYqzFoHqi1oMrY';

    describe('extractDisplayName', () => {
        it('extracts name from SAI ID', () => {
            expect(extractDisplayName(saiId)).toBe('alice');
        });

        it('extracts start of key from root ID', () => {
            expect(extractDisplayName(rootId)).toBe('z6MkpTHR');
        });

        it('returns placeholder for empty ID', () => {
            expect(extractDisplayName('')).toBe('Unknown');
        });
    });

    describe('truncateUserId', () => {
        it('truncates SAI ID correctly', () => {
            // key is 'did:key:z6MkpTHR8VNsBxYqzFoHqi1oMrY', first 12 after did:key: is 'z6MkpTHR8VNs', last 5 is '1oMrY'
            expect(truncateUserId(saiId)).toBe('alice:abc123@did:key:z6MkpTHR8VNs...1oMrY');
        });

        it('truncates root ID correctly', () => {
            // key part 'z6MkpTHR8VNsBxYqzFoHqi1oMrY', start 20 is 'z6MkpTHR8VNsBxYqzFoH', last 5 is '1oMrY'
            expect(truncateUserId(rootId)).toBe('did:key:z6MkpTHR8VNsBxYqzFoH...1oMrY');
        });
    });

    describe('suggestFilename', () => {
        it('suggests name from SAI ID', () => {
            expect(suggestFilename(saiId)).toBe('alice');
        });

        it('suggests key part from root ID', () => {
            expect(suggestFilename(rootId)).toBe('z6MkpTHR');
        });

        it('returns fallback for empty ID', () => {
            expect(suggestFilename('')).toBe('transfer');
        });
    });

    describe('identity comparison helpers', () => {
        const ladenId = 'laden:xyz789@did:key:z6MkpTHR8VNsBxYqzFoHqi1oMrY';
        const bobId = 'did:key:z6MkOtherPerson123456789';

        it('extractCanonicalDid strips subaccount prefix', () => {
            expect(extractCanonicalDid(saiId)).toBe(rootId);
            expect(extractCanonicalDid(rootId)).toBe(rootId);
            expect(extractCanonicalDid('')).toBe('');
        });

        it('extractUserIdPrefix returns prefix for SAI IDs and null for root DIDs', () => {
            expect(extractUserIdPrefix(saiId)).toBe('alice');
            expect(extractUserIdPrefix(ladenId)).toBe('laden');
            expect(extractUserIdPrefix(rootId)).toBeNull();
            expect(extractUserIdPrefix('')).toBeNull();
        });

        it('isExactSameUserId matches exact trimmed IDs including prefix', () => {
            expect(isExactSameUserId(saiId, ` ${saiId} `)).toBe(true);
            expect(isExactSameUserId(saiId, ladenId)).toBe(false);
            expect(isExactSameUserId(saiId, rootId)).toBe(false);
            expect(isExactSameUserId('', '')).toBe(false);
        });

        it('isSameRootIdentity detects own root and sibling subaccounts', () => {
            expect(isSameRootIdentity(saiId, rootId)).toBe(true);
            expect(isSameRootIdentity(saiId, ladenId)).toBe(true);
            expect(isSameRootIdentity(saiId, bobId)).toBe(false);
            expect(isSameRootIdentity('not-a-did', 'not-a-did')).toBe(false);
        });

        it('suggestFilename sanitizes path traversal and unsupported characters from prefixes', () => {
            expect(suggestFilename(`../evil/dir:chk@${rootId}`)).toBe('___evil_dir');
            expect(suggestFilename(`@${rootId}`)).toBe('z6MkpTHR');
            expect(suggestFilename('plain-no-did')).toBe('transfer');
        });

        it('handles empty, short DID, and non-DID inputs in truncateUserId and extractDisplayName', () => {
            const shortRoot = 'did:key:zShort12345';
            const shortSai = 'alice:chk@did:key:zShort12345';

            expect(truncateUserId('')).toBe('');
            expect(truncateUserId(shortRoot)).toBe(shortRoot);
            expect(truncateUserId(shortSai)).toBe(shortSai);
            expect(truncateUserId('abcdefghijklmnopqrstuvwxyz')).toBe('abcdefghij...uvwxyz');
            expect(extractDisplayName('plain-label')).toBe('plain-label');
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
            const fallback = buildTransferFilename(saiId, 'not-a-date', null);
            expect(fallback).toMatch(/^alice_\d{8}_\d{6}\.transfer$/);
        });
    });
});
