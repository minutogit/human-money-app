import {
    AppConfigDto,
    AppState,
    Contact,
    PublicProfile,
    RecoveryProtectionStatusDto,
    VoucherSummary,
} from '../types';
import { normalizeGeoList } from './geoUtils';
import { profileService } from '../services/profileService';
import { settingsService } from '../services/settingsService';
import { recoveryService } from '../services/recoveryService';
import { contactService } from '../services/contactService';
import { voucherService } from '../services/voucherService';
import { marketService } from '../services/marketService';
import { authService } from '../services/authService';

export type SetupChecklistStepId =
    | 'backup'
    | 'recovery'
    | 'profileCard'
    | 'location'
    | 'contact'
    | 'voucher'
    | 'sync'
    | 'quickPin';

export type SetupChecklistTier = 'core' | 'extra';

export type SetupChecklistAction =
    | { kind: 'navigate'; target: AppState }
    | { kind: 'open_profile_editor' };

export interface SetupChecklistInput {
    profile?: PublicProfile | null;
    hasBackup: boolean;
    hasIdentityRecovery: boolean;
    hasQuickPin: boolean;
    contactsCount: number;
    hasRatedContact: boolean;
    hasVoucher: boolean;
    syncConnectedCount: number;
}

export interface SetupChecklistStep {
    id: SetupChecklistStepId;
    tier: SetupChecklistTier;
    titleKey: string;
    descKey: string;
    hintKey?: string;
    done: boolean;
    action: SetupChecklistAction;
}

export interface SetupChecklistEvaluation {
    steps: SetupChecklistStep[];
    coreSteps: SetupChecklistStep[];
    extraSteps: SetupChecklistStep[];
    completedCount: number;
    totalCount: number;
    coreCompletedCount: number;
    coreTotalCount: number;
    coreDone: boolean;
    allDone: boolean;
    dashboardPreviewSteps: SetupChecklistStep[];
}

/**
 * Level 0 ("Als Mensch bestätigt") is a valid trust rating, so presence must
 * be checked explicitly against null/undefined rather than truthiness.
 */
export function hasRatedContacts(contacts: ReadonlyArray<Pick<Contact, 'trustLevel'>>): boolean {
    return contacts.some((c) => c.trustLevel !== null && c.trustLevel !== undefined);
}

/**
 * Shared single source of truth for backup completion across Dashboard and SetupChecklistModal.
 */
export function deriveHasBackup(
    config?: AppConfigDto | null,
    protectionStatus?: RecoveryProtectionStatusDto | null,
): boolean {
    return Boolean(
        config?.lifecycle.lastBackupAt ||
            config?.lifecycle.lastSyncBackupAt ||
            config?.securityPolicy.backupSyncFolder ||
            protectionStatus?.hasVoucherBackup,
    );
}

/**
 * Shared single source of truth for voucher setup completion across Dashboard and SetupChecklistModal.
 */
export function deriveHasVoucher(
    summaries: ReadonlyArray<Pick<VoucherSummary, 'status'>>,
    balances: ReadonlyArray<unknown>,
): boolean {
    const activeOrIncompleteCount = summaries.filter(
        (v) => v.status === 'active' || v.status === 'incomplete',
    ).length;
    return activeOrIncompleteCount > 0 || balances.length > 0;
}

/**
 * Evaluates the 8-step setup checklist from current profile, security,
 * contact, voucher, and sync state.
 */
