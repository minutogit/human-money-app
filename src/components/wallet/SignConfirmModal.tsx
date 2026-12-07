import React from 'react';
import { useTranslation } from 'react-i18next';
import { ConfirmationModal } from '../ui/ConfirmationModal';
import {
    ConfirmSummaryCallout,
    ConfirmSummaryList,
    ConfirmSummaryRow,
} from '../ui/ConfirmSummary';

export type SignConfirmMode = 'sign' | 'trustAndSign';

export interface SignConfirmSnapshot {
    mode: SignConfirmMode;
    roleLabel: string;
    carriesLiability: boolean;
    creatorName: string;
    formattedAmount: string;
    currency: string;
    validUntilLabel?: string | null;
    untrustedServicesCount: number;
}

interface SignConfirmModalProps {
    snapshot: SignConfirmSnapshot | null;
    onConfirm: () => void;
    onCancel: () => void;
}

export const SignConfirmModal: React.FC<SignConfirmModalProps> = ({
    snapshot,
    onConfirm,
    onCancel,
}) => {
    const { t } = useTranslation();

    return (
        <ConfirmationModal
            isOpen={snapshot !== null}
            title={t(
                'voucher.signRequest.confirmTitle',
                'Wirklich verbindlich unterschreiben?',
            )}
            description={t(
                'voucher.signRequest.confirmIntro',
                'Bitte prüfe die wichtigsten Angaben vor deiner kryptografischen Unterschrift:',
            )}
            confirmVariant="primary"
            confirmText={
                snapshot?.mode === 'trustAndSign'
                    ? t('voucher.signRequest.trustAndSignBtn')
                    : t('voucher.signRequest.signNow')
            }
            onConfirm={onConfirm}
            onCancel={onCancel}
        >
            {snapshot && (
                <div className="space-y-3" data-testid="sign-confirm-modal-content">
                    <ConfirmSummaryList>
                        <ConfirmSummaryRow
                            label={t('voucher.signRequest.confirmRoleLabel', 'Rolle')}
                            value={snapshot.roleLabel}
                            emphasize
                        />
                        <ConfirmSummaryRow
                            label={t('voucher.signRequest.confirmAmountLabel', 'Betrag')}
                            value={`${snapshot.formattedAmount} ${snapshot.currency}`}
                            emphasize
                        />
                        <ConfirmSummaryRow
                            label={t('voucher.signRequest.confirmCreatorLabel', 'Ausgestellt für')}
                            value={snapshot.creatorName}
                        />
                        {snapshot.validUntilLabel && (
                            <ConfirmSummaryRow
                                label={t('voucher.signRequest.confirmValidUntilLabel', 'Gültig bis')}
                                value={snapshot.validUntilLabel}
                            />
                        )}
                    </ConfirmSummaryList>

                    {snapshot.mode === 'trustAndSign' && snapshot.untrustedServicesCount > 0 && (
                        <ConfirmSummaryCallout
                            tone="info"
                            testId="sign-confirm-trust-callout"
                        >
                            {t(
                                'voucher.signRequest.confirmTrustServicesNote',
                                '{{count}} neue Schutz-Verbindungen werden dabei für deinen Schutz als vertrauenswürdig gespeichert.',
                                { count: snapshot.untrustedServicesCount },
                            )}
                        </ConfirmSummaryCallout>
                    )}

                    <ConfirmSummaryCallout
                        tone={snapshot.carriesLiability ? 'warning' : 'info'}
                        testId="sign-confirm-liability-callout"
                    >
                        {snapshot.carriesLiability
                            ? t(
                                  'voucher.signRequest.confirmLiabilityWarning',
                                  'Diese Rolle ist verbindlich: Sie ist mit einer Bürgschaft verbunden und kann nach dem Senden nicht widerrufen werden.',
                              )
                            : t(
                                  'voucher.signRequest.confirmBindingNote',
                                  'Deine Unterschrift wird kryptografisch mit diesem Gutschein verknüpft und lässt sich nach dem Senden nicht zurücknehmen.',
                              )}
                    </ConfirmSummaryCallout>
                </div>
            )}
        </ConfirmationModal>
    );
};
