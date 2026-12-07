import { render, screen, waitFor, fireEvent, within, act } from '@testing-library/react';
import { describe, it, expect, beforeEach, vi, Mock } from 'vitest';
import { MarketplaceView } from '../MarketplaceView';
import { MineTab } from '../MineTab';
import { UiModeProvider } from '../../../context/UiModeContext';
import { APP_EVENTS, emitAppEvent } from '../../../utils/appEvents';
import { notifyMyProfileUpdated, notifySyncStatusUpdated } from '../../../utils/syncEvents';
import { invoke } from '@tauri-apps/api/core';
import {
  AppConfigDto,
  FrontendMarketSnapshot,
  FrontendMarketPerson,
  FrontendBoardItem,
  FrontendPostInboxSummary,
  FrontendMyMarketProfile,
} from '../../../types';

const mockNavigate = vi.fn();
const mockGoBack = vi.fn();
const mockNavigateToSettingsSection = vi.fn();
const mockProtectAction = vi.fn((action: (pw?: string) => Promise<unknown>) => action(undefined));

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(),
}));

vi.mock('../../../context/NavigationContext', () => ({
  useNavigation: () => ({
    navigate: mockNavigate,
    goBack: mockGoBack,
    navigateToSettingsSection: mockNavigateToSettingsSection,
    appState: { view: 'marketplace' },
  }),
}));

vi.mock('../../../context/SessionContext', () => ({
  useSession: () => ({
    protectAction: mockProtectAction,
    isAuthenticated: true,
    hasCachedSession: true,
  }),
  useOptionalSession: () => null,
}));

vi.mock('@tauri-apps/plugin-opener', () => ({
  openUrl: vi.fn(),
}));

vi.mock('../../../utils/clipboard', () => ({
  copyToClipboard: vi.fn(() => Promise.resolve(true)),
}));

vi.mock('@tauri-apps/plugin-dialog', () => ({
  save: vi.fn(() => Promise.resolve('/fake/path/card.hmcard')),
  open: vi.fn(() => Promise.resolve('/fake/path/card.hmcard')),
}));

vi.mock('@tauri-apps/plugin-fs', () => ({
  writeFile: vi.fn(() => Promise.resolve()),
  readFile: vi.fn(() => Promise.resolve(new TextEncoder().encode('{"card_jws":"test","hops":1}'))),
}));

