import { render, screen } from '@testing-library/react';
import { describe, it, expect } from 'vitest';
import { CreatorBalanceBadge } from '../CreatorBalanceBadge';

describe('CreatorBalanceBadge', () => {
    it('renders calm positive balance badge when activeCount > 0', () => {
        render(
            <CreatorBalanceBadge
                balance={{
                    creatorDid: 'did:key:zAlice',
                    amount: '42.5000',
                    unit: 'Minuto',
                    activeCount: 2,
                    expiredCount: 0,
                }}
            />,
        );

        const badge = screen.getByTestId('creator-balance-badge');
        expect(badge).toHaveTextContent(/42[.,]50\s+Minuto/);
        expect(badge).toHaveTextContent(/You have|Du hast/i);
    });

    it('renders nothing when balance is null or activeCount is 0 (even with expired vouchers)', () => {
        const { container: nullContainer } = render(<CreatorBalanceBadge balance={null} />);
        expect(nullContainer).toBeEmptyDOMElement();

        const { container: zeroActiveContainer } = render(
            <CreatorBalanceBadge
                balance={{
                    creatorDid: 'did:key:zBob',
                    amount: '0',
                    unit: 'Minuto',
                    activeCount: 0,
                    expiredAmount: '25',
                    expiredCount: 1,
                }}
            />,
        );
        expect(zeroActiveContainer).toBeEmptyDOMElement();
    });
});
