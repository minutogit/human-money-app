import { describe, it, expect, vi, beforeEach } from 'vitest';
import {
    deriveHasBackup,
    deriveHasVoucher,
    evaluateSetupChecklist,
    hasRatedContacts,
    loadSetupChecklistInput,
    SetupChecklistInput,
} from '../setupChecklist';
import { profileService } from '../../services/profileService';
import { settingsService } from '../../services/settingsService';
import { recoveryService } from '../../services/recoveryService';
import { contactService } from '../../services/contactService';
import { voucherService } from '../../services/voucherService';
import { marketService } from '../../services/marketService';
import { authService } from '../../services/authService';

vi.mock('../../services/profileService', () => ({
    profileService: {
        getProfile: vi.fn(),
    },
}));
vi.mock('../../services/settingsService', () => ({
    settingsService: {
        getConfig: vi.fn(),
    },
}));
vi.mock('../../services/recoveryService', () => ({
    recoveryService: {
        getRecoveryProtectionStatus: vi.fn(),
    },
}));
vi.mock('../../services/contactService', () => ({
    contactService: {
        getContacts: vi.fn(),
    },
}));
vi.mock('../../services/voucherService', () => ({
    voucherService: {
        getSummaries: vi.fn(),
        getTotalBalanceByCurrency: vi.fn(),
    },
}));
vi.mock('../../services/marketService', () => ({
    marketService: {
        getSyncOverviewStatus: vi.fn(),
        getMyMarketProfile: vi.fn(),
    },
}));
vi.mock('../../services/authService', () => ({
    authService: {
        getProfilePinStatus: vi.fn(),
    },
}));

import type { AppConfigDto, VoucherSummary } from '../../types';

const BASE_UI_PREFS: AppConfigDto['uiPreferences'] = {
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
};

function makeVoucherSummary(status: VoucherSummary['status']): VoucherSummary {
    return {
        localInstanceId: `inst-${status}`,
        creatorId: 'did:key:alice',
        currentAmount: '100',
        unit: 'MIN',
        displayCurrency: 'Minuto',
        displayStandardName: 'Minuto',
        rawStandardName: 'Minuto',
        voucherStandardUuid: 'uuid-min',
        status,
        isTestVoucher: false,
        validUntil: '2027-01-01T00:00:00Z',
        description: 'Test',
        transactionCount: 1,
        signaturesCount: 1,
        hasCollateral: false,
        allowPartialTransfers: true,
    };
}

const BASE_EMPTY: SetupChecklistInput = {
    profile: null,
    hasBackup: false,
    hasIdentityRecovery: false,
    hasQuickPin: false,
    contactsCount: 0,
    hasRatedContact: false,
    hasVoucher: false,
    syncConnectedCount: 0,
};

const ALL_CORE_DONE: SetupChecklistInput = {
    profile: {
        id: 'did:key:alice',
        firstName: 'Alice',
        geo: ['48.13:11.58:20'],
    },
    hasBackup: true,
    hasIdentityRecovery: true,
    hasQuickPin: false,
    contactsCount: 1,
    hasRatedContact: true,
    hasVoucher: true,
    syncConnectedCount: 0,
};