export function evaluateSetupChecklist(input: SetupChecklistInput): SetupChecklistEvaluation {
    const profile = input.profile;
    const hasProfileCardInfo = Boolean(
        profile?.firstName?.trim() ||
            profile?.lastName?.trim() ||
            profile?.organization?.trim(),
    );
    const hasLocation = normalizeGeoList(profile?.geo).length > 0;
    const hasContactAndRating = input.contactsCount > 0 && input.hasRatedContact;
    const contactNeedsRatingHint =
        input.contactsCount > 0 && !input.hasRatedContact
            ? 'dashboard.setupChecklist.contactNeedsRatingHint'
            : undefined;

    const steps: SetupChecklistStep[] = [
        {
            id: 'backup',
            tier: 'core',
            titleKey: 'dashboard.setupChecklist.stepBackupTitle',
            descKey: 'dashboard.setupChecklist.stepBackupDesc',
            done: Boolean(input.hasBackup),
            action: { kind: 'navigate', target: { view: 'settings', initialSection: 'backup' } },
        },
        {
            id: 'recovery',
            tier: 'core',
            titleKey: 'dashboard.setupChecklist.stepRecoveryTitle',
            descKey: 'dashboard.setupChecklist.stepRecoveryDesc',
            done: Boolean(input.hasIdentityRecovery),
            action: { kind: 'navigate', target: { view: 'settings', initialSection: 'security' } },
        },
        {
            id: 'profileCard',
            tier: 'core',
            titleKey: 'dashboard.setupChecklist.stepProfileCardTitle',
            descKey: 'dashboard.setupChecklist.stepProfileCardDesc',
            done: hasProfileCardInfo,
            action: { kind: 'open_profile_editor' },
        },
        {
            id: 'location',
            tier: 'core',
            titleKey: 'dashboard.setupChecklist.stepLocationTitle',
            descKey: 'dashboard.setupChecklist.stepLocationDesc',
            done: hasLocation,
            action: { kind: 'open_profile_editor' },
        },
        {
            id: 'contact',
            tier: 'core',
            titleKey: 'dashboard.setupChecklist.stepContactTitle',
            descKey: 'dashboard.setupChecklist.stepContactDesc',
            hintKey: contactNeedsRatingHint,
            done: hasContactAndRating,
            action: { kind: 'navigate', target: { view: 'address_book' } },
        },
        {
            id: 'voucher',
            tier: 'core',
            titleKey: 'dashboard.setupChecklist.stepVoucherTitle',
            descKey: 'dashboard.setupChecklist.stepVoucherDesc',
            done: Boolean(input.hasVoucher),
            action: { kind: 'navigate', target: { view: 'create_voucher' } },
        },
        {
            id: 'sync',
            tier: 'extra',
            titleKey: 'dashboard.setupChecklist.stepSyncTitle',
            descKey: 'dashboard.setupChecklist.stepSyncDesc',
            done: input.syncConnectedCount > 0,
            action: { kind: 'navigate', target: { view: 'settings', initialSection: 'sync' } },
        },
        {
            id: 'quickPin',
            tier: 'extra',
            titleKey: 'dashboard.setupChecklist.stepQuickPinTitle',
            descKey: 'dashboard.setupChecklist.stepQuickPinDesc',
            done: Boolean(input.hasQuickPin),
            action: { kind: 'navigate', target: { view: 'settings', initialSection: 'access' } },
        },
    ];

    const coreSteps = steps.filter((s) => s.tier === 'core');
    const extraSteps = steps.filter((s) => s.tier === 'extra');
    const coreCompletedCount = coreSteps.filter((s) => s.done).length;
    const completedCount = steps.filter((s) => s.done).length;
    const coreTotalCount = coreSteps.length;
    const totalCount = steps.length;
    const coreDone = coreCompletedCount === coreTotalCount;
    const allDone = completedCount === totalCount;

    const dashboardPreviewSteps = [
        ...coreSteps.filter((s) => !s.done),
        ...extraSteps.filter((s) => !s.done),
    ].slice(0, 3);

    return {
        steps,
        coreSteps,
        extraSteps,
        completedCount,
        totalCount,
        coreCompletedCount,
        coreTotalCount,
        coreDone,
        allDone,
        dashboardPreviewSteps,
    };
}

/**
 * Lazy loader used when opening the full SetupChecklistModal.
 * Uses profileService.getProfile() (Unlocked-only, zero secret lock / no QR generation)
 * and degrades gracefully per individual service call.
 */
export async function loadSetupChecklistInput(
    folderName?: string | null,
): Promise<SetupChecklistInput> {
    const [
        profile,
        config,
        protectionStatus,
        contacts,
        summaries,
        balances,
        syncOverview,
        pinStatus,
    ] = await Promise.all([
        typeof profileService?.getProfile === 'function'
            ? Promise.resolve(profileService.getProfile()).catch(() => null)
            : Promise.resolve(null),
        typeof settingsService?.getConfig === 'function'
            ? Promise.resolve(settingsService.getConfig()).catch(() => null)
            : Promise.resolve(null),
        typeof recoveryService?.getRecoveryProtectionStatus === 'function'
            ? Promise.resolve(recoveryService.getRecoveryProtectionStatus()).catch(() => null)
            : Promise.resolve(null),
        typeof contactService?.getContacts === 'function'
            ? Promise.resolve(contactService.getContacts()).catch(() => [])
            : Promise.resolve([]),
        typeof voucherService?.getSummaries === 'function'
            ? Promise.resolve(voucherService.getSummaries()).catch(() => [])
            : Promise.resolve([]),
        typeof voucherService?.getTotalBalanceByCurrency === 'function'
            ? Promise.resolve(voucherService.getTotalBalanceByCurrency()).catch(() => [])
            : Promise.resolve([]),
        typeof marketService?.getSyncOverviewStatus === 'function'
            ? Promise.resolve(marketService.getSyncOverviewStatus()).catch(() => null)
            : Promise.resolve(null),
        folderName && typeof authService?.getProfilePinStatus === 'function'
            ? Promise.resolve(authService.getProfilePinStatus(folderName)).catch(() => null)
            : Promise.resolve(null),
    ]);

    const safeContacts = Array.isArray(contacts) ? contacts : [];
    const safeSummaries = Array.isArray(summaries) ? summaries : [];
    const safeBalances = Array.isArray(balances) ? balances : [];

    const hasBackup = deriveHasBackup(config, protectionStatus);
    const hasVoucher = deriveHasVoucher(safeSummaries, safeBalances);

    return {
        profile: profile ?? null,
        hasBackup,
        hasIdentityRecovery: Boolean(protectionStatus?.hasIdentityRecovery),
        hasQuickPin: Boolean(pinStatus?.enabled),
        contactsCount: safeContacts.length,
        hasRatedContact: hasRatedContacts(safeContacts),
        hasVoucher,
        syncConnectedCount: syncOverview?.connectedCount || 0,
    };
}