describe('MarketplaceView Component', () => {
  const nowSecs = Math.floor(Date.now() / 1000);

  const mockBoardItems: FrontendBoardItem[] = [
    {
      ownerDid: 'did:key:z6MkuAlice',
      ownerName: 'Alice Honey Farm',
      trust: 'trusted',
      ad: {
        id: 'ad-alice-1',
        kind: 'offer',
        title: 'Bio Honey 500g',
        text: 'Fresh summer flower honey from regional bees',
        pricing: '5 FreeTaler',
        publishedAt: nowSecs - 3600,
        expiresAt: nowSecs + 86400 * 30,
        allowInquiries: true,
      },
      daysLeft: 30,
    },
    {
      ownerDid: 'did:key:z6MkuBob',
      ownerName: 'Bob Carpentry',
      trust: 'unknown',
      ad: {
        id: 'ad-bob-1',
        kind: 'request',
        title: 'Suche Eichenbohlen',
        text: 'Trockenes Eichenholz gesucht',
        pricing: 'Guter Tauschwert',
        publishedAt: nowSecs - 7200,
        expiresAt: nowSecs + 86400 * 15,
        allowInquiries: true,
      },
      daysLeft: 15,
    },
  ];

  const mockPeople: FrontendMarketPerson[] = [
    {
      did: 'did:key:z6MkuAlice',
      profile: {
        id: 'did:key:z6MkuAlice',
        firstName: 'Alice',
        lastName: 'Wonderland',
        organization: 'Alice Honey Farm',
        community: 'Bio Community',
        address: { city: 'Bienenstadt' },
      },
      trust: 'trusted',
      skills: [
        {
          title: 'Imkerei & Honig',
          text: 'Regionaler Bio-Honig',
          pricing: '5 FreeTaler',
          origin: 'card',
        },
      ],
      activeAds: [mockBoardItems[0].ad],
      adsPending: 0,
      allowInquiries: true,
      sources: [{ kind: 'card', hops: 1 }],
      standards: [{ name: 'FreeTaler', uuid: 'std-freetaler-uuid' }],
      cardSyncs: [],
      asOf: 1731000000,
      canForward: true,
    },
    {
      did: 'did:key:z6MkuBob',
      profile: {
        id: 'did:key:z6MkuBob',
        firstName: 'Bob',
        lastName: 'Builder',
        organization: 'Bob Carpentry',
      },
      trust: 'unknown',
      skills: [
        {
          title: 'Zimmerei & Holz',
          text: 'Möbel und Dachstühle',
          origin: 'voucher',
        },
      ],
      activeAds: [mockBoardItems[1].ad],
      adsPending: 0,
      allowInquiries: true,
      sources: [{ kind: 'card', hops: 1 }],
      standards: [],
      cardSyncs: [],
      asOf: 1731050000,
      canForward: false,
    },
  ];

  const mockMyProfile: FrontendMyMarketProfile = {
    profile: {
      id: 'did:key:z6MkuSelf',
      firstName: 'Me',
      lastName: 'Self',
    },
    visibility: {
      name: 'everyone',
      organization: 'everyone',
      community: 'everyone',
      city: 'everyone',
      url: 'everyone',
      picture: 'everyone',
      street: 'everyone',
      email: 'everyone',
      phone: 'everyone',
      coordinates: 'everyone',
      gender: 'everyone',
    },
    skills: [
      {
        title: 'Gartenpflege',
        text: 'Rasen mähen und Hecke schneiden',
        pricing: '30 Minuto / Std',
      },
    ],
    ads: [
      {
        id: 'my-ad-1',
        kind: 'offer',
        title: 'Gartenarbeit am Wochenende',
        text: 'Biete Hilfe im Garten an',
        pricing: '30 Minuto',
        publishedAt: nowSecs - 86400,
        expiresAt: nowSecs + 86400 * 25,
        status: 'active',
        daysLeft: 25,
        allowInquiries: true,
        published: true,
      },
    ],
    maxHops: 2,
    allowInquiries: true,
    published: true,
    shareUri: 'humoco://card?env=self',
    fileWire: '{"card_jws":"self"}',
    qrSvg: '<svg></svg>',
    qrIsPartial: false,
  };

  const mockSnapshot: FrontendMarketSnapshot = {
    board: mockBoardItems,
    people: mockPeople,
    now: nowSecs,
  };

  const mockInbox: FrontendPostInboxSummary = {
    pendingSignRequests: [],
    pendingWotHandshakes: [],
    messageThreads: [],
    unacknowledgedPayments: [],
  };

  beforeEach(() => {
    vi.clearAllMocks();
    localStorage.clear();

    (invoke as Mock).mockImplementation((cmd: string) => {
      switch (cmd) {
        case 'get_market_view':
          return Promise.resolve(mockSnapshot);
        case 'get_my_market_profile':
          return Promise.resolve(mockMyProfile);
        case 'get_inbox':
        case 'get_post_inbox_summary':
          return Promise.resolve(mockInbox);
        case 'get_contacts':
          return Promise.resolve([]);
        case 'get_settings':
        case 'get_app_config':
          return Promise.resolve({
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
              autoBackupEnabled: true,
              syncBackupEnabled: true,
              backupSyncFolder: null,
              backupProtectionMode: null,
              marketSelectedSyncs: [
                {
                  writeUrl: 'https://sync-1.example/sync.php',
                  readUrl: 'https://sync-1.example/d',
                  dropPub: '1'.repeat(64),
                },
              ],
              publicSyncs: [],
            },
            lifecycle: {
              pendingRestoreL2Reconciliation: false,
              backupDirty: false,
              lastBackupAt: null,
              lastSyncBackupAt: null,
            },
          } satisfies AppConfigDto);
        case 'set_card_published':
          return Promise.resolve({
            ...mockMyProfile,
            published: true,
          });
        case 'upsert_ad':
          return Promise.resolve('ad-new-id');
        case 'set_ad_published':
          return Promise.resolve(mockMyProfile);
        case 'renew_ad':
          return Promise.resolve();
        case 'delete_ad':
          return Promise.resolve();
        case 'save_my_market_profile':
          return Promise.resolve(mockMyProfile);
        default:
          return Promise.resolve({});
      }
    });
  });

  it('renders loading state initially, then displays board tab by default with ads', async () => {
    let resolveMarketView!: (val: FrontendMarketSnapshot) => void;
    const baseImpl = (invoke as Mock).getMockImplementation()!;
    (invoke as Mock).mockImplementation((cmd: string, args?: unknown) => {
      if (cmd === 'get_market_view') {
        return new Promise<FrontendMarketSnapshot>((resolve) => {
          resolveMarketView = resolve;
        });
      }
      return baseImpl(cmd, args);
    });

    render(<MarketplaceView />);
    expect(screen.getByText(/Laden\.\.\.|Loading\.\.\./i)).toBeInTheDocument();

    resolveMarketView(mockSnapshot);

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith('get_market_view', {});
    });

    // Check header
    expect(screen.getByRole('heading', { level: 1, name: /Marktplatz|Marketplace/i })).toBeInTheDocument();

    // Check segmented tabs
    expect(screen.getByRole('tab', { name: /Pinnwand|Board/i })).toBeInTheDocument();
    expect(screen.getByRole('tab', { name: /Menschen|People/i })).toBeInTheDocument();
    expect(screen.getByRole('tab', { name: /Meins|Mine/i })).toBeInTheDocument();

    // Board items rendered
    expect(screen.getByText('Bio Honey 500g')).toBeInTheDocument();
    expect(screen.getByText('Suche Eichenbohlen')).toBeInTheDocument();
  });

  it('filters board items by kind chips and search query', async () => {
    render(<MarketplaceView />);

    await waitFor(() => {
      expect(screen.getByText('Bio Honey 500g')).toBeInTheDocument();
    });

    // Filter by offers only
    const offersBtn = screen.getByRole('button', { name: /Nur Angebote|Offers only/i });
    fireEvent.click(offersBtn);

    expect(screen.getByText('Bio Honey 500g')).toBeInTheDocument();
    expect(screen.queryByText('Suche Eichenbohlen')).not.toBeInTheDocument();

    // Filter by requests only
    const requestsBtn = screen.getByRole('button', { name: /Nur Gesuche|Requests only/i });
    fireEvent.click(requestsBtn);

    expect(screen.queryByText('Bio Honey 500g')).not.toBeInTheDocument();
    expect(screen.getByText('Suche Eichenbohlen')).toBeInTheDocument();

    // Reset to all
    const allBtn = screen.getByRole('button', { name: /^Alle$|^All$/i });
    fireEvent.click(allBtn);

    expect(screen.getByText('Bio Honey 500g')).toBeInTheDocument();
    expect(screen.getByText('Suche Eichenbohlen')).toBeInTheDocument();

    // Filter by search input
    const searchInput = screen.getByPlaceholderText(/Inserate durchsuchen|Search ads/i);
    fireEvent.change(searchInput, { target: { value: 'Honey' } });

    expect(screen.getByText('Bio Honey 500g')).toBeInTheDocument();
    expect(screen.queryByText('Suche Eichenbohlen')).not.toBeInTheDocument();
  });

  it('switches to People tab and displays person cards with skills and active ads count', async () => {
    render(<MarketplaceView />);

    await waitFor(() => {
      expect(screen.getByText('Bio Honey 500g')).toBeInTheDocument();
    });

    const peopleTabBtn = screen.getByRole('tab', { name: /Menschen|People/i });
    fireEvent.click(peopleTabBtn);

    await waitFor(() => {
      expect(screen.getByText('Alice Wonderland')).toBeInTheDocument();
      expect(screen.getByText('Bob Builder')).toBeInTheDocument();
      expect(screen.getByText('Imkerei & Honig')).toBeInTheDocument();
      expect(screen.getByText('Zimmerei & Holz')).toBeInTheDocument();
    });
  });

  it('switches to Mine tab and displays business card and my ads', async () => {
    render(<MarketplaceView />);

    await waitFor(() => {
      expect(screen.getByText('Bio Honey 500g')).toBeInTheDocument();
    });

    const mineTabBtn = screen.getByRole('tab', { name: /Meins|Mine/i });
    fireEvent.click(mineTabBtn);

    await waitFor(() => {
      expect(screen.getByText(/Meine Visitenkarte|My Business Card/i)).toBeInTheDocument();
      expect(screen.getByText(/Meine Inserate|My Ads/i)).toBeInTheDocument();
      expect(screen.getByText('Gartenarbeit am Wochenende')).toBeInTheDocument();
      expect(screen.getByTestId('my-active-ad-my-ad-1')).toBeInTheDocument();
    });

    // In Mine tab, "Visitenkarte bearbeiten" secondary button is shown in header
    expect(screen.getAllByRole('button', { name: /Visitenkarte bearbeiten|Edit business card/i }).length).toBeGreaterThanOrEqual(1);
  });

  it('navigates to MarketPersonView when clicking on a person or board ad owner', async () => {
    render(<MarketplaceView />);

    await waitFor(() => {
      expect(screen.getByText('Alice Honey Farm')).toBeInTheDocument();
    });

    // Open Alice's board ad detail modal and click owner link
    const aliceAdCard = await screen.findByTestId('ad-card-ad-alice-1');
    fireEvent.click(aliceAdCard);
    const dialog = screen.getByRole('dialog');
    fireEvent.click(within(dialog).getByTestId('ad-detail-owner-btn'));

    // Should render MarketPersonView
    await waitFor(() => {
      expect(screen.getByText('Imkerei & Honig')).toBeInTheDocument();
      expect(screen.getByRole('button', { name: /Zurück|Back/i })).toBeInTheDocument();
    });

    // Click Back
    const backBtn = screen.getByRole('button', { name: /Zurück|Back/i });
    fireEvent.click(backBtn);

    // Returns to board
    await waitFor(() => {
      expect(screen.getByText('Bio Honey 500g')).toBeInTheDocument();
    });
  });

  it('opens AdEditorModal when clicking "Inserat aufgeben" and saves ad', async () => {
    render(<MarketplaceView />);

    await waitFor(() => {
      expect(screen.getByRole('button', { name: /Inserat aufgeben|Post ad/i })).toBeInTheDocument();
    });

    const createAdBtn = screen.getByRole('button', { name: /Inserat aufgeben|Post ad/i });
    fireEvent.click(createAdBtn);

    // Modal opens
    await waitFor(() => {
      expect(screen.getByRole('heading', { level: 2, name: /Neues Inserat|New ad/i })).toBeInTheDocument();
    });

    // Fill title and text
    const titleInput = screen.getByPlaceholderText(/z\. B\. Brennholz|e\.g\. Firewood/i);
    fireEvent.change(titleInput, { target: { value: 'Frische Äpfel abzugeben' } });

    const textInput = screen.getByTestId('ad-text-input');
    fireEvent.change(textInput, { target: { value: 'Bio-Äpfel aus dem eigenen Garten' } });

    // Save button
    fireEvent.click(screen.getByTestId('ad-submit-button'));

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith('upsert_ad', expect.objectContaining({
        ad: expect.objectContaining({
          kind: 'offer',
          title: 'Frische Äpfel abzugeben',
          text: 'Bio-Äpfel aus dem eigenen Garten',
          published: false,
        }),
      }));
    });
  });

  it('allows creating a local draft while card is unpublished and prompts to publish card when publishing the draft', async () => {
    const unpublishedProfileWithDraft: FrontendMyMarketProfile = {
      ...mockMyProfile,
      published: false,
      ads: [
        {
          id: 'draft-1',
          kind: 'offer',
          title: 'Lokaler Entwurf',
          publishedAt: nowSecs - 60,
          expiresAt: nowSecs + 86400 * 90,
          status: 'active',
          daysLeft: 90,
          allowInquiries: true,
          published: false,
        },
      ],
    };

    (invoke as Mock).mockImplementation((cmd: string) => {
      if (cmd === 'get_market_view') return Promise.resolve(mockSnapshot);
      if (cmd === 'get_my_market_profile') return Promise.resolve(unpublishedProfileWithDraft);
      if (cmd === 'set_card_published') {
        return Promise.resolve({ ...unpublishedProfileWithDraft, published: true });
      }
      if (cmd === 'set_ad_published') {
        return Promise.resolve({
          ...unpublishedProfileWithDraft,
          published: true,
          ads: [{ ...unpublishedProfileWithDraft.ads[0], published: true }],
        });
      }
      return Promise.resolve({});
    });

    render(<MarketplaceView initialTab="mine" />);

    await waitFor(() => {
      expect(screen.getByTestId('publish-ad-draft-1')).toBeInTheDocument();
    });

    // Clicking "Inserat aufgeben" opens editor directly without forcing card publish
    fireEvent.click(screen.getByTestId('create-ad-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('ad-publish-now-checkbox')).toBeDisabled();
    });
    fireEvent.click(screen.getByRole('button', { name: /^Abbrechen$|^Cancel$/i }));

    // Clicking "Veröffentlichen" on the draft prompts to publish business card + ad
    fireEvent.click(screen.getByTestId('publish-ad-draft-1'));

    await waitFor(() => {
      expect(screen.getByText(/Visitenkarte veröffentlichen\?|Publish business card\?/i)).toBeInTheDocument();
    });

    fireEvent.click(screen.getByRole('button', { name: /Beides veröffentlichen|Publish both/i }));

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith('set_ad_published', expect.objectContaining({
        id: 'draft-1',
        published: true,
        alsoPublishCard: true,
      }));
    });
  });

  it('triggers onBack when back button in header is clicked', async () => {
    const handleBack = vi.fn();
    render(<MarketplaceView onBack={handleBack} />);

    await waitFor(() => {
      expect(screen.getByRole('heading', { level: 1, name: /Marktplatz|Marketplace/i })).toBeInTheDocument();
    });

    const backBtn = screen.getByRole('button', { name: /Back|Zurück/i });
    expect(backBtn).toBeInTheDocument();
    fireEvent.click(backBtn);
    expect(handleBack).toHaveBeenCalledTimes(1);
  });

  it('triggers goBack from navigation when onBack prop is not provided', async () => {
    mockGoBack.mockClear();
    render(<MarketplaceView />);

    await waitFor(() => {
      expect(screen.getByRole('heading', { level: 1, name: /Marktplatz|Marketplace/i })).toBeInTheDocument();
    });

    const backBtn = screen.getByRole('button', { name: /Back|Zurück/i });
    expect(backBtn).toBeInTheDocument();
    fireEvent.click(backBtn);
    expect(mockGoBack).toHaveBeenCalledTimes(1);
  });

  it('shows 3-tier reach presets in Simple mode and hides expert storage controls', async () => {
    (invoke as Mock).mockImplementation((cmd: string) => {
      if (cmd === 'get_market_view') return Promise.resolve(mockSnapshot);
      if (cmd === 'get_my_market_profile') return Promise.resolve(mockMyProfile);
      if (cmd === 'get_app_config') {
        return Promise.resolve({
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
            autoBackupEnabled: true,
            syncBackupEnabled: true,
            backupSyncFolder: null,
            backupProtectionMode: null,
            marketSelectedSyncs: [],
            publicSyncs: [],
          },
          lifecycle: {
            pendingRestoreL2Reconciliation: false,
            backupDirty: false,
            lastBackupAt: null,
            lastSyncBackupAt: null,
          },
        });
      }
      if (cmd === 'get_reach_preset') {
        return Promise.resolve({
          ownListMaxHops: 2,
          cardMaxHops: 2,
          shareMinLevel: 1,
          mediaAutoLoadMaxHops: 2,
          wotShareViaSync: true,
        });
      }
      return Promise.resolve({});
    });

    render(
      <UiModeProvider initialMode="simple">
        <MarketplaceView />
      </UiModeProvider>
    );

    await waitFor(() => {
      expect(screen.getByRole('heading', { level: 1, name: /Marktplatz|Marketplace/i })).toBeInTheDocument();
    });

    fireEvent.click(screen.getByTestId('page-header-more-actions'));
    fireEvent.click(screen.getByTestId('toggle-marketplace-options-button'));

    await waitFor(() => {
      expect(screen.getByTestId('marketplace-options-panel')).toBeInTheDocument();
    });

    expect(screen.getByTestId('preset-option-near')).toBeInTheDocument();
    expect(screen.getByTestId('preset-option-medium')).toBeInTheDocument();
    expect(screen.getByTestId('preset-option-far')).toBeInTheDocument();
    expect(screen.queryByTestId('marketplace-options-inbound-section')).not.toBeInTheDocument();
    expect(screen.queryByTestId('validity-years-select')).not.toBeInTheDocument();
  });

  it('toggles marketplace options panel and allows changing market settings (Expert mode)', async () => {
    (invoke as Mock).mockImplementation((cmd: string) => {
      if (cmd === 'get_market_view') return Promise.resolve(mockSnapshot);
      if (cmd === 'get_my_market_profile') return Promise.resolve(mockMyProfile);
      if (cmd === 'get_app_config') {
        return Promise.resolve({
          uiPreferences: {
            uiMode: 'expert',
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
            autoBackupEnabled: true,
            syncBackupEnabled: true,
            backupSyncFolder: null,
            backupProtectionMode: null,
            marketSelectedSyncs: [],
            publicSyncs: [],
          },
          lifecycle: {
            pendingRestoreL2Reconciliation: false,
            backupDirty: false,
            lastBackupAt: null,
            lastSyncBackupAt: null,
          },
        });
      }
      if (cmd === 'get_reach_preset') {
        return Promise.resolve({
          ownListMaxHops: 2,
          cardMaxHops: 2,
          shareMinLevel: 1,
          mediaAutoLoadMaxHops: 2,
          wotShareViaSync: true,
        });
      }
      if (cmd === 'patch_ui_preferences') return Promise.resolve({});
      if (cmd === 'set_card_max_hops') return Promise.resolve(3);
      return Promise.resolve({});
    });

    render(
      <UiModeProvider initialMode="expert">
        <MarketplaceView />
      </UiModeProvider>
    );

    await waitFor(() => {
      expect(screen.getByRole('heading', { level: 1, name: /Marktplatz|Marketplace/i })).toBeInTheDocument();
    });

    // Options panel is initially closed and secondary buttons stay inside the header more menu
    expect(screen.queryByTestId('marketplace-options-panel')).not.toBeInTheDocument();
    expect(screen.queryByTestId('toggle-marketplace-options-button')).not.toBeInTheDocument();
    expect(screen.queryByTestId('refresh-marketplace-button')).not.toBeInTheDocument();

    // Open header more menu and toggle options
    fireEvent.click(screen.getByTestId('page-header-more-actions'));
    const toggleBtn = screen.getByTestId('toggle-marketplace-options-button');
    expect(toggleBtn).toBeInTheDocument();
    fireEvent.click(toggleBtn);

    // Options panel opens
    await waitFor(() => {
      expect(screen.getByTestId('marketplace-options-panel')).toBeInTheDocument();
    });

    expect(screen.getByTestId('marketplace-options-outbound-section')).toBeInTheDocument();
    expect(screen.getByTestId('marketplace-options-inbound-section')).toBeInTheDocument();
    expect(screen.getByText(/Unbekannte Personen im Marktplatz anzeigen|Show unknown people in marketplace/i)).toBeInTheDocument();

    // Test updating own profile maxHops in options panel (must invoke set_card_max_hops, not set_wot_max_hops)
    const outboundSection = screen.getByTestId('marketplace-options-outbound-section');
    const farBtn = within(outboundSection).getByTestId('preset-option-far');
    fireEvent.click(farBtn);

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith('set_card_max_hops', {
        maxHops: 3,
        password: undefined,
      });
    });
    expect(invoke).not.toHaveBeenCalledWith('set_wot_max_hops', expect.anything());

    // Toggle close via header more menu
    fireEvent.click(screen.getByTestId('page-header-more-actions'));
    fireEvent.click(screen.getByTestId('toggle-marketplace-options-button'));
    expect(screen.queryByTestId('marketplace-options-panel')).not.toBeInTheDocument();
  });

  it('shows skipped feedback instead of up-to-date toast when sync returns skippedWifiOnly', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation()!;
    (invoke as Mock).mockImplementation((cmd: string, args?: unknown) => {
      if (cmd === 'sync_market_channels') {
        return Promise.resolve({
          status: 'skippedWifiOnly',
          uploadedTo: 0,
          polledSyncs: 0,
          decryptedSlots: 0,
          importedCards: 0,
          importedWotLists: 0,
          errors: [],
        });
      }
      if (cmd === 'sync_post_channels') {
        return Promise.resolve({
          uploadedTo: 0,
          polledSyncs: 0,
          importedPayments: 0,
          importedReceipts: 0,
          importedSignatures: 0,
          newSignRequests: 0,
          newWotHandshakes: 0,
          newMessageThreads: 0,
          newThreadMessages: 0,
          errors: [],
        });
      }
      return baseImpl(cmd, args);
    });

    const toasts: Array<{ message: string; variant?: string }> = [];
    const onToast = (e: Event) => {
      toasts.push((e as CustomEvent<{ message: string; variant?: string }>).detail);
    };
    window.addEventListener('humoco:transient-sync-toast', onToast);
    try {
      render(<MarketplaceView />);
      fireEvent.click(await screen.findByTestId('page-header-more-actions'));
      const syncBtn = await screen.findByTestId('refresh-marketplace-button');
      fireEvent.click(syncBtn);

      await waitFor(() => {
        expect(
          toasts.some((item) => /WiFi only|nur im WLAN/i.test(item.message)),
        ).toBe(true);
      });
      expect(
        toasts.some((item) => /up to date|Alles aktuell/i.test(item.message)),
      ).toBe(false);
    } finally {
      window.removeEventListener('humoco:transient-sync-toast', onToast);
    }
  });

  it('displays error banner when initial load fails and dismisses it cleanly', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation()!;
    (invoke as Mock).mockImplementation((cmd: string, args?: unknown) => {
      if (cmd === 'get_market_view') {
        return Promise.reject(new Error('Database unavailable'));
      }
      return baseImpl(cmd, args);
    });

    render(<MarketplaceView />);

    expect(await screen.findByText('Database unavailable')).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: /Ausblenden|Dismiss/i }));
    expect(screen.queryByText('Database unavailable')).not.toBeInTheDocument();
  });

  it('handles manual sync errors, cooldown toast, empty up-to-date toast, and suppresses toast when newAds arrive', async () => {
    let syncStep = 0;
    const baseImpl = (invoke as Mock).getMockImplementation()!;
    (invoke as Mock).mockImplementation((cmd: string, args?: unknown) => {
      if (cmd === 'sync_market_channels') {
        syncStep += 1;
        if (syncStep === 1) {
          return Promise.resolve({
            status: 'completed',
            uploadedTo: 0,
            polledSyncs: 1,
            decryptedSlots: 0,
            importedCards: 0,
            newAds: 0,
            importedWotLists: 0,
            retryAfterSecs: 45,
            errors: ['Sync timeout'],
          });
        }
        if (syncStep === 2) {
          return Promise.resolve({
            status: 'skippedCooldown',
            uploadedTo: 0,
            polledSyncs: 0,
            decryptedSlots: 0,
            importedCards: 0,
            newAds: 0,
            importedWotLists: 0,
            errors: [],
          });
        }
        if (syncStep === 3) {
          return Promise.resolve({
            status: 'completed',
            uploadedTo: 0,
            polledSyncs: 1,
            decryptedSlots: 0,
            importedCards: 0,
            newAds: 0,
            importedWotLists: 0,
            errors: [],
          });
        }
        return Promise.resolve({
          status: 'completed',
          uploadedTo: 0,
          polledSyncs: 1,
          decryptedSlots: 0,
          importedCards: 0,
          newAds: 1,
          importedWotLists: 0,
          errors: [],
        });
      }
      if (cmd === 'sync_post_channels') {
        return Promise.resolve({
          uploadedTo: 0,
          polledSyncs: 0,
          importedPayments: 0,
          importedReceipts: 0,
          importedSignatures: 0,
          newSignRequests: 0,
          newWotHandshakes: 0,
          newMessageThreads: 0,
          newThreadMessages: 0,
          errors: [],
        });
      }
      return baseImpl(cmd, args);
    });

    const toasts: Array<{ message: string; variant?: string }> = [];
    const onToast = (e: Event) => {
      toasts.push((e as CustomEvent<{ message: string; variant?: string }>).detail);
    };
    window.addEventListener('humoco:transient-sync-toast', onToast);
    try {
      render(<MarketplaceView />);
      const triggerManualSync = async () => {
        fireEvent.click(await screen.findByTestId('page-header-more-actions'));
        fireEvent.click(await screen.findByTestId('refresh-marketplace-button'));
      };

      // 1) Error + retryAfterSecs
      await triggerManualSync();
      expect(await screen.findByText(/Sync timeout/i)).toBeInTheDocument();
      fireEvent.click(screen.getByRole('button', { name: /Ausblenden|Dismiss/i }));

      // 2) skippedCooldown
      await triggerManualSync();
      await waitFor(() => {
        expect(toasts.some((item) => /cooldown|Abkühlzeit|kürzlich durchgeführt/i.test(item.message))).toBe(true);
      });

      // 3) Empty clean sync -> up-to-date toast
      toasts.length = 0;
      await triggerManualSync();
      await waitFor(() => {
        expect(toasts.some((item) => /up to date|Alles aktuell/i.test(item.message))).toBe(true);
      });

      // 4) newAds: 1 -> NO up-to-date toast
      toasts.length = 0;
      await triggerManualSync();
      await waitFor(() => {
        expect(syncStep).toBe(4);
      });
      await Promise.resolve();
      expect(toasts.some((item) => /up to date|Alles aktuell/i.test(item.message))).toBe(false);
    } finally {
      window.removeEventListener('humoco:transient-sync-toast', onToast);
    }
  });

  it('wires Board Pay, Board Inquire with ad preselection, and redirects own board ad click to Mine tab', async () => {
    const boardWithOwn: FrontendMarketSnapshot = {
      ...mockSnapshot,
      board: [
        mockBoardItems[0],
        {
          ownerDid: 'did:key:z6MkuSelf',
          ownerName: 'Me Self',
          trust: 'trusted',
          isOwn: true,
          ad: { ...mockMyProfile.ads[0], id: 'ad-own-on-board', title: 'Eigenes Brett-Angebot' },
          daysLeft: 25,
        },
      ],
    };
    const baseImpl = (invoke as Mock).getMockImplementation()!;
    (invoke as Mock).mockImplementation((cmd: string, args?: unknown) => {
      if (cmd === 'get_market_view') return Promise.resolve(boardWithOwn);
      return baseImpl(cmd, args);
    });

    render(<MarketplaceView />);
    const aliceCard = await screen.findByTestId('ad-card-ad-alice-1');

    // Open Alice card detail modal -> Pay navigates to send_vouchers
    fireEvent.click(aliceCard);
    const payDialog = screen.getByRole('dialog');
    fireEvent.click(within(payDialog).getByRole('button', { name: /Gutschein senden|Send voucher/i }));
    expect(mockNavigate).toHaveBeenCalledWith({
      view: 'send_vouchers',
      initialRecipientId: 'did:key:z6MkuAlice',
    });

    // Reopen Alice card detail modal -> Inquire opens MarketPersonView with compose modal for her ad
    fireEvent.click(screen.getByTestId('ad-card-ad-alice-1'));
    const inquireDialog = screen.getByRole('dialog');
    fireEvent.click(within(inquireDialog).getByRole('button', { name: /^Anfragen$|^Inquire$/i }));
    expect(await screen.findByTestId('compose-context-label')).toHaveTextContent(
      /Bio Honey 500g/,
    );

    fireEvent.click(screen.getByRole('button', { name: /^Abbrechen$|^Cancel$/i }));
    fireEvent.click(screen.getByRole('button', { name: /Zurück|Back/i }));

    // Clicking owner button inside own board ad detail modal navigates directly to Mine tab
    const ownCard = await screen.findByTestId('ad-card-ad-own-on-board');
    fireEvent.click(ownCard);
    const ownDialog = screen.getByRole('dialog');
    fireEvent.click(within(ownDialog).getByTestId('ad-detail-owner-btn'));
    await waitFor(() => {
      expect(screen.getByTestId('my-published-card-summary')).toBeInTheDocument();
    });
  });

  it('opens filtered messages view when clicking message counter on own ad in Mine tab', async () => {
    const inboxWithAdThreads: FrontendPostInboxSummary = {
      ...mockInbox,
      messageThreads: [
        {
          threadId: 'thr-ad-own-1',
          counterpartyDid: 'did:key:z6MkuAlice',
          counterpartyName: 'Alice Honey Farm',
          isContact: true,
          context: { kind: 'ad', adId: 'my-ad-1', adTitle: 'Gartenarbeit am Wochenende' },
          createdAt: nowSecs - 600,
          updatedAt: nowSecs - 300,
          unread: true,
          replySyncs: [],
          messages: [
            { msgId: 'm1', sender: 'peer', text: 'Wann geht es los?', createdAt: nowSecs - 300 },
          ],
        },
      ],
    };

    const baseImpl = (invoke as Mock).getMockImplementation()!;
    (invoke as Mock).mockImplementation((cmd: string, args?: unknown) => {
      if (cmd === 'get_post_inbox_summary') return Promise.resolve(inboxWithAdThreads);
      return baseImpl(cmd, args);
    });

    render(<MarketplaceView initialTab="mine" />);
    const openMsgsBtn = await screen.findByTestId('ad-messages-pill-my-ad-1');
    expect(openMsgsBtn).toBeEnabled();
    expect(openMsgsBtn).toHaveTextContent(/1 · 1 (Neu|New)/i);
    expect(screen.queryByTestId('ad-messages-pill-ad-own-on-board')).not.toBeInTheDocument();
    fireEvent.click(openMsgsBtn);

    expect(mockNavigate).toHaveBeenCalledWith({
      view: 'messages',
      initialFilterAdId: 'my-ad-1',
    });
  });

  it('reacts to MY_PROFILE_UPDATED_EVENT and MARKET_CARD_UPDATED window events and ignores events after unmount', async () => {
    const { unmount } = render(<MarketplaceView initialTab="mine" />);
    await screen.findByTestId('my-published-card-summary');

    notifyMyProfileUpdated({
      ...mockMyProfile,
      profile: { ...mockMyProfile.profile, firstName: 'Updated', lastName: 'User' },
    });

    expect(await screen.findByText('Updated User')).toBeInTheDocument();

    (invoke as Mock).mockClear();
    emitAppEvent(APP_EVENTS.MARKET_CARD_UPDATED);
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith('get_market_view', {});
    });

    unmount();
    (invoke as Mock).mockClear();
    emitAppEvent(APP_EVENTS.MARKET_CARD_UPDATED);
    await Promise.resolve();
    expect(invoke).not.toHaveBeenCalledWith('get_market_view', {});
  });

  it('opens ProfileCardEditor on initialOpenEditor and invokes quick renew and delete_ad from MineTab', async () => {
    render(<MarketplaceView initialTab="mine" initialOpenEditor={true} />);

    expect(await screen.findByTestId('save-profile-card-button')).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: /^Abbrechen$|^Cancel$/i }));
    await waitFor(() => {
      expect(screen.queryByTestId('save-profile-card-button')).not.toBeInTheDocument();
    });

    fireEvent.click(screen.getByTestId('quick-renew-ad-my-ad-1'));
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith('renew_ad', {
        id: 'my-ad-1',
        durationDays: 90,
        password: undefined,
      });
    });

    const row = screen.getByTestId('my-active-ad-my-ad-1');
    fireEvent.click(within(row).getByTitle(/Löschen|Delete/i));
    fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: /^Löschen$|^Delete$/i }));

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith('delete_ad', {
        id: 'my-ad-1',
        password: undefined,
      });
    });
  });

  it('renders compact personal network size bar with 3-tier breakdown when WoT summary is available', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation()!;
    (invoke as Mock).mockImplementation((cmd: string, args?: unknown) => {
      if (cmd === 'get_wot_summary') {
        return Promise.resolve({
          ratedContactsCount: 4,
          verifiedHumansCount: 1,
          closeConfidantsCount: 2,
          friendsCount: 2,
          acquaintancesCount: 0,
          extendedReachableCount: 15,
          friendsOfFriendsCount: 9,
          furtherReachableCount: 6,
          reachableNetworkCount: 19,
          importedPeerListsCount: 4,
          ownListVersion: 1,
          ownListMaxHops: 3,
          providerFiltersCount: 0,
        });
      }
      return baseImpl(cmd, args);
    });

    render(<MarketplaceView />);

    const pill = await screen.findByTestId('wot-trust-circle-compact');
    expect(within(pill).getByTestId('wot-trust-circle-total')).toHaveTextContent(/19/);
    expect(pill).toHaveAttribute('aria-expanded', 'false');
    expect(pill).toHaveAttribute('title', expect.stringMatching(/4.*\+9.*\+6/));
    expect(screen.queryByTestId('wot-trust-circle-details')).not.toBeInTheDocument();

    fireEvent.click(pill);
    expect(pill).toHaveAttribute('aria-expanded', 'true');
    const details = screen.getByTestId('wot-trust-circle-details');
    expect(within(details).getByTestId('wot-trust-circle-direct')).toHaveTextContent(/4/);
    expect(within(details).getByTestId('wot-trust-circle-hop2')).toHaveTextContent(/\+9/);
    expect(within(details).getByTestId('wot-trust-circle-hop3')).toHaveTextContent(/\+6/);
    expect(within(details).getByTestId('wot-mini-graphic')).toBeInTheDocument();

    fireEvent.click(pill);
    expect(screen.queryByTestId('wot-trust-circle-details')).not.toBeInTheDocument();
  });

  it('MarketplaceOptionsPanel forwards protectAction to ReachPresetSelector on preset selection', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation()!;
    (invoke as Mock).mockImplementation((cmd: string, args?: unknown) => {
      if (cmd === 'set_card_max_hops') {
        return Promise.resolve(1);
      }
      if (cmd === 'get_reach_preset') {
        return Promise.resolve({
          ownListMaxHops: 2,
          cardMaxHops: 2,
          shareMinLevel: 1,
          mediaAutoLoadMaxHops: 2,
          wotShareViaSync: true,
        });
      }
      return baseImpl(cmd, args);
    });

    render(
      <UiModeProvider initialMode="simple">
        <MarketplaceView />
      </UiModeProvider>
    );

    fireEvent.click(await screen.findByTestId('page-header-more-actions'));
    fireEvent.click(await screen.findByTestId('toggle-marketplace-options-button'));
    const nearBtn = await screen.findByTestId('preset-option-near');

    mockProtectAction.mockImplementationOnce(async (cb) => cb('mkt-pw'));
    fireEvent.click(nearBtn);

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith('set_card_max_hops', {
        maxHops: 1,
        password: 'mkt-pw',
      });
    });
    expect(invoke).not.toHaveBeenCalledWith('set_wot_max_hops', expect.anything());
  });

  it('surfaces marketShowUnknown in simple mode and supports muting and unmuting a person', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation()!;
    let currentMutedDids: string[] = [];

    (invoke as Mock).mockImplementation((cmd: string, args?: unknown) => {
      if (cmd === 'get_app_config') {
        return Promise.resolve({
          uiPreferences: {
            uiMode: 'simple',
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
            mutedMarketDids: currentMutedDids,
          },
          securityPolicy: {
            sessionTimeoutSeconds: 900,
            privacyDefault: 'ask',
            devModeUnlocked: false,
            autoBackupEnabled: false,
            syncBackupEnabled: false,
            marketSelectedSyncs: [],
            publicSyncs: [],
          },
          lifecycle: {
            pendingRestoreL2Reconciliation: false,
            backupDirty: false,
          },
        } as AppConfigDto);
      }
      if (cmd === 'patch_ui_preferences') {
        const patchArgs = args as { patch?: { mutedMarketDids?: string[] } };
        if (patchArgs?.patch?.mutedMarketDids !== undefined) {
          currentMutedDids = patchArgs.patch.mutedMarketDids;
        }
        return Promise.resolve({
          uiMode: 'simple',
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
          mutedMarketDids: currentMutedDids,
        });
      }
      if (cmd === 'get_market_view') {
        const filteredBoard = mockBoardItems.filter(
          (item) => !currentMutedDids.includes(item.ownerDid),
        );
        const filteredPeople = mockPeople.filter(
          (p) => !currentMutedDids.includes(p.did),
        );
        const mutedPeople = currentMutedDids.map((did) => ({
          did,
          displayName: did === 'did:key:z6MkuBob' ? 'Bob Carpentry' : '',
        }));
        return Promise.resolve({
          board: filteredBoard,
          people: filteredPeople,
          mutedPeople,
          storedCardCount: 2,
          now: nowSecs,
        } as FrontendMarketSnapshot);
      }
      return baseImpl(cmd, args);
    });

    render(
      <UiModeProvider initialMode="simple">
        <MarketplaceView />
      </UiModeProvider>
    );

    const bobAdCard = await screen.findByTestId('ad-card-ad-bob-1');
    expect(within(bobAdCard).queryByTestId('ad-mute-person-btn')).not.toBeInTheDocument();

    // Open Bob's ad detail modal and navigate into Bob's person view to block as spam
    fireEvent.click(bobAdCard);
    const bobAdDialog = screen.getByRole('dialog');
    fireEvent.click(within(bobAdDialog).getByTestId('ad-detail-owner-btn'));
    const blockBtn = await screen.findByTestId('market-person-mute-btn');
    fireEvent.click(blockBtn);

    // Honest spam-blocking confirmation modal appears
    const dialog = screen.getByRole('dialog');
    expect(within(dialog).getByText(/Als Spam blockieren\?|Block as spam\?/i)).toBeInTheDocument();
    expect(
      within(dialog).getByText(/Adressbuch und Gutscheine bleiben|address book contacts and vouchers remain/i),
    ).toBeInTheDocument();
    fireEvent.click(
      within(dialog).getByRole('button', { name: /^Als Spam blockieren$|^Block as spam$/i }),
    );

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith('patch_ui_preferences', {
        patch: { mutedMarketDids: ['did:key:z6MkuBob'] },
        password: undefined,
      });
    });
    await waitFor(() => {
      expect(screen.queryByTestId('ad-card-ad-bob-1')).not.toBeInTheDocument();
    });

    // Open options in Simple Mode: marketShowUnknown AND muted people list are both accessible
    fireEvent.click(screen.getByTestId('page-header-more-actions'));
    fireEvent.click(screen.getByTestId('toggle-marketplace-options-button'));
    expect(await screen.findByLabelText(/Unbekannte Personen im Marktplatz anzeigen|Show unknown people in marketplace/i)).toBeInTheDocument();
    const mutedRow = await screen.findByTestId('muted-person-row-did:key:z6MkuBob');
    expect(mutedRow).toHaveTextContent('Bob Carpentry');

    fireEvent.click(screen.getByTestId('unmute-person-btn-did:key:z6MkuBob'));
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith('patch_ui_preferences', {
        patch: { mutedMarketDids: [] },
        password: undefined,
      });
    });
    expect(await screen.findByTestId('ad-card-ad-bob-1')).toBeInTheDocument();
  });

  it('shows narrow-WoT mismatch hint without sync link when cardMaxHops=3, ownListMaxHops=1, wotShareViaSync=true', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation()!;
    (invoke as Mock).mockImplementation((cmd: string, args?: unknown) => {
      if (cmd === 'get_reach_preset') {
        return Promise.resolve({
          ownListMaxHops: 1,
          cardMaxHops: 3,
          shareMinLevel: 1,
          mediaAutoLoadMaxHops: 2,
          wotShareViaSync: true,
        });
      }
      return baseImpl(cmd, args);
    });

    render(
      <UiModeProvider initialMode="simple">
        <MarketplaceView />
      </UiModeProvider>
    );

    fireEvent.click(await screen.findByTestId('page-header-more-actions'));
    fireEvent.click(await screen.findByTestId('toggle-marketplace-options-button'));
    const hint = await screen.findByTestId('reach-marketplace-wot-hint');
    expect(hint).toHaveTextContent(/nur im engen Kreis geteilt|shared only with direct contacts/i);
    expect(screen.queryByTestId('reach-open-sync-settings-link')).not.toBeInTheDocument();
  });

  it('shows WoT-sync-disabled mismatch hint with sync settings link when cardMaxHops=3, ownListMaxHops=2, wotShareViaSync=false', async () => {
    mockNavigateToSettingsSection.mockClear();
    const baseImpl = (invoke as Mock).getMockImplementation()!;
    (invoke as Mock).mockImplementation((cmd: string, args?: unknown) => {
      if (cmd === 'get_reach_preset') {
        return Promise.resolve({
          ownListMaxHops: 2,
          cardMaxHops: 3,
          shareMinLevel: 1,
          mediaAutoLoadMaxHops: 2,
          wotShareViaSync: false,
        });
      }
      return baseImpl(cmd, args);
    });

    render(
      <UiModeProvider initialMode="simple">
        <MarketplaceView />
      </UiModeProvider>
    );

    fireEvent.click(await screen.findByTestId('page-header-more-actions'));
    fireEvent.click(await screen.findByTestId('toggle-marketplace-options-button'));
    const hint = await screen.findByTestId('reach-marketplace-wot-hint');
    expect(hint).toHaveTextContent(/Sync-Einstellungen deaktiviert|turned off in your sync settings/i);

    const linkBtn = screen.getByTestId('reach-open-sync-settings-link');
    fireEvent.click(linkBtn);
    expect(mockNavigateToSettingsSection).toHaveBeenCalledWith('sync');
  });

  it('hides mismatch hint when cardMaxHops=3 and ownListMaxHops=2 with wotShareViaSync=true', async () => {
    const baseImpl = (invoke as Mock).getMockImplementation()!;
    (invoke as Mock).mockImplementation((cmd: string, args?: unknown) => {
      if (cmd === 'get_reach_preset') {
        return Promise.resolve({
          ownListMaxHops: 2,
          cardMaxHops: 3,
          shareMinLevel: 1,
          mediaAutoLoadMaxHops: 2,
          wotShareViaSync: true,
        });
      }
      return baseImpl(cmd, args);
    });

    render(
      <UiModeProvider initialMode="simple">
        <MarketplaceView />
      </UiModeProvider>
    );

    fireEvent.click(await screen.findByTestId('page-header-more-actions'));
    fireEvent.click(await screen.findByTestId('toggle-marketplace-options-button'));
    expect(await screen.findByTestId('reach-far-privacy-hint')).toBeInTheDocument();
    expect(screen.queryByTestId('reach-marketplace-wot-hint')).not.toBeInTheDocument();
  });

  it('hides mismatch hint when lowering cardMaxHops from 3 to 2 while ownListMaxHops stays 1', async () => {
    let cardHops = 3;
    const baseImpl = (invoke as Mock).getMockImplementation()!;
    (invoke as Mock).mockImplementation((cmd: string, args?: unknown) => {
      if (cmd === 'get_reach_preset') {
        return Promise.resolve({
          ownListMaxHops: 1,
          cardMaxHops: cardHops,
          shareMinLevel: 1,
          mediaAutoLoadMaxHops: 2,
          wotShareViaSync: true,
        });
      }
      if (cmd === 'set_card_max_hops') {
        cardHops = 2;
        return Promise.resolve(2);
      }
      return baseImpl(cmd, args);
    });

    render(
      <UiModeProvider initialMode="simple">
        <MarketplaceView />
      </UiModeProvider>
    );

    fireEvent.click(await screen.findByTestId('page-header-more-actions'));
    fireEvent.click(await screen.findByTestId('toggle-marketplace-options-button'));
    // Positive baseline proving hydration completed before transition
    expect(await screen.findByTestId('reach-marketplace-wot-hint')).toBeInTheDocument();
    expect(screen.getByTestId('reach-far-privacy-hint')).toBeInTheDocument();

    const mktSelector = screen.getByTestId('reach-selector-marketplace');
    fireEvent.click(within(mktSelector).getByTestId('preset-option-medium'));

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith('set_card_max_hops', {
        maxHops: 2,
        password: undefined,
      });
      expect(screen.queryByTestId('reach-far-privacy-hint')).not.toBeInTheDocument();
      expect(screen.queryByTestId('reach-marketplace-wot-hint')).not.toBeInTheDocument();
    });
  });

  it('clears initial loading state when SYNC_STATUS_UPDATED_EVENT supersedes the initial fetch in flight', async () => {
    let resolveFirst!: (val: FrontendMarketSnapshot) => void;
    let calls = 0;
    const baseImpl = (invoke as Mock).getMockImplementation()!;
    (invoke as Mock).mockImplementation((cmd: string, args?: unknown) => {
      if (cmd === 'get_market_view') {
        calls += 1;
        if (calls === 1) {
          return new Promise<FrontendMarketSnapshot>((resolve) => {
            resolveFirst = resolve;
          });
        }
        return Promise.resolve(mockSnapshot);
      }
      return baseImpl(cmd, args);
    });

    render(<MarketplaceView />);
    expect(screen.getByText(/Laden|Loading/i)).toBeInTheDocument();

    act(() => {
      notifySyncStatusUpdated();
    });

    await waitFor(() => {
      expect(calls).toBeGreaterThanOrEqual(2);
    });

    await act(async () => {
      resolveFirst(mockSnapshot);
    });

    expect(await screen.findByText('Bio Honey 500g')).toBeInTheDocument();
    expect(screen.queryByText(/^Laden\.\.\.$|^Loading\.\.\.$/i)).not.toBeInTheDocument();
  });

  it('MineTab renders mine-expiring-ads-chip strictly for published active non-event ads with daysLeft <= 14', () => {
    const emptyInbox: FrontendPostInboxSummary = {
      pendingWotHandshakes: [],
      pendingSignRequests: [],
      pendingPaymentRequests: [],
      messageThreads: [],
      unacknowledgedPayments: [],
    };
    const baseMyProfile: FrontendMyMarketProfile = {
      profile: { id: 'did:key:zSelf', firstName: 'Alice' },
      visibility: {
        name: 'everyone',
        organization: 'everyone',
        community: 'everyone',
        city: 'everyone',
        url: 'everyone',
        picture: 'everyone',
        street: 'contacts',
        email: 'contacts',
        phone: 'contacts',
        coordinates: 'contacts',
        gender: 'nobody',
      },
      skills: [],
      ads: [
        {
          id: 'ad-expiring',
          kind: 'offer',
          title: 'Honey Expiring',
          publishedAt: 100,
          expiresAt: 200,
          allowInquiries: true,
          status: 'active',
          daysLeft: 14,
          published: true,
        },
        {
          id: 'ad-fresh',
          kind: 'offer',
          title: 'Bread Fresh',
          publishedAt: 100,
          expiresAt: 500,
          allowInquiries: true,
          status: 'active',
          daysLeft: 15,
          published: true,
        },
        {
          id: 'ad-event',
          kind: 'event',
          title: 'Market Meetup',
          publishedAt: 100,
          expiresAt: 200,
          eventAt: Math.floor(Date.now() / 1000) + 86400,
          allowInquiries: true,
          status: 'active',
          daysLeft: 2,
          published: true,
        },
        {
          id: 'ad-draft',
          kind: 'request',
          title: 'Draft Request',
          publishedAt: 100,
          expiresAt: 200,
          allowInquiries: true,
          status: 'active',
          daysLeft: 3,
          published: false,
        },
      ],
      maxHops: 2,
      validityYears: 2,
      allowInquiries: true,
      published: true,
      qrIsPartial: false,
    };

    const { rerender } = render(
      <UiModeProvider initialMode="simple">
        <MineTab
          myProfile={baseMyProfile}
          inbox={emptyInbox}
          onOpenProfileEditor={vi.fn()}
          onOpenShareCard={vi.fn()}
          onTogglePublished={vi.fn().mockResolvedValue(undefined)}
          onCreateAd={vi.fn()}
          onEditAd={vi.fn()}
          onRenewAd={vi.fn()}
          onDeleteAd={vi.fn().mockResolvedValue(undefined)}
        />
      </UiModeProvider>
    );

    const chip = screen.getByTestId('mine-expiring-ads-chip');
    expect(chip).toHaveTextContent(/1 läuft bald ab|1 expiring soon/i);
    expect(screen.getByTestId('my-active-ad-ad-expiring').className).toContain('border-amber-300');
    expect(screen.getByTestId('my-active-ad-ad-fresh').className).not.toContain('border-amber-300');

    // Removing the daysLeft <= 14 offer removes the chip cleanly
    rerender(
      <UiModeProvider initialMode="simple">
        <MineTab
          myProfile={{
            ...baseMyProfile,
            ads: baseMyProfile.ads.filter((a) => a.id !== 'ad-expiring'),
          }}
          inbox={emptyInbox}
          onOpenProfileEditor={vi.fn()}
          onOpenShareCard={vi.fn()}
          onTogglePublished={vi.fn().mockResolvedValue(undefined)}
          onCreateAd={vi.fn()}
          onEditAd={vi.fn()}
          onRenewAd={vi.fn()}
          onDeleteAd={vi.fn().mockResolvedValue(undefined)}
        />
      </UiModeProvider>
    );
    expect(screen.queryByTestId('mine-expiring-ads-chip')).not.toBeInTheDocument();
  });

  it('signals busy state on page-header-more-actions while manual marketplace sync is in flight', async () => {
    let resolveSync!: (val: unknown) => void;
    const baseImpl = (invoke as Mock).getMockImplementation()!;
    (invoke as Mock).mockImplementation((cmd: string, args?: unknown) => {
      if (cmd === 'sync_market_channels') {
        return new Promise((resolve) => {
          resolveSync = resolve;
        });
      }
      if (cmd === 'sync_post_channels') {
        return Promise.resolve({
          uploadedTo: 0,
          polledSyncs: 0,
          importedPayments: 0,
          importedReceipts: 0,
          importedSignatures: 0,
          newSignRequests: 0,
          newWotHandshakes: 0,
          newMessageThreads: 0,
          newThreadMessages: 0,
          errors: [],
        });
      }
      return baseImpl(cmd, args);
    });

    render(<MarketplaceView />);

    const moreBtn = await screen.findByTestId('page-header-more-actions');
    expect(moreBtn).not.toHaveAttribute('aria-busy');

    fireEvent.click(moreBtn);
    fireEvent.click(screen.getByTestId('refresh-marketplace-button'));

    await waitFor(() => {
      expect(screen.getByTestId('page-header-more-actions')).toHaveAttribute('aria-busy', 'true');
    });

    await act(async () => {
      resolveSync({
        status: 'completed',
        uploadedTo: 0,
        polledSyncs: 1,
        decryptedSlots: 0,
        importedCards: 0,
        newAds: 0,
        importedWotLists: 0,
        errors: [],
      });
    });

    await waitFor(() => {
      expect(screen.getByTestId('page-header-more-actions')).not.toHaveAttribute('aria-busy');
    });
  });
});
