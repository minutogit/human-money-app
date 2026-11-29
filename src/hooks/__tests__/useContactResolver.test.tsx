import { renderHook, act, waitFor } from '@testing-library/react';
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest';
import { useContactResolver, invalidateContactResolverCache } from '../useContactResolver';
import { contactService } from '../../services/contactService';
import { marketService } from '../../services/marketService';
import { Contact } from '../../types';

vi.mock('../../services/contactService', () => ({
    contactService: {
        getContacts: vi.fn(),
    },
}));

vi.mock('../../services/marketService', () => ({
    marketService: {
        getKnownCardNames: vi.fn().mockResolvedValue([]),
    },
}));

const alice: Contact = {
    did: 'did:key:zAlice123456',
    profile: {
        id: 'did:key:zAlice123456',
        firstName: 'Alice',
        lastName: 'Wonder',
    },
    tags: [],
    addedAt: '2026-01-01T00:00:00.000Z',
};

const orgContact: Contact = {
    did: 'did:key:zOrg987654',
    profile: {
        id: 'did:key:zOrg987654',
        organization: 'Bakery Guild',
    },
    tags: [],
    addedAt: '2026-01-01T00:00:00.000Z',
};

const bob: Contact = {
    did: 'did:key:zBob654321',
    profile: {
        id: 'did:key:zBob654321',
        firstName: 'Bob',
        lastName: 'Builder',
    },
    tags: [],
    addedAt: '2026-01-02T00:00:00.000Z',
};

