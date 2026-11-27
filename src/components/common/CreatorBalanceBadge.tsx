// src/components/common/CreatorBalanceBadge.tsx
import React from 'react';
import { useTranslation } from 'react-i18next';
import { Coins } from 'lucide-react';
import { formatAmount, getDecimalFractionLength } from '../../utils/format';
import type { ResolvedCreatorBalance } from '../../hooks/useCreatorBalances';

interface CreatorBalanceBadgeProps {
    balance: ResolvedCreatorBalance | null | undefined;
    className?: string;
}

/**
 * Calm, strictly positive local indicator showing spendable vouchers issued by a person.
 * Never renders when `activeCount === 0` so there is zero UI noise or nagging.
 */
export const CreatorBalanceBadge: React.FC<CreatorBalanceBadgeProps> = ({
    balance,
    className = '',
}) => {
    const { t } = useTranslation();

    if (!balance || balance.activeCount <= 0) {
        return null;
    }

    const fractionLen = getDecimalFractionLength(balance.amount, true);
    const decimals = Math.min(4, fractionLen > 0 ? Math.max(2, fractionLen) : 0);
    const formatted = formatAmount(balance.amount, decimals);

    return (
        <span
            data-testid="creator-balance-badge"
            className={`inline-flex items-center gap-1.5 px-2.5 py-0.5 rounded-full bg-emerald-50 text-emerald-800 border border-emerald-200 text-[11px] font-semibold ${className}`}
        >
            <Coins size={12} className="text-emerald-600 shrink-0" />
            <span>
                {t('marketplace.hasBalanceFromPerson', {
                    amount: formatted,
                    currency: balance.unit,
                    defaultValue: 'Du hast {{amount}} {{currency}} von dieser Person',
                })}
            </span>
        </span>
    );
};
