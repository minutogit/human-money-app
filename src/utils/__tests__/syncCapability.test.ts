import { describe, it, expect } from 'vitest';
import {
    hasContactPostSync,
    hasLocalPostSync,
    hasTransferSyncCapability,
} from '../syncCapability';
import type { AppConfigDto, Contact } from '../../types';

const baseConfig: AppConfigDto = {
    uiPreferences: {
        uiMode: 'simple',
        lastUsedDirectory: null,
        balanceViewMode: 'spendable',
        marketShowUnknown: true,
        maxStoredCards: 2000,
        marketSendCardOnPayment: false,
        marketSyncEnabled: true,
        shareMinLevel: 1,
        marketPollWifiOnly: false,
        wotShareViaSync: true,
        postAcceptFromContacts: true,
        mediaAutoLoadMaxHops: 2,
    },
    securityPolicy: {
        sessionTimeoutSeconds: 600,
        privacyDefault: 'ask',
        devModeUnlocked: false,
        autoBackupEnabled: false,
        syncBackupEnabled: false,
        backupSyncFolder: null,
        backupProtectionMode: null,
        marketSelectedSyncs: [],
        publicSyncs: [],
        disabledSyncUrls: [],
    },
    lifecycle: {
        pendingRestoreL2Reconciliation: false,
        backupDirty: false,
        lastBackupAt: null,
        lastSyncBackupAt: null,
    },
};

function makeContact(syncs: Contact['syncs']): Contact {
    return {
        did: 'did:key:z6MkpTHR8VNsBxYqzFoHqi1oMrY',
        profile: { id: 'did:key:z6MkpTHR8VNsBxYqzFoHqi1oMrY', firstName: 'Alice' },
        tags: [],
        addedAt: '2026-01-01T00:00:00.000Z',
        syncs,
    };
}

describe('syncCapability helpers', () => {
    it('returns true when user has own sync server even with empty public and selected syncs', () => {
        expect(hasLocalPostSync(baseConfig, true)).toBe(true);
        expect(hasTransferSyncCapability(baseConfig, null, true)).toBe(true);
    });

    it('rejects publicSyncs that are disabled, revoked, pending_auth, or omit post channel', () => {
        const ineligibleConfig: AppConfigDto = {
            ...baseConfig,
            securityPolicy: {
                ...baseConfig.securityPolicy,
                publicSyncs: [
                    {
                        writeUrl: 'https://card-only.example/',
                        readUrl: 'https://card-only.example/',
                        dropPub: 'dp1',
                        accessPubkey: 'ak1',
                        enabled: true,
                        authorizedChannels: ['card'],
                    },
                    {
                        writeUrl: 'https://revoked.example/',
                        readUrl: 'https://revoked.example/',
                        dropPub: 'dp2',
                        accessPubkey: 'ak2',
                        enabled: true,
                        status: 'revoked',
                        authorizedChannels: ['post'],
                    },
                    {
                        writeUrl: 'https://pending.example/',
                        readUrl: 'https://pending.example/',
                        dropPub: 'dp3',
                        accessPubkey: 'ak3',
                        enabled: true,
                        status: 'pending_auth',
                        authorizedChannels: [],
                    },
                    {
                        writeUrl: 'https://disabled.example/',
                        readUrl: 'https://disabled.example/',
                        dropPub: 'dp4',
                        accessPubkey: 'ak4',
                        enabled: false,
                        authorizedChannels: ['post'],
                    },
                ],
            },
        };

        expect(hasTransferSyncCapability(ineligibleConfig, null, false)).toBe(false);

        const activeConfig: AppConfigDto = {
            ...baseConfig,
            securityPolicy: {
                ...baseConfig.securityPolicy,
                publicSyncs: [
                    {
                        writeUrl: 'https://post-ok.example/',
                        readUrl: 'https://post-ok.example/',
                        dropPub: 'dp5',
                        accessPubkey: 'ak5',
                        enabled: true,
                        authorizedChannels: ['post'],
                    },
                ],
            },
        };

        expect(hasTransferSyncCapability(activeConfig, null, false)).toBe(true);
    });

    it('normalizes disabledSyncUrls and matches both writeUrl and readUrl', () => {
        const configWithDisabledUrl: AppConfigDto = {
            ...baseConfig,
            securityPolicy: {
                ...baseConfig.securityPolicy,
                disabledSyncUrls: ['  HTTPS://Sync.Example/  '],
                marketSelectedSyncs: [
                    {
                        writeUrl: 'https://sync.example',
                        readUrl: 'https://sync.example',
                        dropPub: 'dp',
                    },
                ],
            },
        };

        expect(hasTransferSyncCapability(configWithDisabledUrl, null, false)).toBe(false);
    });

    it('requires writable non-revoked endpoints for contact syncs too', () => {
        const readOnlyOrRevoked = makeContact([
            {
                writeUrl: '',
                readUrl: 'https://readonly.example',
                dropPub: 'dp1',
            },
            {
                writeUrl: 'https://revoked.example',
                readUrl: 'https://revoked.example',
                dropPub: 'dp2',
                status: 'revoked',
            },
        ]);
        expect(hasContactPostSync(readOnlyOrRevoked)).toBe(false);
        expect(hasTransferSyncCapability(baseConfig, readOnlyOrRevoked, false)).toBe(false);

        const writableContact = makeContact([
            {
                writeUrl: 'https://friend.example',
                readUrl: 'https://friend.example',
                dropPub: 'dp3',
            },
        ]);
        expect(hasContactPostSync(writableContact)).toBe(true);
        expect(hasTransferSyncCapability(baseConfig, writableContact, false)).toBe(true);
    });
});
