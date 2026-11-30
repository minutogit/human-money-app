// src/utils/walletSyncAlert.ts
import type { TFunction } from 'i18next';
import type { FrontendLifecycleStateDto, WalletSyncAlert } from '../types';

export interface WalletSyncAlertSummary {
    isCriticalLock: boolean;
    isForkDetected: boolean;
    isStaleLocalBackup: boolean;
    needsL2Reconcile: boolean;
    isSpendBlocked: boolean;
    title: string;
    description: string;
    statusChipLabel: string;
}

export function isForkOrStaleAlert(alert?: WalletSyncAlert | null): boolean {
    return alert?.kind === 'fork_detected' || alert?.kind === 'stale_local_backup';
}

export function evaluateWalletSyncAlert(
    lifecycle: FrontendLifecycleStateDto | null | undefined,
    t: TFunction,
): WalletSyncAlertSummary {
    const alert = lifecycle?.walletSyncAlert ?? null;
    const isForkDetected = alert?.kind === 'fork_detected';
    const isStaleLocalBackup = alert?.kind === 'stale_local_backup';
    const isCriticalLock = isForkDetected || isStaleLocalBackup;
    const pendingReconcile = Boolean(lifecycle?.pendingRestoreL2Reconciliation);
    const needsL2Reconcile = !isForkDetected && (pendingReconcile || isStaleLocalBackup);
    const isSpendBlocked = pendingReconcile || isCriticalLock;

    let title = '';
    let description = '';
    let statusChipLabel = '';

    if (isForkDetected) {
        title = t(
            'dashboard.syncAlertForkTitle',
            'Abweichender Synchronisationsstand erkannt',
        );
        description = t('dashboard.syncAlertForkDesc', {
            url: alert?.mirrorWriteUrl ?? '',
        });
        statusChipLabel = t(
            'statusChip.forkDetected',
            'Profilstand abgewichen – Wiederherstellung nötig',
        );
    } else if (isStaleLocalBackup) {
        title = t(
            'dashboard.syncAlertStaleTitle',
            'Veralteter Profilstand erkannt',
        );
        description = t('dashboard.syncAlertStaleDesc', {
            url: alert?.mirrorWriteUrl ?? '',
        });
        statusChipLabel = t(
            'statusChip.staleBackup',
            'Veralteter Profilstand – Sicherung oder Abgleich nötig',
        );
    } else if (pendingReconcile) {
        title = t(
            'transfer.pendingL2ReconciliationTitle',
            'Online-Sicherheitsabgleich erforderlich',
        );
        description = t(
            'transfer.pendingL2ReconciliationBlocked',
            'Ausgaben sind vorübergehend gesperrt, bis der Online-Sicherheitsabgleich durchgeführt wurde.',
        );
    }

    return {
        isCriticalLock,
        isForkDetected,
        isStaleLocalBackup,
        needsL2Reconcile,
        isSpendBlocked,
        title,
        description,
        statusChipLabel,
    };
}