describe('setupChecklist evaluation', () => {
    beforeEach(() => {
        vi.clearAllMocks();
    });

    it('evaluates profileCard as done for firstName, lastName, or organization, and false when blank', () => {
        expect(
            evaluateSetupChecklist(BASE_EMPTY).steps.find((s) => s.id === 'profileCard')?.done,
        ).toBe(false);
        expect(
            evaluateSetupChecklist({
                ...BASE_EMPTY,
                profile: { id: 'did:key:a', firstName: '   ' },
            }).steps.find((s) => s.id === 'profileCard')?.done,
        ).toBe(false);
        expect(
            evaluateSetupChecklist({
                ...BASE_EMPTY,
                profile: { id: 'did:key:a', lastName: 'Muster' },
            }).steps.find((s) => s.id === 'profileCard')?.done,
        ).toBe(true);
        expect(
            evaluateSetupChecklist({
                ...BASE_EMPTY,
                profile: { id: 'did:key:a', organization: 'Bäckerei' },
            }).steps.find((s) => s.id === 'profileCard')?.done,
        ).toBe(true);
    });

    it('evaluates location strictly via valid geo entries and ignores city-only address text', () => {
        const cityOnly = evaluateSetupChecklist({
            ...BASE_EMPTY,
            profile: {
                id: 'did:key:a',
                address: { city: 'München' },
                geo: ['invalid-geo'],
            },
        });
        expect(cityOnly.steps.find((s) => s.id === 'location')?.done).toBe(false);

        const validGeo = evaluateSetupChecklist({
            ...BASE_EMPTY,
            profile: {
                id: 'did:key:a',
                geo: ['48.13:11.58:20'],
            },
        });
        expect(validGeo.steps.find((s) => s.id === 'location')?.done).toBe(true);
    });

    it('treats trustLevel 0 as a valid contact rating and sets hint when unrated contact exists', () => {
        expect(hasRatedContacts([{ trustLevel: 0 }])).toBe(true);
        expect(hasRatedContacts([{ trustLevel: null }, { trustLevel: undefined }])).toBe(false);

        const unratedEval = evaluateSetupChecklist({
            ...BASE_EMPTY,
            contactsCount: 1,
            hasRatedContact: false,
        });
        const unratedStep = unratedEval.steps.find((s) => s.id === 'contact');
        expect(unratedStep?.done).toBe(false);
        expect(unratedStep?.hintKey).toBe('dashboard.setupChecklist.contactNeedsRatingHint');

        const ratedEval = evaluateSetupChecklist({
            ...BASE_EMPTY,
            contactsCount: 1,
            hasRatedContact: true,
        });
        const ratedStep = ratedEval.steps.find((s) => s.id === 'contact');
        expect(ratedStep?.done).toBe(true);
        expect(ratedStep?.hintKey).toBeUndefined();
    });

    it('distinguishes coreDone (6/6) from allDone (8/8) and prioritizes core items in 3-step preview', () => {
        const coreOnly = evaluateSetupChecklist(ALL_CORE_DONE);
        expect(coreOnly.coreCompletedCount).toBe(6);
        expect(coreOnly.coreTotalCount).toBe(6);
        expect(coreOnly.coreDone).toBe(true);
        expect(coreOnly.completedCount).toBe(6);
        expect(coreOnly.totalCount).toBe(8);
        expect(coreOnly.allDone).toBe(false);
        expect(coreOnly.dashboardPreviewSteps.map((s) => s.id)).toEqual(['sync', 'quickPin']);

        const full = evaluateSetupChecklist({
            ...ALL_CORE_DONE,
            syncConnectedCount: 1,
            hasQuickPin: true,
        });
        expect(full.coreDone).toBe(true);
        expect(full.allDone).toBe(true);
        expect(full.completedCount).toBe(8);
        expect(full.dashboardPreviewSteps).toEqual([]);

        const fresh = evaluateSetupChecklist(BASE_EMPTY);
        expect(fresh.dashboardPreviewSteps.map((s) => s.id)).toEqual([
            'backup',
            'recovery',
            'profileCard',
        ]);
    });

    it('loads checklist input via profileService.getProfile (never getMyMarketProfile) and degrades safely on partial failures', async () => {
        vi.mocked(profileService.getProfile).mockResolvedValue({
            id: 'did:key:alice',
            firstName: 'Alice',
            geo: ['48.13:11.58:20'],
        });
        vi.mocked(settingsService.getConfig).mockRejectedValue(new Error('config locked'));
        vi.mocked(recoveryService.getRecoveryProtectionStatus).mockResolvedValue({
            hasVoucher: false,
            confirmedGuardiansCount: 0,
            requiredThreshold: 0,
            guardians: [],
            emergencySheetConfirmedAt: 1700000000,
            hasIdentityRecovery: true,
            syncBackupCount: 0,
            hasSyncBackup: false,
            hasLocalBackup: false,
            hasVoucherBackup: true,
            guardianWards: [],
        });
        vi.mocked(contactService.getContacts).mockResolvedValue([
            {
                did: 'did:key:bob',
                profile: { id: 'did:key:bob', firstName: 'Bob' },
                tags: [],
                addedAt: '2026-01-01T00:00:00Z',
                trustLevel: 0,
            },
        ]);
        vi.mocked(voucherService.getSummaries).mockRejectedValue(new Error('summary error'));
        vi.mocked(voucherService.getTotalBalanceByCurrency).mockResolvedValue([]);
        vi.mocked(marketService.getSyncOverviewStatus).mockResolvedValue({
            connectedCount: 2,
            pendingCount: 0,
            friendSyncs: 1,
            publicSyncs: 1,
            hasOwnSync: true,
            lastSyncAt: 1700000000,
        });
        vi.mocked(authService.getProfilePinStatus).mockResolvedValue({
            enabled: true,
            scope: 'dailyPay',
            failedAttempts: 0,
            maxAttempts: 5,
            remainingAttempts: 5,
        });

        const loaded = await loadSetupChecklistInput('profile_alice');

        expect(profileService.getProfile).toHaveBeenCalledTimes(1);
        expect(marketService.getMyMarketProfile).not.toHaveBeenCalled();
        expect(loaded).toEqual({
            profile: {
                id: 'did:key:alice',
                firstName: 'Alice',
                geo: ['48.13:11.58:20'],
            },
            hasBackup: true,
            hasIdentityRecovery: true,
            hasQuickPin: true,
            contactsCount: 1,
            hasRatedContact: true,
            hasVoucher: false,
            syncConnectedCount: 2,
        });
    });

    it('derives hasBackup and hasVoucher consistently for config, summaries, and balances', async () => {
        expect(deriveHasBackup(null, null)).toBe(false);
        expect(
            deriveHasBackup(
                {
                    uiPreferences: BASE_UI_PREFS,
                    securityPolicy: {
                        sessionTimeoutSeconds: 600,
                        privacyDefault: 'ask',
                        devModeUnlocked: false,
                        autoBackupEnabled: false,
                        syncBackupEnabled: false,
                        backupSyncFolder: null,
                        marketSelectedSyncs: [],
                        publicSyncs: [],
                    },
                    lifecycle: {
                        pendingRestoreL2Reconciliation: false,
                        backupDirty: false,
                        lastSyncBackupAt: '2026-11-30T10:00:00Z',
                    },
                },
                null,
            ),
        ).toBe(true);
        expect(
            deriveHasBackup(
                {
                    uiPreferences: BASE_UI_PREFS,
                    securityPolicy: {
                        sessionTimeoutSeconds: 600,
                        privacyDefault: 'ask',
                        devModeUnlocked: false,
                        autoBackupEnabled: true,
                        syncBackupEnabled: false,
                        backupSyncFolder: '/backups',
                        marketSelectedSyncs: [],
                        publicSyncs: [],
                    },
                    lifecycle: {
                        pendingRestoreL2Reconciliation: false,
                        backupDirty: false,
                    },
                },
                null,
            ),
        ).toBe(true);

        expect(deriveHasVoucher([{ status: 'archived' }], [])).toBe(false);
        expect(deriveHasVoucher([{ status: 'incomplete' }], [])).toBe(true);
        expect(deriveHasVoucher([], [{ unit: 'MIN' }])).toBe(true);

        vi.mocked(profileService.getProfile).mockResolvedValue({ id: 'did:key:alice' });
        vi.mocked(settingsService.getConfig).mockResolvedValue({
            uiPreferences: BASE_UI_PREFS,
            securityPolicy: {
                sessionTimeoutSeconds: 600,
                privacyDefault: 'ask',
                devModeUnlocked: false,
                autoBackupEnabled: false,
                syncBackupEnabled: false,
                backupSyncFolder: '/sync-backup',
                marketSelectedSyncs: [],
                publicSyncs: [],
            },
            lifecycle: {
                pendingRestoreL2Reconciliation: false,
                backupDirty: false,
            },
        });
        vi.mocked(recoveryService.getRecoveryProtectionStatus).mockRejectedValue(
            new Error('no recovery status'),
        );
        vi.mocked(contactService.getContacts).mockResolvedValue([]);
        vi.mocked(voucherService.getSummaries).mockResolvedValue([
            makeVoucherSummary('archived'),
            makeVoucherSummary('incomplete'),
        ]);
        vi.mocked(voucherService.getTotalBalanceByCurrency).mockResolvedValue([]);
        vi.mocked(marketService.getSyncOverviewStatus).mockResolvedValue({
            connectedCount: 0,
            pendingCount: 0,
            friendSyncs: 0,
            publicSyncs: 0,
            hasOwnSync: false,
            lastSyncAt: null,
        });

        const loaded = await loadSetupChecklistInput(null);
        expect(loaded.hasBackup).toBe(true);
        expect(loaded.hasVoucher).toBe(true);
        expect(loaded.hasQuickPin).toBe(false);
    });
});