describe('useContactResolver', () => {
    beforeEach(() => {
        vi.clearAllMocks();
        invalidateContactResolverCache();
    });

    afterEach(() => {
        invalidateContactResolverCache();
    });

    it('resolves identities following the address book priority hierarchy', async () => {
        vi.mocked(contactService.getContacts).mockResolvedValue([alice, orgContact]);

        const { result } = renderHook(() => useContactResolver());

        await waitFor(() => {
            expect(result.current.isLoading).toBe(false);
        });

        expect(result.current.isKnownContact(alice.did)).toBe(true);
        expect(result.current.isKnownContact('did:key:unknown')).toBe(false);
        expect(result.current.isKnownContact(null)).toBe(false);

        // Address book wins over provided name
        expect(result.current.resolveIdentity(alice.did, 'Spoofed Name')).toBe('Alice Wonder');
        // Organization fallback in address book
        expect(result.current.resolveIdentity(orgContact.did)).toBe('Bakery Guild');
        // Unknown DID uses provided name unless Anonymous/empty, and hides raw did:key in Simple Mode
        expect(result.current.resolveIdentity('did:key:zOther123456', 'External User')).toBe('External User');
        expect(result.current.resolveIdentity('did:key:zOther123456', 'Anonymous')).toMatch(/Unknown person|Unbekannte Person/i);
        // Fallback when neither DID nor name is available
        expect(result.current.resolveIdentity(null, '  ')).toBe('Unknown Sender');
    });

    it('matches prefixed subaccount DIDs via canonical root, resolves CardStore names, and never leaks raw DIDs', async () => {
        const rootDid = 'did:key:z6MkpTHR8VNsBxYAAWHut2Geadd9jSwuBV8xRoAnwWsdvktH';
        const subDid = `shop:ab12@${rootDid}`;
        const cardDid = 'did:key:z6MkhaXGzCsKoDbKyW31111111111111111111111';
        vi.mocked(contactService.getContacts).mockResolvedValue([
            { ...alice, did: rootDid, profile: { ...alice.profile, id: rootDid } },
        ]);
        vi.mocked(marketService.getKnownCardNames).mockResolvedValue([
            {
                did: `cafe:cd34@${cardDid}`,
                canonicalDid: cardDid,
                displayName: 'Cafe Card',
                pictureUrl: null,
                activeAdsCount: 1,
            },
        ]);

        const { result } = renderHook(() => useContactResolver());

        await waitFor(() => {
            expect(result.current.isLoading).toBe(false);
        });

        expect(result.current.isKnownContact(subDid)).toBe(true);
        expect(result.current.resolveIdentity(subDid)).toBe('Alice Wonder');
        expect(result.current.resolveIdentity(cardDid, 'Anonymous')).toBe('Cafe Card');
        expect(result.current.resolveIdentity('did:key:z6MkUnrelated11111111111111111111111111', 'Anonymous')).toMatch(/Unknown person|Unbekannte Person/i);
    });

    it('deduplicates concurrent fetches and shares cached contacts across mounted hooks', async () => {
        let resolveFetch!: (contacts: Contact[]) => void;
        vi.mocked(contactService.getContacts).mockImplementation(
            () =>
                new Promise<Contact[]>((resolve) => {
                    resolveFetch = resolve;
                })
        );

        const hookA = renderHook(() => useContactResolver());
        const hookB = renderHook(() => useContactResolver());

        expect(contactService.getContacts).toHaveBeenCalledTimes(1);

        await act(async () => {
            resolveFetch([alice]);
        });

        await waitFor(() => {
            expect(hookA.result.current.isLoading).toBe(false);
            expect(hookB.result.current.isLoading).toBe(false);
        });

        expect(hookA.result.current.resolveIdentity(alice.did)).toBe('Alice Wonder');
        expect(hookB.result.current.resolveIdentity(alice.did)).toBe('Alice Wonder');

        // Sequential mount within TTL uses cache without another IPC call
        const hookC = renderHook(() => useContactResolver());
        expect(hookC.result.current.isLoading).toBe(false);
        expect(hookC.result.current.resolveIdentity(alice.did)).toBe('Alice Wonder');
        expect(contactService.getContacts).toHaveBeenCalledTimes(1);
    });

    it('forces a fresh fetch on refresh() and updates all mounted subscribers', async () => {
        vi.mocked(contactService.getContacts)
            .mockResolvedValueOnce([alice])
            .mockResolvedValueOnce([alice, bob]);

        const hookA = renderHook(() => useContactResolver());
        const hookB = renderHook(() => useContactResolver());

        await waitFor(() => {
            expect(hookA.result.current.isLoading).toBe(false);
        });

        expect(hookB.result.current.isKnownContact(bob.did)).toBe(false);

        await act(async () => {
            await hookA.result.current.refresh();
        });

        expect(contactService.getContacts).toHaveBeenCalledTimes(2);
        expect(hookA.result.current.isKnownContact(bob.did)).toBe(true);
        expect(hookB.result.current.isKnownContact(bob.did)).toBe(true);
    });

    it('refreshes on humoco:contacts-updated and clears on humoco:session-locked', async () => {
        vi.mocked(contactService.getContacts)
            .mockResolvedValueOnce([alice])
            .mockResolvedValueOnce([alice, bob]);

        const { result } = renderHook(() => useContactResolver());

        await waitFor(() => {
            expect(result.current.isLoading).toBe(false);
        });
        expect(result.current.isKnownContact(bob.did)).toBe(false);

        act(() => {
            window.dispatchEvent(new CustomEvent('humoco:contacts-updated'));
        });

        await waitFor(() => {
            expect(result.current.isKnownContact(bob.did)).toBe(true);
        });
        expect(contactService.getContacts).toHaveBeenCalledTimes(2);

        act(() => {
            window.dispatchEvent(new CustomEvent('humoco:session-locked'));
        });

        expect(result.current.contacts).toEqual([]);
        expect(result.current.isKnownContact(alice.did)).toBe(false);
    });

    it('recovers cleanly after a fetch rejection and refetches after TTL expiry', async () => {
        const consoleErrSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
        const nowSpy = vi.spyOn(Date, 'now').mockReturnValue(10_000);
        try {
            vi.mocked(contactService.getContacts)
                .mockRejectedValueOnce(new Error('IPC down'))
                .mockResolvedValueOnce([alice])
                .mockResolvedValueOnce([alice, bob]);

            const firstHook = renderHook(() => useContactResolver());
            await waitFor(() => {
                expect(firstHook.result.current.isLoading).toBe(false);
            });
            expect(firstHook.result.current.contacts).toEqual([]);
            firstHook.unmount();

            // Retry mounts must NOT stick to a rejected inFlightFetch promise
            const secondHook = renderHook(() => useContactResolver());
            await waitFor(() => {
                expect(secondHook.result.current.isLoading).toBe(false);
            });
            expect(contactService.getContacts).toHaveBeenCalledTimes(2);
            expect(secondHook.result.current.resolveIdentity(alice.did)).toBe('Alice Wonder');
            secondHook.unmount();

            // Within 2000ms TTL: uses cached snapshot
            nowSpy.mockReturnValue(11_000);
            const cachedHook = renderHook(() => useContactResolver());
            expect(cachedHook.result.current.isLoading).toBe(false);
            expect(contactService.getContacts).toHaveBeenCalledTimes(2);
            cachedHook.unmount();

            // After >= 2000ms TTL: serves stale snapshot immediately on mount and refreshes in background
            nowSpy.mockReturnValue(12_001);
            const expiredHook = renderHook(() => useContactResolver());
            expect(expiredHook.result.current.resolveIdentity(alice.did)).toBe('Alice Wonder');
            expect(expiredHook.result.current.isLoading).toBe(false);
            await waitFor(() => {
                expect(expiredHook.result.current.isKnownContact(bob.did)).toBe(true);
            });
            expect(contactService.getContacts).toHaveBeenCalledTimes(3);
        } finally {
            nowSpy.mockRestore();
            consoleErrSpy.mockRestore();
        }
    });

    it('retains stale resolved contacts across CONTACTS_UPDATED refresh while IPC is in flight', async () => {
        let resolveRefresh: (value: Contact[]) => void = () => {};
        const deferredRefresh = new Promise<Contact[]>((res) => {
            resolveRefresh = res;
        });
        vi.mocked(contactService.getContacts)
            .mockResolvedValueOnce([alice])
            .mockReturnValueOnce(deferredRefresh);

        const firstHook = renderHook(() => useContactResolver());
        await waitFor(() => {
            expect(firstHook.result.current.resolveIdentity(alice.did)).toBe('Alice Wonder');
        });

        act(() => {
            window.dispatchEvent(new CustomEvent('humoco:contacts-updated'));
        });

        // Newly mounted view (like TransferSuccessView) must NOT fall back to Unknown person while refresh is pending
        const secondHook = renderHook(() => useContactResolver());
        expect(secondHook.result.current.resolveIdentity(alice.did)).toBe('Alice Wonder');

        await act(async () => {
            resolveRefresh([alice, bob]);
            await deferredRefresh;
        });

        await waitFor(() => {
            expect(secondHook.result.current.isKnownContact(bob.did)).toBe(true);
        });
    });

    it('drops stale in-flight fetches invalidated via markCacheStale when 0 subscribers are mounted', async () => {
        let resolveStaleFetch!: (value: Contact[]) => void;
        const stalePromise = new Promise<Contact[]>((res) => {
            resolveStaleFetch = res;
        });

        vi.mocked(contactService.getContacts)
            .mockReturnValueOnce(stalePromise)
            .mockResolvedValueOnce([alice, bob]);

        const firstMount = renderHook(() => useContactResolver());
        expect(contactService.getContacts).toHaveBeenCalledTimes(1);

        // Unmount before the in-flight fetch finishes (subscribers.size becomes 0).
        firstMount.unmount();

        // Dispatch mutation event while 0 subscribers are active: marks cache stale and bumps cacheEpoch.
        act(() => {
            window.dispatchEvent(new CustomEvent('humoco:contacts-updated'));
        });

        // Stale pre-mutation fetch resolves afterward: must NOT populate cachedSnapshot/cachedAt.
        await act(async () => {
            resolveStaleFetch([alice]);
            await stalePromise;
        });

        // Newly mounted view must issue a fresh IPC fetch rather than serving the stale snapshot.
        const nextMount = renderHook(() => useContactResolver());
        await waitFor(() => {
            expect(contactService.getContacts).toHaveBeenCalledTimes(2);
            expect(nextMount.result.current.isKnownContact(bob.did)).toBe(true);
        });
    });
});
