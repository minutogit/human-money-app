import { render, screen, fireEvent } from '@testing-library/react';
import { describe, it, expect, vi } from 'vitest';
import { TrustBadge } from '../TrustBadge';
import { VoucherTrustDto } from '../../../types';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, options?: Record<string, unknown>) => {
      if (key === 'voucher.trustAdditionalPaths' && options?.count !== undefined) {
        return `(+${String(options.count)} Wege)`;
      }
      if (options?.percent !== undefined && options?.name !== undefined) {
        return `${key}:${String(options.percent)}%:${String(options.name)}`;
      }
      if (options?.percent !== undefined) {
        return `${key}:${String(options.percent)}%`;
      }
      return key;
    },
    i18n: { language: 'en' },
  }),
}));

describe('TrustBadge', () => {
  it('returns null if no trust object is provided', () => {
    const { container } = render(<TrustBadge trust={null} />);
    expect(container.firstChild).toBeNull();
  });

  it('renders own voucher state with blue styling', () => {
    const trust: VoucherTrustDto = {
      score: 1.0,
      trustPercent: 100,
      isOwnVoucher: true,
      blockedByOffender: false,
      shortestHops: 0,
      additionalPathsCount: 0,
      viaGuarantor: false,
      bestPathNames: [],
    };
    render(<TrustBadge trust={trust} />);
    const badge = screen.getByTestId('trust-badge');
    expect(badge).toHaveTextContent('voucher.trustOwn');
    expect(badge.className).toContain('sky');
  });

  it('renders high trust >= 60% via contact/guarantor with emerald green, contact name, and additional paths', () => {
    const trust: VoucherTrustDto = {
      score: 0.85,
      trustPercent: 85,
      isOwnVoucher: false,
      blockedByOffender: false,
      shortestHops: 2,
      primaryBridgeName: 'Alice Smith',
      additionalPathsCount: 1,
      viaGuarantor: true,
      bestPathNames: ['Alice Smith'],
    };
    render(<TrustBadge trust={trust} />);
    const badge = screen.getByTestId('trust-badge');
    expect(badge).toHaveTextContent('voucher.trustViaGuarantor:85%:Alice Smith (+1 Wege)');
    expect(badge.className).toContain('emerald');
  });

  it('renders medium trust 25%-59% with amber styling', () => {
    const trust: VoucherTrustDto = {
      score: 0.45,
      trustPercent: 45,
      isOwnVoucher: false,
      blockedByOffender: false,
      shortestHops: 2,
      primaryBridgeName: 'Bob',
      additionalPathsCount: 0,
      viaGuarantor: false,
      bestPathNames: ['Bob'],
    };
    render(<TrustBadge trust={trust} />);
    const badge = screen.getByTestId('trust-badge');
    expect(badge).toHaveTextContent('voucher.trustViaContact:45%:Bob');
    expect(badge.className).toContain('amber');
  });

  it('renders unknown 0% with neutral slate styling (NOT red)', () => {
    const trust: VoucherTrustDto = {
      score: 0,
      trustPercent: 0,
      isOwnVoucher: false,
      blockedByOffender: false,
      shortestHops: null,
      additionalPathsCount: 0,
      viaGuarantor: false,
      bestPathNames: [],
    };
    render(<TrustBadge trust={trust} />);
    const badge = screen.getByTestId('trust-badge');
    expect(badge).toHaveTextContent('voucher.trustUnknown');
    expect(badge.className).toContain('slate');
    expect(badge.className).not.toContain('rose');
    expect(badge.className).not.toContain('red');
  });

  it('renders blocked by offender with red warning styling', () => {
    const trust: VoucherTrustDto = {
      score: 0,
      trustPercent: 0,
      isOwnVoucher: false,
      blockedByOffender: true,
      shortestHops: null,
      additionalPathsCount: 0,
      viaGuarantor: false,
      bestPathNames: [],
    };
    render(<TrustBadge trust={trust} />);
    const badge = screen.getByTestId('trust-badge');
    expect(badge).toHaveTextContent('voucher.trustOffender');
    expect(badge.className).toContain('rose');
  });

  it('renders direct trust when shortestHops is 1 and not via guarantor', () => {
    const trust: VoucherTrustDto = {
      score: 0.85,
      trustPercent: 85,
      isOwnVoucher: false,
      blockedByOffender: false,
      shortestHops: 1,
      additionalPathsCount: 0,
      viaGuarantor: false,
      bestPathNames: [],
    };
    render(<TrustBadge trust={trust} />);
    const badge = screen.getByTestId('trust-badge');
    expect(badge).toHaveTextContent('voucher.trustDirect:85%');
  });

  it('renders network trust when no primary bridge is set', () => {
    const trust: VoucherTrustDto = {
      score: 0.3,
      trustPercent: 30,
      isOwnVoucher: false,
      blockedByOffender: false,
      shortestHops: 3,
      primaryBridgeName: null,
      additionalPathsCount: 2,
      viaGuarantor: false,
      bestPathNames: [],
    };
    render(<TrustBadge trust={trust} />);
    const badge = screen.getByTestId('trust-badge');
    expect(badge).toHaveTextContent('voucher.trustViaNetwork:30% (+2 Wege)');
  });

  it('opens explanation popover on click and stops propagation', () => {
    const trust: VoucherTrustDto = {
      score: 0.85,
      trustPercent: 85,
      isOwnVoucher: false,
      blockedByOffender: false,
      shortestHops: 2,
      primaryBridgeName: 'Alice',
      additionalPathsCount: 1,
      viaGuarantor: false,
      bestPathNames: ['Alice'],
    };
    const parentClickHandler = vi.fn();
    render(
      <div onClick={parentClickHandler}>
        <TrustBadge trust={trust} />
      </div>
    );

    const badge = screen.getByTestId('trust-badge');
    expect(screen.queryByTestId('trust-badge-popover')).toBeNull();

    fireEvent.click(badge);
    expect(screen.getByTestId('trust-badge-popover')).toBeInTheDocument();
    expect(screen.getByText('voucher.trustBadgeExplanation')).toBeInTheDocument();
    expect(screen.queryByText('voucher.trustBadgeSealNote')).toBeNull();
    expect(parentClickHandler).not.toHaveBeenCalled();

    fireEvent.click(badge);
    expect(screen.queryByTestId('trust-badge-popover')).toBeNull();
    expect(parentClickHandler).not.toHaveBeenCalled();
  });

  it('renders static emerald badge in binaryTrust mode without interactive popover', () => {
    const trust: VoucherTrustDto = {
      score: 0.85,
      trustPercent: 85,
      isOwnVoucher: false,
      blockedByOffender: false,
      shortestHops: 2,
      primaryBridgeName: 'Alice',
      additionalPathsCount: 0,
      viaGuarantor: false,
      bestPathNames: ['Alice'],
    };
    render(<TrustBadge trust={trust} binaryTrust />);
    const badge = screen.getByTestId('trust-badge');
    expect(badge).toHaveTextContent('marketplace.trustTrusted');
    expect(badge.className).toContain('emerald');
    expect(badge).not.toHaveAttribute('role', 'button');

    fireEvent.click(badge);
    expect(screen.queryByTestId('trust-badge-popover')).toBeNull();
  });

  it('prioritizes blockedByOffender warning over own voucher and 100% trust', () => {
    const trust: VoucherTrustDto = {
      score: 1.0,
      trustPercent: 100,
      isOwnVoucher: true,
      blockedByOffender: true,
      shortestHops: 0,
      additionalPathsCount: 0,
      viaGuarantor: false,
      bestPathNames: [],
    };
    render(<TrustBadge trust={trust} />);
    const badge = screen.getByTestId('trust-badge');
    expect(badge).toHaveTextContent('voucher.trustOffender');
    expect(badge.className).toContain('rose');
  });

  it('distinguishes community seal bridges from personal contacts and guarantors', () => {
    const trust: VoucherTrustDto = {
      score: 0.51,
      trustPercent: 51,
      isOwnVoucher: false,
      blockedByOffender: false,
      shortestHops: 2,
      primaryBridgeName: 'Bio-Verband Süd',
      primaryBridgeIsProvider: true,
      additionalPathsCount: 0,
      viaGuarantor: false,
      bestPathNames: ['Bio-Verband Süd'],
    };
    render(<TrustBadge trust={trust} />);
    const badge = screen.getByTestId('trust-badge');
    expect(badge).toHaveTextContent('voucher.trustViaSeal:51%:Bio-Verband Süd');

    fireEvent.click(badge);
    expect(screen.getByText('voucher.trustBadgeSealNote')).toBeInTheDocument();
  });

  it('uses seal-guarantor label (never guarantor-backed) when seal sits before guarantor', () => {
    const trust: VoucherTrustDto = {
      score: 0.31,
      trustPercent: 31,
      isOwnVoucher: false,
      blockedByOffender: false,
      shortestHops: 3,
      primaryBridgeName: 'Bio-Verband Süd',
      primaryBridgeIsProvider: true,
      additionalPathsCount: 0,
      viaGuarantor: true,
      bestPathNames: ['Bio-Verband Süd', 'Bürge Bob'],
    };
    render(<TrustBadge trust={trust} />);
    const badge = screen.getByTestId('trust-badge');
    expect(badge).toHaveTextContent('voucher.trustViaSealGuarantor:31%:Bio-Verband Süd');
    expect(badge).not.toHaveTextContent('voucher.trustViaGuarantor');
  });

  it('keeps direct personal contact label and omits seal note when shortestHops is 1', () => {
    const trust: VoucherTrustDto = {
      score: 0.85,
      trustPercent: 85,
      isOwnVoucher: false,
      blockedByOffender: false,
      shortestHops: 1,
      primaryBridgeName: 'Alice',
      primaryBridgeIsProvider: true,
      additionalPathsCount: 0,
      viaGuarantor: false,
      bestPathNames: [],
    };
    render(<TrustBadge trust={trust} />);
    const badge = screen.getByTestId('trust-badge');
    expect(badge).toHaveTextContent('voucher.trustDirect:85%');

    fireEvent.click(badge);
    expect(screen.queryByText('voucher.trustBadgeSealNote')).toBeNull();
  });

  it('toggles popover with Enter/Space, closes on Escape with focus restore, and closes on outside click', () => {
    const trust: VoucherTrustDto = {
      score: 0.85,
      trustPercent: 85,
      isOwnVoucher: false,
      blockedByOffender: false,
      shortestHops: 1,
      primaryBridgeName: 'Alice',
      additionalPathsCount: 0,
      viaGuarantor: false,
      bestPathNames: [],
    };
    render(
      <div>
        <button type="button" data-testid="outside-element">Outside</button>
        <TrustBadge trust={trust} />
      </div>
    );

    const badge = screen.getByTestId('trust-badge');
    badge.focus();
    expect(badge).toHaveAttribute('aria-expanded', 'false');

    fireEvent.keyDown(badge, { key: 'Enter' });
    expect(screen.getByTestId('trust-badge-popover')).toBeInTheDocument();
    expect(badge).toHaveAttribute('aria-expanded', 'true');

    // Move focus away to verify Escape returns focus to the badge trigger
    const outside = screen.getByTestId('outside-element');
    outside.focus();
    expect(document.activeElement).toBe(outside);

    fireEvent.keyDown(document, { key: 'Escape' });
    expect(screen.queryByTestId('trust-badge-popover')).toBeNull();
    expect(badge).toHaveAttribute('aria-expanded', 'false');
    expect(document.activeElement).toBe(badge);

    fireEvent.keyDown(badge, { key: ' ' });
    expect(screen.getByTestId('trust-badge-popover')).toBeInTheDocument();

    // Clicking inside the popover must keep it open; clicking outside must dismiss it
    fireEvent.mouseDown(screen.getByTestId('trust-badge-popover'));
    expect(screen.getByTestId('trust-badge-popover')).toBeInTheDocument();

    fireEvent.mouseDown(outside);
    expect(screen.queryByTestId('trust-badge-popover')).toBeNull();
  });

  it('shows incomplete signature notice instead of 100% valid explanation when voucherStatus is incomplete', () => {
    const trust: VoucherTrustDto = {
      score: 1.0,
      trustPercent: 100,
      isOwnVoucher: true,
      blockedByOffender: false,
      shortestHops: 0,
      additionalPathsCount: 0,
      viaGuarantor: false,
      bestPathNames: [],
    };
    render(<TrustBadge trust={trust} voucherStatus="incomplete" />);

    fireEvent.click(screen.getByTestId('trust-badge'));
    expect(screen.getByTestId('trust-badge-popover')).toBeInTheDocument();
    expect(screen.getByText('voucher.trustBadgeExplanationIncomplete')).toBeInTheDocument();
    expect(screen.queryByText('voucher.trustBadgeExplanation')).not.toBeInTheDocument();
  });
});
