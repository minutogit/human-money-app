import { render, screen, fireEvent, within } from '@testing-library/react';
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { AdCard, clearAdImageCache, resolveAuthorHops } from '../AdCard';
import { Ad } from '../../../types';
import { marketService } from '../../../services/marketService';
import { UiModeProvider } from '../../../context/UiModeContext';

describe('AdCard Component', () => {
  beforeEach(() => {
    clearAdImageCache();
    vi.restoreAllMocks();
  });
  const nowSecs = Math.floor(Date.now() / 1000);

  const mockAdOffer: Ad = {
    id: 'ad-1',
    kind: 'offer',
    title: 'Apfelsaft frisch gepresst',
    text: '5 Liter Bag-in-Box Bio-Apfelsaft aus Streuobstanbau',
    pricing: '10 Minuto',
    publishedAt: nowSecs - 3600,
    expiresAt: nowSecs + 86400 * 30,
    allowInquiries: true,
  };

  const mockAdRequest: Ad = {
    id: 'ad-2',
    kind: 'request',
    title: 'Suche Anhänger für Samstag',
    text: 'Brauche einen PKW-Anhänger für Grünschnitt',
    publishedAt: nowSecs - 7200,
    expiresAt: nowSecs + 86400 * 5,
    allowInquiries: true,
  };

  it('renders compact preview and opens detail modal on click to navigate to owner', () => {
    const onOwnerClick = vi.fn();
    render(
      <AdCard
        ad={mockAdOffer}
        ownerDid="did:key:z6MkuAlice"
        ownerName="Alice Imkerei"
        trust="trusted"
        onOwnerClick={onOwnerClick}
      />
    );

    const card = screen.getByTestId('ad-card-ad-1');
    expect(within(card).getByText(/Angebot|Offer/i)).toBeInTheDocument();
    expect(within(card).getByText('Apfelsaft frisch gepresst')).toBeInTheDocument();
    expect(within(card).getByText('5 Liter Bag-in-Box Bio-Apfelsaft aus Streuobstanbau')).toBeInTheDocument();
    expect(within(card).getByText('10 Minuto')).toBeInTheDocument();
    expect(within(card).getByText('Alice Imkerei')).toBeInTheDocument();
    const daysBadge = within(card).getByText(/noch 30 Tage|30 days left/i).parentElement;
    expect(daysBadge).toBeInTheDocument();
    expect(daysBadge).not.toHaveClass('bg-amber-50');
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();

    // Open detail modal and click owner
    fireEvent.click(card);
    const dialog = screen.getByRole('dialog');
    fireEvent.click(within(dialog).getByTestId('ad-detail-owner-btn'));
    expect(onOwnerClick).toHaveBeenCalledWith('did:key:z6MkuAlice');
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  it('renders request badge with warning color when <= 14 days left', () => {
    render(
      <AdCard
        ad={mockAdRequest}
        ownerDid="did:key:z6MkuBob"
        ownerName="Bob Builder"
      />
    );

    expect(screen.getByText(/Gesuch|Request/i)).toBeInTheDocument();
    expect(screen.getByText('Suche Anhänger für Samstag')).toBeInTheDocument();
    const warningBadge = screen.getByText(/noch 5 Tage|5 days left/i).parentElement;
    expect(warningBadge).toBeInTheDocument();
    expect(warningBadge).toHaveClass('bg-amber-50', 'text-amber-800');
  });

  it('opens detail modal for inquire and pay actions and closes modal after action', () => {
    const onInquire = vi.fn();
    const onPay = vi.fn();

    render(
      <AdCard
        ad={mockAdOffer}
        ownerDid="did:key:z6MkuAlice"
        ownerName="Alice Imkerei"
        allowInquiries={true}
        onInquire={onInquire}
        onPay={onPay}
      />
    );

    // Compact card does not render inline action buttons
    expect(screen.queryByRole('button', { name: /^Anfragen$|^Inquire$/i })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Gutschein senden|Send voucher/i })).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId('ad-card-ad-1'));
    const dialog = screen.getByRole('dialog');
    const inquireBtn = within(dialog).getByRole('button', { name: /Anfragen|Inquire/i });
    fireEvent.click(inquireBtn);
    expect(onInquire).toHaveBeenCalledWith(mockAdOffer, 'did:key:z6MkuAlice', 'Alice Imkerei');
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId('ad-card-ad-1'));
    const payDialog = screen.getByRole('dialog');
    const payBtn = within(payDialog).getByRole('button', { name: /Gutschein senden|Send voucher/i });
    fireEvent.click(payBtn);
    expect(onPay).toHaveBeenCalledWith('did:key:z6MkuAlice');
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  it('renders remote badge when ad is remote', () => {
    render(
      <AdCard
        ad={{ ...mockAdOffer, isRemote: true }}
        ownerDid="did:key:z6MkuAlice"
        ownerName="Alice Imkerei"
      />
    );

    expect(screen.getByTestId('ad-remote-badge')).toBeInTheDocument();
    expect(screen.getByText(/Ortsunabhängig|Location-independent/i)).toBeInTheDocument();
  });

  it('renders ad-card-image when getAdImage returns a data URI', async () => {
    const mockDataUri = 'data:image/webp;base64,UklGRkAAAABXRUJQVlA4IDQAAADwAQCdASoAA';
    vi.spyOn(marketService, 'getAdImage').mockResolvedValue(mockDataUri);

    render(
      <AdCard
        ad={{ ...mockAdOffer, imageToken: 'img-tok-123' }}
        ownerDid="did:key:z6MkuAlice"
        ownerName="Alice Imkerei"
      />
    );

    const imageElement = await screen.findByTestId('ad-card-image');
    expect(imageElement).toBeInTheDocument();
    expect(imageElement).toHaveAttribute('src', mockDataUri);
    expect(marketService.getAdImage).toHaveBeenCalledWith('did:key:z6MkuAlice', 'img-tok-123');
  });

  it('renders ad-card-image-unavailable on card and detail modal when getAdImage returns null', async () => {
    vi.spyOn(marketService, 'getAdImage').mockResolvedValue(null);

    render(
      <AdCard
        ad={{ ...mockAdOffer, imageToken: 'img-tok-404' }}
        ownerDid="did:key:z6MkuAlice"
        ownerName="Alice Imkerei"
      />
    );

    const unavailableElement = await screen.findByTestId('ad-card-image-unavailable');
    expect(unavailableElement).toBeInTheDocument();
    expect(unavailableElement).toHaveAttribute('aria-label', expect.stringMatching(/Bild nicht mehr verfügbar|Image no longer available/i));

    fireEvent.click(screen.getByTestId('ad-card-ad-1'));
    const dialog = screen.getByRole('dialog');
    expect(within(dialog).getByTestId('ad-detail-image-unavailable')).toHaveTextContent(
      /Bild nicht mehr verfügbar|Image no longer available/i
    );
  });

  it('switches to ad-card-image-unavailable when <img onError> fires', async () => {
    const mockDataUri = 'data:image/webp;base64,broken';
    vi.spyOn(marketService, 'getAdImage').mockResolvedValue(mockDataUri);

    render(
      <AdCard
        ad={{ ...mockAdOffer, imageToken: 'img-tok-broken' }}
        ownerDid="did:key:z6MkuAlice"
        ownerName="Alice Imkerei"
      />
    );

    const imageElement = await screen.findByTestId('ad-card-image');
    fireEvent.error(imageElement);

    const unavailableElement = await screen.findByTestId('ad-card-image-unavailable');
    expect(unavailableElement).toBeInTheDocument();
    expect(screen.queryByTestId('ad-card-image')).not.toBeInTheDocument();
  });

  it('handles own ads correctly in detail modal: displays myAd badge, hides inquiry/pay, renders edit button, passes isOwn to onOwnerClick', () => {
    const onEditOwnAd = vi.fn();
    const onInquire = vi.fn();
    const onPay = vi.fn();
    const onOwnerClick = vi.fn();

    render(
      <AdCard
        ad={mockAdOffer}
        ownerDid="did:key:z6MkuAlice"
        ownerName="Alice"
        isOwn={true}
        onEditOwnAd={onEditOwnAd}
        onInquire={onInquire}
        onPay={onPay}
        onOwnerClick={onOwnerClick}
      />
    );

    expect(screen.getByTestId('ad-own-badge')).toBeInTheDocument();
    expect(screen.getByText(/Mein Inserat|My Ad/i)).toBeInTheDocument();

    fireEvent.click(screen.getByTestId('ad-card-ad-1'));
    const dialog = screen.getByRole('dialog');
    expect(within(dialog).queryByRole('button', { name: /Anfragen|Inquire/i })).not.toBeInTheDocument();
    expect(within(dialog).queryByRole('button', { name: /Gutschein senden|Send voucher/i })).not.toBeInTheDocument();

    const editBtn = within(dialog).getByTestId('ad-edit-own-btn');
    expect(editBtn).toBeInTheDocument();
    fireEvent.click(editBtn);
    expect(onEditOwnAd).toHaveBeenCalledWith(mockAdOffer);
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();

    // Reopen modal and click owner button -> passes isOwn = true
    fireEvent.click(screen.getByTestId('ad-card-ad-1'));
    const reopenedDialog = screen.getByRole('dialog');
    const ownerBtn = within(reopenedDialog).getByTestId('ad-detail-owner-btn');
    fireEvent.click(ownerBtn);
    expect(onOwnerClick).toHaveBeenCalledWith('did:key:z6MkuAlice', true);
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  it('defers image fetch when authorHops exceeds mediaAutoLoadMaxHops, stays deferred on modal open, and loads on click', async () => {
    const mockDataUri = 'data:image/webp;base64,deferredImgData';
    const getAdImageSpy = vi.spyOn(marketService, 'getAdImage').mockResolvedValue(mockDataUri);

    render(
      <AdCard
        ad={{ ...mockAdOffer, imageToken: 'img-tok-hop3' }}
        ownerDid="did:key:z6MkuFarUser"
        ownerName="Far Trader"
        authorHops={3}
        mediaAutoLoadMaxHops={2}
      />
    );

    expect(screen.getByTestId('ad-card-image-placeholder')).toBeInTheDocument();
    expect(screen.queryByTestId('ad-card-load-image-btn')).not.toBeInTheDocument();
    expect(getAdImageSpy).not.toHaveBeenCalled();

    // Opening the detail modal must NOT auto-fetch deferred image
    fireEvent.click(screen.getByTestId('ad-card-ad-1'));
    const dialog = screen.getByRole('dialog');
    expect(within(dialog).getByTestId('ad-detail-image-placeholder')).toBeInTheDocument();
    expect(within(dialog).getByTestId('ad-card-load-image-btn')).toBeInTheDocument();
    expect(getAdImageSpy).not.toHaveBeenCalled();

    fireEvent.click(within(dialog).getByTestId('ad-card-load-image-btn'));

    const loadedDetailImg = await within(dialog).findByTestId('ad-detail-image');
    expect(loadedDetailImg).toHaveAttribute('src', mockDataUri);
    expect(screen.getByTestId('ad-card-image')).toHaveAttribute('src', mockDataUri);
    expect(getAdImageSpy).toHaveBeenCalledTimes(1);
    expect(getAdImageSpy).toHaveBeenCalledWith('did:key:z6MkuFarUser', 'img-tok-hop3');
  });

  it('defers image fetch when wifiOnly is true and connection is cellular', async () => {
    const mockDataUri = 'data:image/webp;base64,cellularImgData';
    const getAdImageSpy = vi.spyOn(marketService, 'getAdImage').mockResolvedValue(mockDataUri);
    const originalDescriptor = Object.getOwnPropertyDescriptor(navigator, 'connection');
    Object.defineProperty(navigator, 'connection', {
      configurable: true,
      value: { type: 'cellular', saveData: false },
    });

    try {
      render(
        <AdCard
          ad={{ ...mockAdOffer, imageToken: 'img-tok-cell' }}
          ownerDid="did:key:z6MkuCellUser"
          ownerName="Cell User"
          authorHops={1}
          mediaAutoLoadMaxHops={2}
          wifiOnly={true}
        />
      );

      expect(screen.getByTestId('ad-card-image-placeholder')).toBeInTheDocument();
      expect(getAdImageSpy).not.toHaveBeenCalled();

      fireEvent.click(screen.getByTestId('ad-card-ad-1'));
      const dialog = screen.getByRole('dialog');
      expect(getAdImageSpy).not.toHaveBeenCalled();

      fireEvent.click(within(dialog).getByTestId('ad-card-load-image-btn'));
      const loadedImg = await within(dialog).findByTestId('ad-detail-image');
      expect(loadedImg).toHaveAttribute('src', mockDataUri);
      expect(screen.getByTestId('ad-card-image')).toHaveAttribute('src', mockDataUri);
    } finally {
      if (originalDescriptor) {
        Object.defineProperty(navigator, 'connection', originalDescriptor);
      } else {
        delete (navigator as unknown as Record<string, unknown>).connection;
      }
    }
  });

  it('bounds adImageCache at 128 entries by evicting the oldest entry on overflow', async () => {
    const getAdImageSpy = vi
      .spyOn(marketService, 'getAdImage')
      .mockImplementation(async (_owner, token) => `data:image/webp;base64,${token}`);

    for (let i = 0; i < 129; i += 1) {
      const { unmount } = render(
        <AdCard
          ad={{ ...mockAdOffer, id: `ad-${i}`, imageToken: `tok-${i}` }}
          ownerDid="did:key:z6MkuAlice"
          ownerName="Alice"
        />
      );
      await screen.findByTestId('ad-card-image');
      unmount();
    }

    expect(getAdImageSpy).toHaveBeenCalledTimes(129);

    // Entry 1 should still be cached (no refetch); entry 0 was evicted and must refetch.
    const { unmount: u1 } = render(
      <AdCard
        ad={{ ...mockAdOffer, id: 'ad-1', imageToken: 'tok-1' }}
        ownerDid="did:key:z6MkuAlice"
        ownerName="Alice"
      />
    );
    await screen.findByTestId('ad-card-image');
    u1();
    expect(getAdImageSpy).toHaveBeenCalledTimes(129);

    render(
      <AdCard
        ad={{ ...mockAdOffer, id: 'ad-0', imageToken: 'tok-0' }}
        ownerDid="did:key:z6MkuAlice"
        ownerName="Alice"
      />
    );
    await screen.findByTestId('ad-card-image');
    expect(getAdImageSpy).toHaveBeenCalledTimes(130);
  });

  it('renders Event badge and formatted event date instead of daysLeft', () => {
    const eventAd: Ad = {
      id: 'ad-event-1',
      kind: 'event',
      title: 'Tauschmarkt am Rathaus',
      text: 'Mit Kaffee und Kuchen',
      publishedAt: nowSecs - 100,
      expiresAt: nowSecs + 86400 * 10,
      allowInquiries: true,
      eventAt: Date.UTC(2026, 11, 15, 12, 0, 0) / 1000,
      eventAllDay: true,
    };

    render(
      <AdCard
        ad={eventAd}
        ownerDid="did:key:z6MkuAlice"
        ownerName="Alice"
      />
    );

    expect(screen.getByTestId('ad-kind-badge')).toHaveTextContent(/Termin|Event/i);
    expect(screen.getByTestId('ad-event-date-badge')).toBeInTheDocument();
    expect(screen.queryByText(/noch \d+ Tage|days left/i)).not.toBeInTheDocument();
  });

  it('does not auto-fetch a new deferred image when imageToken changes after a previous manual load', async () => {
    const getAdImageSpy = vi
      .spyOn(marketService, 'getAdImage')
      .mockImplementation(async (_owner, token) => `data:image/webp;base64,${token}`);

    const { rerender } = render(
      <AdCard
        ad={{ ...mockAdOffer, imageToken: 'tok-a' }}
        ownerDid="did:key:z6MkuFarUser"
        ownerName="Far Trader"
        authorHops={3}
        mediaAutoLoadMaxHops={2}
      />
    );

    expect(screen.getByTestId('ad-card-image-placeholder')).toBeInTheDocument();
    fireEvent.click(screen.getByTestId('ad-card-ad-1'));
    const dialog = screen.getByRole('dialog');
    fireEvent.click(within(dialog).getByTestId('ad-card-load-image-btn'));

    const loadedA = await screen.findByTestId('ad-card-image');
    expect(loadedA).toHaveAttribute('src', 'data:image/webp;base64,tok-a');
    expect(getAdImageSpy).toHaveBeenCalledTimes(1);
    expect(getAdImageSpy).toHaveBeenCalledWith('did:key:z6MkuFarUser', 'tok-a');

    rerender(
      <AdCard
        ad={{ ...mockAdOffer, imageToken: 'tok-b' }}
        ownerDid="did:key:z6MkuFarUser"
        ownerName="Far Trader"
        authorHops={3}
        mediaAutoLoadMaxHops={2}
      />
    );

    expect(getAdImageSpy).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId('ad-card-image')).not.toBeInTheDocument();
    expect(screen.getByTestId('ad-card-image-placeholder')).toBeInTheDocument();
  });

  it('computes minimum hop distance cleanly in resolveAuthorHops', () => {
    expect(resolveAuthorHops(undefined)).toBe(99);
    expect(resolveAuthorHops([])).toBe(99);
    expect(resolveAuthorHops([{ kind: 'card', hops: 3 }, { kind: 'voucher' }])).toBe(1);
    expect(resolveAuthorHops([{ kind: 'card', hops: 3 }, { kind: 'card', hops: 2 }])).toBe(2);
  });

  it('hides inquire button in detail modal when ad.allowInquiries is false even when allowInquiries prop is true', () => {
    const onInquire = vi.fn();
    const onPay = vi.fn();

    render(
      <AdCard
        ad={{ ...mockAdOffer, allowInquiries: false }}
        ownerDid="did:key:z6MkuAlice"
        ownerName="Alice Imkerei"
        allowInquiries={true}
        onInquire={onInquire}
        onPay={onPay}
      />
    );

    fireEvent.click(screen.getByTestId('ad-card-ad-1'));
    const dialog = screen.getByRole('dialog');
    expect(within(dialog).queryByRole('button', { name: /Anfragen|Inquire/i })).not.toBeInTheDocument();
    const payBtn = within(dialog).getByRole('button', { name: /Gutschein senden|Send voucher/i });
    fireEvent.click(payBtn);
    expect(onPay).toHaveBeenCalledWith('did:key:z6MkuAlice');
  });

  it('shows clamped preview on card, full un-clamped text and uncropped image in modal, and closes cleanly via Escape or close button without reopening', async () => {
    const longText = 'A'.repeat(110);
    const mockDataUri = 'data:image/webp;base64,fullPreviewData';
    vi.spyOn(marketService, 'getAdImage').mockResolvedValue(mockDataUri);

    render(
      <AdCard
        ad={{ ...mockAdOffer, text: longText, imageToken: 'img-tok-full' }}
        ownerDid="did:key:z6MkuAlice"
        ownerName="Alice"
      />
    );

    const card = screen.getByTestId('ad-card-ad-1');
    const previewParagraph = within(card).getByText(longText);
    expect(previewParagraph).toHaveClass('line-clamp-2');
    expect(await within(card).findByTestId('ad-card-image')).toHaveClass('object-cover');

    // Open via keyboard Enter
    fireEvent.keyDown(card, { key: 'Enter' });
    const dialog = screen.getByRole('dialog');
    const detailText = within(dialog).getByTestId('ad-detail-text');
    expect(detailText).toHaveTextContent(longText);
    expect(detailText).not.toHaveClass('line-clamp-2');
    expect(within(dialog).getByRole('heading', { level: 2, name: mockAdOffer.title })).toBeInTheDocument();
    expect(within(dialog).getAllByText(/noch \d+ Tage|days left/i)).toHaveLength(1);

    const detailImg = within(dialog).getByTestId('ad-detail-image');
    expect(detailImg).toHaveAttribute('src', mockDataUri);
    expect(detailImg).toHaveClass('object-contain');

    // Clicking close button inside Portal must NOT bubble back to card and reopen modal
    fireEvent.click(within(dialog).getByRole('button', { name: /Dialog schließen|Close dialog/i }));
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();

    // Open via keyboard Space and close via Escape
    fireEvent.keyDown(card, { key: ' ' });
    expect(screen.getByRole('dialog')).toBeInTheDocument();
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  it('renders static owner info instead of an owner button in modal when onOwnerClick is omitted', () => {
    render(
      <AdCard
        ad={mockAdOffer}
        ownerDid="did:key:z6MkuAlice"
        ownerName="Alice Imkerei"
      />
    );

    fireEvent.click(screen.getByTestId('ad-card-ad-1'));
    const dialog = screen.getByRole('dialog');
    expect(within(dialog).getByText('Alice Imkerei')).toBeInTheDocument();
    expect(within(dialog).queryByTestId('ad-detail-owner-btn')).not.toBeInTheDocument();
  });

  it('renders singular one-day label, expired zero-day label, and redacts raw DID fallback in Simple Mode while revealing in Expert Mode', () => {
    const { container, rerender } = render(
      <UiModeProvider initialMode="simple">
        <AdCard
          ad={{ ...mockAdOffer, expiresAt: nowSecs - 10 }}
          ownerDid="did:key:z6MkpTHR8VNsBxYAAWHut2Geadd9jSwuBV8xRoAnwWsdvktH"
          ownerName="   "
          daysLeft={1}
        />
      </UiModeProvider>
    );

    expect(screen.getByText(/^noch 1 Tag$|^1 day left$/i)).toBeInTheDocument();
    expect(screen.getByText(/Unknown person|Unbekannte Person/i)).toBeInTheDocument();
    expect(container.textContent).not.toContain('did:key:');

    rerender(
      <UiModeProvider initialMode="simple">
        <AdCard
          ad={{ ...mockAdOffer, expiresAt: nowSecs - 10 }}
          ownerDid="did:key:z6MkpTHR8VNsBxYAAWHut2Geadd9jSwuBV8xRoAnwWsdvktH"
          ownerName="did:key:z6MkpTHR8VNsBxYAAWHut2Geadd9jSwuBV8xRoAnwWsdvktH"
        />
      </UiModeProvider>
    );

    expect(screen.getByText(/noch 0 Tage|0 days left/i)).toBeInTheDocument();
    expect(screen.getByText(/Unknown person|Unbekannte Person/i)).toBeInTheDocument();
    expect(container.textContent).not.toContain('did:key:');

    rerender(
      <UiModeProvider initialMode="expert">
        <AdCard
          ad={{ ...mockAdOffer, expiresAt: nowSecs - 10 }}
          ownerDid="did:key:z6MkpTHR8VNsBxYAAWHut2Geadd9jSwuBV8xRoAnwWsdvktH"
          ownerName="did:key:z6MkpTHR8VNsBxYAAWHut2Geadd9jSwuBV8xRoAnwWsdvktH"
        />
      </UiModeProvider>
    );

    // Compact card hides raw DID; Expert Mode reveals truncated DID in detail modal
    expect(container.textContent).not.toContain('did:key:');
    fireEvent.click(screen.getByTestId('ad-card-ad-1'));
    const dialog = screen.getByRole('dialog');
    expect(within(dialog).getByText('did:key:z6MkpTHR8VNsBxYAAWHu...dvktH')).toBeInTheDocument();
  });

  it('handles image fetch rejection and auto-loads own ads despite wifiOnly on cellular connection', async () => {
    const getAdImageSpy = vi
      .spyOn(marketService, 'getAdImage')
      .mockRejectedValueOnce(new Error('disk error'))
      .mockResolvedValueOnce('data:image/webp;base64,ownImgData');

    const { rerender } = render(
      <AdCard
        ad={{ ...mockAdOffer, imageToken: 'img-tok-reject' }}
        ownerDid="did:key:z6MkuAlice"
        ownerName="Alice"
      />
    );

    expect(await screen.findByTestId('ad-card-image-unavailable')).toBeInTheDocument();

    const originalDescriptor = Object.getOwnPropertyDescriptor(navigator, 'connection');
    Object.defineProperty(navigator, 'connection', {
      configurable: true,
      value: { type: 'cellular', saveData: false },
    });

    try {
      rerender(
        <AdCard
          ad={{ ...mockAdOffer, imageToken: 'img-tok-own' }}
          ownerDid="did:key:z6MkuAlice"
          ownerName="Alice"
          isOwn={true}
          wifiOnly={true}
        />
      );

      const ownImg = await screen.findByTestId('ad-card-image');
      expect(ownImg).toHaveAttribute('src', 'data:image/webp;base64,ownImgData');
      expect(getAdImageSpy).toHaveBeenCalledTimes(2);
    } finally {
      if (originalDescriptor) {
        Object.defineProperty(navigator, 'connection', originalDescriptor);
      } else {
        delete (navigator as unknown as Record<string, unknown>).connection;
      }
    }
  });

  it('shows category badge for non-other, shows city/distance only when not remote, and never renders a mute button on board cards', () => {
    const { rerender } = render(
      <AdCard
        ad={{ ...mockAdOffer, category: 'food', isRemote: false }}
        ownerDid="did:key:z6MkuAlice"
        ownerName="Alice Imkerei"
        ownerCity="Augsburg"
        distanceKm={3.7}
      />
    );

    expect(screen.getByTestId('ad-category-badge')).toHaveTextContent(/Lebensmittel & Garten|Food & Garden/i);
    expect(screen.getByTestId('ad-location-badge')).toHaveTextContent('Augsburg · ~4 km');
    expect(screen.queryByTestId('ad-mute-person-btn')).not.toBeInTheDocument();

    rerender(
      <AdCard
        ad={{ ...mockAdOffer, category: 'other', isRemote: true }}
        ownerDid="did:key:z6MkuAlice"
        ownerName="Alice Imkerei"
        ownerCity="Augsburg"
        distanceKm={3.7}
        isOwn={true}
      />
    );

    expect(screen.queryByTestId('ad-category-badge')).not.toBeInTheDocument();
    expect(screen.queryByTestId('ad-location-badge')).not.toBeInTheDocument();
    expect(screen.queryByTestId('ad-mute-person-btn')).not.toBeInTheDocument();
  });

  it('renders author avatar image inside card and modal when ownerPictureUrl is supplied and falls back when omitted', () => {
    const validAvatarUri = 'data:image/webp;base64,UklGRh4AAABXRUJQVlA4TBEAAAAvAAAAAAfQ//73v/+BiOh/AAA=';
    const { rerender } = render(
      <AdCard
        ad={mockAdOffer}
        ownerDid="did:key:z6MkuAlice"
        ownerName="Alice Imkerei"
        ownerPictureUrl={validAvatarUri}
        onOwnerClick={vi.fn()}
      />
    );

    const card = screen.getByTestId('ad-card-ad-1');
    const avatarImg = card.querySelector('img');
    expect(avatarImg).not.toBeNull();
    expect(avatarImg).toHaveAttribute('src', validAvatarUri);

    fireEvent.click(card);
    const dialog = screen.getByRole('dialog');
    const ownerBtn = within(dialog).getByTestId('ad-detail-owner-btn');
    expect(ownerBtn.querySelector('img')).toHaveAttribute('src', validAvatarUri);
    fireEvent.click(within(dialog).getByRole('button', { name: /Dialog schließen|Close dialog/i }));

    rerender(
      <AdCard
        ad={mockAdOffer}
        ownerDid="did:key:z6MkuAlice"
        ownerName="Alice Imkerei"
        ownerPictureUrl={null}
        onOwnerClick={vi.fn()}
      />
    );

    expect(screen.getByTestId('ad-card-ad-1').querySelector('img')).toBeNull();
  });
});
