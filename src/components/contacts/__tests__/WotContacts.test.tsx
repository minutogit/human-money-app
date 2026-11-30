import { render, screen, waitFor, fireEvent } from '@testing-library/react';
import { describe, it, expect, beforeEach, vi, Mock } from 'vitest';
import ContactDialog from '../ContactDialog';
import AddressBook from '../AddressBook';
import { ReceiveView } from '../../transfer/ReceiveView';
import { UiModeProvider } from '../../../context/UiModeContext';
import { invoke } from '@tauri-apps/api/core';
import { open, save } from '@tauri-apps/plugin-dialog';
import { readFile, writeFile } from '@tauri-apps/plugin-fs';
import { openUrl } from '@tauri-apps/plugin-opener';
import { Contact, WotSummaryDto, WotImportResultDto, WotProviderDto } from '../../../types';

vi.mock('../../../context/SessionContext', () => {
  const protectAction = vi.fn(async (action) => await action(undefined));
  return {
    useSession: () => ({ protectAction }),
    useOptionalSession: () => ({ protectAction }),
  };
});

vi.mock('../../../utils/log', () => ({
  logger: {
    debug: vi.fn(),
    info: vi.fn(),
    error: vi.fn(),
    warn: vi.fn(),
  },
}));

describe('WoT Contacts & Trust Ratings', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    localStorage.clear();
  });

  describe('ContactDialog', () => {
    it('collapses empty Tags & Notes for new contacts and localizes Friends, Business, Favorites without Trusted', () => {
      render(
        <ContactDialog
          isOpen={true}
          onClose={vi.fn()}
          onSave={vi.fn()}
        />
      );

      // Tags & Notes section starts collapsed when contact has no tags or notes
      expect(screen.queryByTestId('contact-tags-notes-content')).not.toBeInTheDocument();
      fireEvent.click(screen.getByTestId('contact-tags-notes-toggle'));
      expect(screen.getByTestId('contact-tags-notes-content')).toBeInTheDocument();

      // Predefined tags are localized without "Trusted"
      expect(screen.getByRole('button', { name: /^(Freunde|Friends)$/i })).toBeInTheDocument();
      expect(screen.getByRole('button', { name: /^(Geschäftlich|Business)$/i })).toBeInTheDocument();
      expect(screen.getByRole('button', { name: /^(Favoriten|Favorites)$/i })).toBeInTheDocument();
      expect(screen.queryByRole('button', { name: /^Trusted$/i })).not.toBeInTheDocument();
    });

    it('auto-opens Tags & Notes and preserves "Trusted" tag when present in an existing contact', () => {
      const existing: Contact = {
        did: 'did:key:zTrustedUser',
        profile: { id: 'did:key:zTrustedUser', firstName: 'Alice' },
        tags: ['Trusted', 'Friends'],
        addedAt: '2024-01-01T00:00:00Z',
      };

      render(
        <ContactDialog
          isOpen={true}
          onClose={vi.fn()}
          onSave={vi.fn()}
          existingContact={existing}
        />
      );

      // Auto-opened because existingContact already has tags, keeping "Trusted" accessible
      expect(screen.getByTestId('contact-tags-notes-content')).toBeInTheDocument();
      expect(screen.getByRole('button', { name: /^Trusted$/i })).toBeInTheDocument();
    });

    it('selecting Close Confidant sets trustLevel: 3 and default desiredHops: null', async () => {
      const onSaveMock = vi.fn().mockResolvedValue(undefined);

      render(
        <ContactDialog
          isOpen={true}
          onClose={vi.fn()}
          onSave={onSaveMock}
          initialDid="did:key:zAliceConfidant"
        />
      );

      // Find the trust level 3 option (either by translation text or key)
      const level3Btn = screen.getByText(/contacts\.trustLevel3|Close Confidant/i).closest('button');
      expect(level3Btn).toBeInTheDocument();
      fireEvent.click(level3Btn!);

      // Reachability section was removed from per-contact dialog (managed globally)
      expect(screen.queryByText(/contacts\.reachabilityLabel|Recommendation Reach/i)).not.toBeInTheDocument();

      // Click save
      const saveBtn = screen.getByText(/contacts\.saveContact|Save Contact/i);
      fireEvent.click(saveBtn);

      await waitFor(() => {
        expect(onSaveMock).toHaveBeenCalledTimes(1);
        const savedContact: Contact = onSaveMock.mock.calls[0][0];
        expect(savedContact.trustLevel).toBe(3);
        expect(savedContact.desiredHops).toBeNull();
      });
    });


    it('selecting Real Person sets trustLevel: 0 and desiredHops: 0', async () => {
      const onSaveMock = vi.fn().mockResolvedValue(undefined);

      render(
        <ContactDialog
          isOpen={true}
          onClose={vi.fn()}
          onSave={onSaveMock}
          initialDid="did:key:zBobRealPerson"
        />
      );

      // Find trust level 0 option
      const level0Btn = screen.getByText(/contacts\.trustLevel0|Real Person|Verified as human|Als Mensch bestätigt/i).closest('button');
      expect(level0Btn).toBeInTheDocument();
      fireEvent.click(level0Btn!);

      // Reachability section should NOT be visible for level 0
      expect(screen.queryByText(/contacts\.reachabilityLabel|Recommendation Reach/i)).not.toBeInTheDocument();

      // Click save
      const saveBtn = screen.getByText(/contacts\.saveContact|Save Contact/i);
      fireEvent.click(saveBtn);

      await waitFor(() => {
        expect(onSaveMock).toHaveBeenCalledTimes(1);
        const savedContact: Contact = onSaveMock.mock.calls[0][0];
        expect(savedContact.trustLevel).toBe(0);
        expect(savedContact.desiredHops).toBe(0);
      });
    });

    it('unrated contact has trustLevel: null and desiredHops: null', async () => {
      const onSaveMock = vi.fn().mockResolvedValue(undefined);

      render(
        <ContactDialog
          isOpen={true}
          onClose={vi.fn()}
          onSave={onSaveMock}
          initialDid="did:key:zCharlieUnrated"
        />
      );

      // Unrated is default for new contact
      const saveBtn = screen.getByText(/contacts\.saveContact|Save Contact/i);
      fireEvent.click(saveBtn);

      await waitFor(() => {
        expect(onSaveMock).toHaveBeenCalledTimes(1);
        const savedContact: Contact = onSaveMock.mock.calls[0][0];
        expect(savedContact.trustLevel).toBeNull();
        expect(savedContact.desiredHops).toBeNull();
      });
    });

    it('previews permission gain when trust level is upgraded', async () => {
      (invoke as Mock).mockImplementation((cmd: string) => {
        if (cmd === 'preview_contact_trust_change') {
          return Promise.resolve({
            canReadMyMarketBefore: false,
            canReadMyMarketAfter: true,
            canWriteMySyncBefore: false,
            canWriteMySyncAfter: true,
            canReadMyWotBefore: false,
            canReadMyWotAfter: true,
          });
        }
        return Promise.resolve(undefined);
      });

      render(
        <ContactDialog
          isOpen={true}
          onClose={vi.fn()}
          onSave={vi.fn()}
          initialDid="did:key:zDavePartner"
        />
      );

      // Click Trust Level 2 (Good Contact / Guter Kontakt)
      const level2Btn = screen.getAllByText(/contacts\.trustLevel2|Good Contact|Friend|Freund/i).find(el => el.closest('button'))?.closest('button');
      expect(level2Btn).toBeInTheDocument();
      fireEvent.click(level2Btn!);

      await waitFor(() => {
        expect(invoke).toHaveBeenCalledWith('preview_contact_trust_change', expect.objectContaining({
          did: 'did:key:zDavePartner',
          newLevel: 2,
        }));
      });

      // Verify inline notices
      await waitFor(() => {
        expect(screen.getByTestId('trust-preview-gain-read')).toBeInTheDocument();
        expect(screen.getByTestId('trust-preview-gain-write')).toBeInTheDocument();
        expect(screen.getByTestId('trust-preview-gain-wot')).toBeInTheDocument();
      });
    });

    it('previews permission loss when trust level is downgraded', async () => {
      (invoke as Mock).mockImplementation((cmd: string) => {
        if (cmd === 'preview_contact_trust_change') {
          return Promise.resolve({
            canReadMyMarketBefore: true,
            canReadMyMarketAfter: false,
            canWriteMySyncBefore: true,
            canWriteMySyncAfter: false,
            canReadMyWotBefore: true,
            canReadMyWotAfter: false,
          });
        }
        return Promise.resolve(undefined);
      });

      const existing: Contact = {
        did: 'did:key:zEveTrusted',
        profile: { id: 'did:key:zEveTrusted', firstName: 'Eve' },
        tags: [],
        addedAt: '2024-01-01T00:00:00Z',
        trustLevel: 2,
      };

      render(
        <ContactDialog
          isOpen={true}
          onClose={vi.fn()}
          onSave={vi.fn()}
          existingContact={existing}
        />
      );

      // Expand collapsed trust options for already-rated contact, then downgrade to Level 0
      fireEvent.click(screen.getByTestId('trust-level-collapsed-summary'));
      const level0Btn = screen.getByText(/contacts\.trustLevel0|Real Person|Verified as human|Als Mensch bestätigt/i).closest('button');
      expect(level0Btn).toBeInTheDocument();
      fireEvent.click(level0Btn!);

      await waitFor(() => {
        expect(invoke).toHaveBeenCalledWith('preview_contact_trust_change', expect.objectContaining({
          did: 'did:key:zEveTrusted',
          newLevel: 0,
        }));
      });

      // Verify inline notices
      await waitFor(() => {
        expect(screen.getByTestId('trust-preview-lose-read')).toBeInTheDocument();
        expect(screen.getByTestId('trust-preview-lose-write')).toBeInTheDocument();
        expect(screen.getByTestId('trust-preview-lose-wot')).toBeInTheDocument();
      });
    });

    it('blocks saving own active profile DID and skips trust preview', async () => {
      const onSaveMock = vi.fn().mockResolvedValue(undefined);
      (invoke as Mock).mockImplementation((cmd: string) => {
        if (cmd === 'get_user_id') return Promise.resolve('did:key:z6MkOwnActive');
        if (cmd === 'get_contacts') return Promise.resolve([]);
        return Promise.resolve(undefined);
      });

      render(
        <ContactDialog
          isOpen={true}
          onClose={vi.fn()}
          onSave={onSaveMock}
          initialDid="did:key:z6MkOwnActive"
        />
      );

      await waitFor(() => {
        expect(screen.getByTestId('self-active-profile-warning')).toHaveTextContent(
          'This is your currently active own profile.'
        );
      });

      const saveBtn = screen.getByRole('button', { name: /Save Contact/i });
      expect(saveBtn).toBeDisabled();
      fireEvent.click(saveBtn);

      expect(onSaveMock).not.toHaveBeenCalled();
      expect(invoke).not.toHaveBeenCalledWith('preview_contact_trust_change', expect.anything());
    });

    it('disables self-rating and forces null trustLevel for own subaccount sharing canonical root key', async () => {
      const onSaveMock = vi.fn().mockResolvedValue(undefined);
      (invoke as Mock).mockImplementation((cmd: string) => {
        if (cmd === 'get_user_id') return Promise.resolve('did:key:z6MkOwnRoot');
        if (cmd === 'get_contacts') return Promise.resolve([]);
        return Promise.resolve(undefined);
      });

      render(
        <ContactDialog
          isOpen={true}
          onClose={vi.fn()}
          onSave={onSaveMock}
          initialDid="shop:abc@did:key:z6MkOwnRoot"
        />
      );

      await waitFor(() => {
        expect(screen.getByTestId('own-subaccount-trust-notice')).toHaveTextContent(
          'Own subaccount detected'
        );
      });

      expect(screen.queryByText(/Close Confidant/i)).toBeNull();
      expect(invoke).not.toHaveBeenCalledWith('preview_contact_trust_change', expect.anything());

      fireEvent.click(screen.getByRole('button', { name: /Save Contact/i }));

      await waitFor(() => {
        expect(onSaveMock).toHaveBeenCalledWith(
          expect.objectContaining({
            did: 'shop:abc@did:key:z6MkOwnRoot',
            trustLevel: null,
            desiredHops: null,
          })
        );
      });
    });

    it('inherits trust level from existing sibling-prefix contact sharing the same canonical root key', async () => {
      const onSaveMock = vi.fn().mockResolvedValue(undefined);
      (invoke as Mock).mockImplementation((cmd: string) => {
        if (cmd === 'get_user_id') return Promise.resolve('did:key:z6MkOtherSelf');
        if (cmd === 'get_contacts') {
          return Promise.resolve([
            {
              did: 'laden:abc@did:key:z6MkAliceRoot',
              profile: { id: 'laden:abc@did:key:z6MkAliceRoot', firstName: 'Alice' },
              tags: [],
              trustLevel: 2,
              addedAt: '2024-01-01T00:00:00Z',
            },
          ]);
        }
        return Promise.resolve(undefined);
      });

      render(
        <ContactDialog
          isOpen={true}
          onClose={vi.fn()}
          onSave={onSaveMock}
          initialDid="privat:def@did:key:z6MkAliceRoot"
        />
      );

      await waitFor(() => {
        expect(screen.getByTestId('sibling-prefix-trust-notice')).toHaveTextContent(
          'You already saved "Alice" under the same base key.'
        );
      });

      fireEvent.click(screen.getByRole('button', { name: /Save Contact/i }));

      await waitFor(() => {
        expect(onSaveMock).toHaveBeenCalledWith(
          expect.objectContaining({
            did: 'privat:def@did:key:z6MkAliceRoot',
            trustLevel: 2,
            desiredHops: null,
          })
        );
      });
    });

    it('keeps dialog open and displays error when onSave rejects', async () => {
      const onCloseMock = vi.fn();
      const onSaveMock = vi.fn().mockRejectedValue(new Error('Database write failed'));
      (invoke as Mock).mockImplementation((cmd: string) => {
        if (cmd === 'get_user_id') return Promise.resolve('did:key:z6MkOtherSelf');
        if (cmd === 'get_contacts') return Promise.resolve([]);
        return Promise.resolve(undefined);
      });

      render(
        <ContactDialog
          isOpen={true}
          onClose={onCloseMock}
          onSave={onSaveMock}
          initialDid="did:key:z6MkFailSave"
        />
      );

      fireEvent.click(screen.getByRole('button', { name: /Save Contact/i }));

      await waitFor(() => {
        expect(screen.getByText('Database write failed')).toBeInTheDocument();
      });
      expect(onCloseMock).not.toHaveBeenCalled();
    });
  });

  describe('AddressBook Component', () => {
    const mockSummary: WotSummaryDto = {
      ratedContactsCount: 5,
      verifiedHumansCount: 2,
      closeConfidantsCount: 3,
      importedPeerListsCount: 2,
      ownListVersion: 1,
    };

    const mockContacts: Contact[] = [
      {
        did: 'did:key:zAliceConfidant',
        profile: { id: 'did:key:zAliceConfidant', firstName: 'Alice' },
        tags: ['Friends'],
        addedAt: '2024-01-01T00:00:00Z',
        trustLevel: 3,
        desiredHops: 3,
        hasPeerList: true,
      },
      {
        did: 'did:key:zBobReal',
        profile: { id: 'did:key:zBobReal', firstName: 'Bob' },
        tags: [],
        addedAt: '2024-01-02T00:00:00Z',
        trustLevel: 0,
        desiredHops: 0,
        hasPeerList: false,
      },
    ];

    it('loads and displays contact card trust pills and synced peer list badge', async () => {
      (invoke as unknown as Mock).mockImplementation((cmd: string) => {
        if (cmd === 'get_contacts') return Promise.resolve(mockContacts);
        if (cmd === 'get_wot_summary') return Promise.resolve(mockSummary);
        return Promise.resolve();
      });

      render(
        <UiModeProvider initialMode="expert">
          <AddressBook onBack={vi.fn()} />
        </UiModeProvider>
      );

      // Wait for contacts to load
      await waitFor(() => {
        expect(screen.getByText('Alice')).toBeInTheDocument();
        expect(invoke).toHaveBeenCalledWith('get_contacts');
        expect(invoke).toHaveBeenCalledWith('get_wot_summary');
      });

      // Contact trust pills should display
      expect(screen.getByText(/contacts\.trustLevel3|Close Confidant/i)).toBeInTheDocument();
      expect(screen.getByText(/contacts\.trustLevel0|Real Person|Verified as human/i)).toBeInTheDocument();

      // Synced peer list badge should display for Alice
      expect(screen.getByText(/contacts\.peerListSynced|Recommendations synced|Trust ratings synced|Vertrauenseinstufungen synchronisiert/i)).toBeInTheDocument();
    });

    it('sharing WoT for a specific contact exports package with recipientDid', async () => {
      (invoke as unknown as Mock).mockImplementation((cmd: string) => {
        if (cmd === 'get_contacts') return Promise.resolve(mockContacts);
        if (cmd === 'get_wot_summary') return Promise.resolve(mockSummary);
        if (cmd === 'get_app_config') {
          return Promise.resolve({
            uiPreferences: { lastUsedDirectory: '/tmp' },
            securityPolicy: {},
            lifecycle: {},
          });
        }
        if (cmd === 'export_wot_package') {
          return Promise.resolve([1, 2, 3, 4]);
        }
        return Promise.resolve();
      });

      (save as unknown as Mock).mockResolvedValue('/tmp/trust-alice.wot');

      render(
        <UiModeProvider initialMode="expert">
          <AddressBook onBack={vi.fn()} />
        </UiModeProvider>
      );

      await waitFor(() => {
        expect(screen.getByText('Alice')).toBeInTheDocument();
      });

      // Click the share button for Alice
      const shareButtons = screen.getAllByTitle(/contacts\.shareWotForContact|Create encrypted trust (file|list) for this contact/i);
      expect(shareButtons.length).toBeGreaterThan(0);
      fireEvent.click(shareButtons[0]);

      await waitFor(() => {
        expect(invoke).toHaveBeenCalledWith('export_wot_package', {
          recipientDid: 'did:key:zAliceConfidant',
          containerPassword: undefined,
          shareWithAllContacts: null,
          password: null,
        });
        expect(writeFile).toHaveBeenCalled();
      });
    });

    it('shows 3-tier reach presets in Simple mode and hides offline trust list controls', async () => {
      (invoke as unknown as Mock).mockImplementation((cmd: string) => {
        if (cmd === 'get_contacts') return Promise.resolve(mockContacts);
        if (cmd === 'get_wot_summary') return Promise.resolve({ ...mockSummary, ownListMaxHops: 2 });
        if (cmd === 'get_wot_providers') return Promise.resolve([]);
        if (cmd === 'get_reach_preset') {
          return Promise.resolve({
            ownListMaxHops: 2,
            cardMaxHops: 2,
            shareMinLevel: 1,
            mediaAutoLoadMaxHops: 2,
            wotShareViaSync: true,
          });
        }
        if (cmd === 'set_wot_max_hops') {
          return Promise.resolve({ ...mockSummary, ownListMaxHops: 1 });
        }
        return Promise.resolve();
      });

      render(<AddressBook onBack={vi.fn()} />);

      await waitFor(() => {
        expect(screen.getByText('Alice')).toBeInTheDocument();
      });

      fireEvent.click(screen.getByTestId('page-header-more-actions'));
      fireEvent.click(await screen.findByTestId('toggle-network-options-button'));

      await waitFor(() => {
        expect(screen.getByTestId('preset-option-near')).toBeInTheDocument();
        expect(screen.getByTestId('preset-option-medium')).toBeInTheDocument();
        expect(screen.getByTestId('preset-option-far')).toBeInTheDocument();
      });

      expect(screen.queryByTestId('trust-list-menu-button')).not.toBeInTheDocument();

      fireEvent.click(screen.getByTestId('preset-option-near'));

      await waitFor(() => {
        expect(invoke).toHaveBeenCalledWith('set_wot_max_hops', {
          maxHops: 1,
          password: null,
        });
      });
      expect(invoke).not.toHaveBeenCalledWith('set_card_max_hops', expect.anything());
    });

    it('clicking a reach tier in AddressBook (Expert mode) invokes set_wot_max_hops without touching marketplace card reach', async () => {
      (invoke as unknown as Mock).mockImplementation((cmd: string) => {
        if (cmd === 'get_contacts') return Promise.resolve(mockContacts);
        if (cmd === 'get_wot_summary') return Promise.resolve({ ...mockSummary, ownListMaxHops: 3 });
        if (cmd === 'get_wot_providers') return Promise.resolve([]);
        if (cmd === 'get_reach_preset') {
          return Promise.resolve({
            ownListMaxHops: 3,
            cardMaxHops: 3,
            shareMinLevel: 1,
            mediaAutoLoadMaxHops: 2,
            wotShareViaSync: true,
          });
        }
        if (cmd === 'set_wot_max_hops') return Promise.resolve({ ...mockSummary, ownListMaxHops: 2 });
        return Promise.resolve();
      });

      render(
        <UiModeProvider initialMode="expert">
          <AddressBook onBack={vi.fn()} />
        </UiModeProvider>
      );

      await waitFor(() => {
        expect(screen.getByText('Alice')).toBeInTheDocument();
      });

      // Expand network options in Expert mode
      fireEvent.click(screen.getByTestId('toggle-network-options-button'));

      const mediumBtn = await screen.findByTestId('preset-option-medium');
      expect(mediumBtn).toBeInTheDocument();
      fireEvent.click(mediumBtn);

      await waitFor(() => {
        expect(invoke).toHaveBeenCalledWith('set_wot_max_hops', {
          maxHops: 2,
          password: null,
        });
      });
      expect(invoke).not.toHaveBeenCalledWith('set_card_max_hops', expect.anything());
    });

    it('shows reverse mismatch hint in WoT options iff ownListMaxHops=1 and cardMaxHops=3', async () => {
      let ownHops = 1;
      (invoke as unknown as Mock).mockImplementation((cmd: string) => {
        if (cmd === 'get_contacts') return Promise.resolve(mockContacts);
        if (cmd === 'get_wot_summary') return Promise.resolve({ ...mockSummary, ownListMaxHops: ownHops });
        if (cmd === 'get_wot_providers') return Promise.resolve([]);
        if (cmd === 'get_reach_preset') {
          return Promise.resolve({
            ownListMaxHops: ownHops,
            cardMaxHops: 3,
            shareMinLevel: 1,
            mediaAutoLoadMaxHops: 2,
            wotShareViaSync: true,
          });
        }
        if (cmd === 'set_wot_max_hops') {
          ownHops = 2;
          return Promise.resolve({ ...mockSummary, ownListMaxHops: 2 });
        }
        return Promise.resolve();
      });

      render(<AddressBook onBack={vi.fn()} />);
      await waitFor(() => expect(screen.getByText('Alice')).toBeInTheDocument());

      fireEvent.click(screen.getByTestId('page-header-more-actions'));
      fireEvent.click(await screen.findByTestId('toggle-network-options-button'));

      const hint = await screen.findByTestId('reach-wot-marketplace-hint');
      expect(hint).toHaveTextContent(/Visitenkarte im Marktplatz ist auf „Weit“|business card in the marketplace is set to "Far"/i);

      // Raising WoT to Medium (2) clears the reverse mismatch hint
      fireEvent.click(screen.getByTestId('preset-option-medium'));
      await waitFor(() => {
        expect(screen.queryByTestId('reach-wot-marketplace-hint')).not.toBeInTheDocument();
      });
    });

    it('multi-recipient .wot share modal defaults to sharing with all rated contacts and invokes export_wot_package', async () => {
      (invoke as unknown as Mock).mockImplementation((cmd: string) => {
        if (cmd === 'get_contacts') return Promise.resolve(mockContacts);
        if (cmd === 'get_wot_summary') return Promise.resolve({ ...mockSummary, ratedContactsCount: 5 });
        if (cmd === 'get_wot_providers') return Promise.resolve([]);
        if (cmd === 'get_app_config') {
          return Promise.resolve({
            uiPreferences: { lastUsedDirectory: '/tmp' },
            securityPolicy: {},
            lifecycle: {},
          });
        }
        if (cmd === 'export_wot_package') return Promise.resolve([1, 2, 3]);
        return Promise.resolve();
      });

      (save as unknown as Mock).mockResolvedValue('/tmp/trust-network.wot');

      render(
        <UiModeProvider initialMode="expert">
          <AddressBook onBack={vi.fn()} />
        </UiModeProvider>
      );

      await waitFor(() => {
        expect(screen.getByText('Alice')).toBeInTheDocument();
      });

      // Open Trust List menu modal, then export modal
      fireEvent.click(screen.getByTestId('toggle-network-options-button'));
      const trustListMenuBtn = screen.getByTestId('trust-list-menu-button');
      fireEvent.click(trustListMenuBtn);

      const openExportBtn = screen.getByText(/contacts\.trustListExportDesc|Deine Vertrauenseinstufungen als Datei exportieren|Export your trust ratings as a file/i).closest('button')!;
      fireEvent.click(openExportBtn);

      // Verify modal is open and shows "all contacts" option
      await waitFor(() => {
        expect(screen.getByText(/contacts\.exportModeAllContacts|Share with All Rated Contacts/i)).toBeInTheDocument();
      });

      // Confirm export button inside modal footer
      const confirmExportBtn = screen.getByRole('button', { name: /contacts\.exportWotButton|Share Trust (File|List)|Vertrauens(datei|liste) teilen/i });
      fireEvent.click(confirmExportBtn);

      await waitFor(() => {
        expect(invoke).toHaveBeenCalledWith('export_wot_package', {
          recipientDid: undefined,
          containerPassword: undefined,
          shareWithAllContacts: true,
          password: null,
        });
        expect(writeFile).toHaveBeenCalled();
      });
    });

    it('progressive disclosure: shows providers tab in both Simple and Expert mode when provider exists', async () => {
      const mockProvider: WotProviderDto = {
        issuerDid: 'did:key:zProvider123',
        name: 'Regional Alliance',
        version: 1,
        issuedAt: Math.floor(Date.now() / 1000),
        sourceUrl: 'https://alliance.example/filter.wot',
        description: 'Regional community solidarity fund up to 300 Minuto.',
        infoUrl: 'https://alliance.example/terms',
        memberCount: 42,
        trustLevel: 1,
        importedAt: Math.floor(Date.now() / 1000),
        isStale: false,
      };

      // Simple mode: providers tab IS accessible when provider exists
      (invoke as unknown as Mock).mockImplementation((cmd: string) => {
        if (cmd === 'get_contacts') return Promise.resolve(mockContacts);
        if (cmd === 'get_wot_summary') return Promise.resolve(mockSummary);
        if (cmd === 'get_wot_providers') return Promise.resolve([mockProvider]);
        return Promise.resolve();
      });
      const { unmount: unmountSimple } = render(<AddressBook onBack={vi.fn()} />);
      await waitFor(() => {
        expect(screen.getByText('Alice')).toBeInTheDocument();
      });
      expect(screen.getByRole('tab', { name: /contacts\.tabProviders|Community Seals/i })).toBeInTheDocument();
      unmountSimple();

      // Test 1 (Expert mode): Empty providers -> Tab switcher is NOT rendered
      (invoke as unknown as Mock).mockImplementation((cmd: string) => {
        if (cmd === 'get_contacts') return Promise.resolve(mockContacts);
        if (cmd === 'get_wot_summary') return Promise.resolve(mockSummary);
        if (cmd === 'get_wot_providers') return Promise.resolve([]);
        return Promise.resolve();
      });

      const { unmount } = render(
        <UiModeProvider initialMode="expert">
          <AddressBook onBack={vi.fn()} />
        </UiModeProvider>
      );

      await waitFor(() => {
        expect(screen.getByText('Alice')).toBeInTheDocument();
      });

      expect(screen.queryByText(/contacts\.tabProviders|Community Seals/i)).not.toBeInTheDocument();
      unmount();

      // Test 2: Provider present -> Tab switcher is rendered, switch tab, update trust
      const badProvider: WotProviderDto = {
        ...mockProvider,
        issuerDid: 'did:key:zBadProvider999',
        name: 'Insecure Seal',
        memberCount: 7,
        description: 'Insecure description.',
        infoUrl: 'http://evil.example/phish',
      };
      (invoke as unknown as Mock).mockImplementation((cmd: string) => {
        if (cmd === 'get_contacts') return Promise.resolve(mockContacts);
        if (cmd === 'get_wot_summary') return Promise.resolve(mockSummary);
        if (cmd === 'get_wot_providers') return Promise.resolve([mockProvider, badProvider]);
        if (cmd === 'set_wot_provider_trust') return Promise.resolve([{ ...mockProvider, trustLevel: 2 }]);
        return Promise.resolve();
      });

      render(<AddressBook onBack={vi.fn()} />);

      await waitFor(() => {
        expect(screen.getByText(/contacts\.tabProviders|Community Seals/i)).toBeInTheDocument();
      });

      // Switch to providers tab
      const providersTabBtn = screen.getByRole('tab', { name: /contacts\.tabProviders|Community Seals/i });
      fireEvent.click(providersTabBtn);

      await waitFor(() => {
        expect(screen.getByText('Regional Alliance')).toBeInTheDocument();
        expect(screen.getByText('Insecure Seal')).toBeInTheDocument();
        expect(screen.getAllByText(/contacts\.providerMembers|Members/i)).toHaveLength(2);
        expect(screen.getByText(/contacts\.sealsExplanation|effective only when you trust the seal itself/i)).toBeInTheDocument();
        expect(screen.getByText('Regional community solidarity fund up to 300 Minuto.')).toBeInTheDocument();
      });

      // Only the valid strict https infoUrl renders an info link button (http:// is suppressed)
      const infoBtns = screen.getAllByRole('button', { name: /contacts\.sealInfoLink|Open info & terms/i });
      expect(infoBtns).toHaveLength(1);
      fireEvent.click(infoBtns[0]);
      await waitFor(() => {
        expect(openUrl).toHaveBeenCalledWith('https://alliance.example/terms');
      });

      // Click trust level 2 button for the first provider (Regional Alliance)
      const trustLevel2Btns = screen.getAllByRole('button', { name: /contacts\.trustLevel2|Good Contact|Friend|Freund/i });
      fireEvent.click(trustLevel2Btns[0]);

      await waitFor(() => {
        expect(invoke).toHaveBeenCalledWith('set_wot_provider_trust', {
          issuerDid: 'did:key:zProvider123',
          level: 2,
          password: null,
        });
      });
    });

    it('displays inline wot-password-error when wrong password is submitted for encrypted .wot file', async () => {
      const mockSummary: WotSummaryDto = {
        ratedContactsCount: 2,
        verifiedHumansCount: 1,
        closeConfidantsCount: 1,
        importedPeerListsCount: 0,
      };
      (invoke as unknown as Mock).mockImplementation((cmd: string) => {
        if (cmd === 'get_contacts') return Promise.resolve([]);
        if (cmd === 'get_wot_summary') return Promise.resolve(mockSummary);
        if (cmd === 'get_wot_providers') return Promise.resolve([]);
        if (cmd === 'get_app_config') {
          return Promise.resolve({ uiPreferences: {}, securityPolicy: {}, lifecycle: {} });
        }
        if (cmd === 'import_wot_package') {
          return Promise.reject(new Error('SymmetricEncryption: MacError'));
        }
        return Promise.resolve();
      });
      (open as unknown as Mock).mockResolvedValue('/tmp/locked.wot');
      (readFile as unknown as Mock).mockResolvedValue(new Uint8Array([1, 2, 3]));

      render(
        <UiModeProvider initialMode="expert">
          <AddressBook onBack={vi.fn()} />
        </UiModeProvider>
      );

      await waitFor(() => {
        expect(screen.getByTestId('toggle-network-options-button')).toBeInTheDocument();
      });
      fireEvent.click(screen.getByTestId('toggle-network-options-button'));
      fireEvent.click(screen.getByTestId('trust-list-menu-button'));

      const importTile = await screen.findByRole('heading', { name: /Import Trust List|Vertrauensliste einlesen/i });
      fireEvent.click(importTile);

      const pwInput = await screen.findByPlaceholderText(/Enter access password|Dateipasswort eingeben/i);
      expect(screen.queryByTestId('wot-password-error')).not.toBeInTheDocument();

      fireEvent.change(pwInput, { target: { value: 'wrong-pass' } });
      fireEvent.click(screen.getByRole('button', { name: /^Import$|^Importieren$|^Confirm$/i }));

      await waitFor(() => {
        expect(invoke).toHaveBeenCalledWith('import_wot_package', {
          containerBytes: [1, 2, 3],
          containerPassword: 'wrong-pass',
          password: null,
        });
        expect(screen.getByTestId('wot-password-error')).toHaveTextContent(
          'Incorrect password or file could not be decrypted.'
        );
      });
    });
  });


  describe('ReceiveView with .wot files', () => {
    it('processes .wot file and displays import summary modal', async () => {
      const mockImportResult: WotImportResultDto = {
        senderDid: 'did:key:zAliceSender',
        senderProfile: { id: 'did:key:zAliceSender', firstName: 'Alice' },
        imported: 4,
        updated: 1,
        merged: 0,
        skippedUnchanged: 0,
        rejectedSpam: 0,
        isKnownContact: true,
      };

      (invoke as unknown as Mock).mockImplementation((cmd: string) => {
        if (cmd === 'get_voucher_standards') return Promise.resolve([]);
        if (cmd === 'get_app_config') {
          return Promise.resolve({
            uiPreferences: {},
            securityPolicy: {},
            lifecycle: {},
          });
        }
        if (cmd === 'import_wot_package') return Promise.resolve(mockImportResult);
        return Promise.resolve();
      });

      (open as unknown as Mock).mockResolvedValue('/tmp/recommendations.wot');
      (readFile as unknown as Mock).mockResolvedValue(new Uint8Array([10, 20, 30]));

      render(<ReceiveView onBack={vi.fn()} onReceiveSuccess={vi.fn()} />);

      fireEvent.click(screen.getByTestId('receive-tab-import'));
      // Trigger file selection
      const selectBtn = screen.getByText(/transfer\.importFile\.selectFile|Select File/i);
      fireEvent.click(selectBtn);

      await waitFor(() => {
        expect(invoke).toHaveBeenCalledWith('import_wot_package', {
          containerBytes: [10, 20, 30],
          containerPassword: null,
          password: null,
        });
      });

      // Summary modal should be visible
      await waitFor(() => {
        expect(screen.getByText(/transfer\.wotImport\.title|Trust Network Updated/i)).toBeInTheDocument();
      });

      // Click update contact action button
      const actionBtn = screen.getByText(/transfer\.wotImport\.updateContactAction|Adjust Trust Rating/i);
      fireEvent.click(actionBtn);

      // ContactDialog should now be open without exposing raw did:key in Simple mode
      await waitFor(() => {
        expect(screen.getByTestId('contact-firstname-input')).toHaveValue('Alice');
      });
      expect(screen.queryByDisplayValue('did:key:zAliceSender')).not.toBeInTheDocument();
    });

    it('renders community seal description, strict https info link, and Save Community Seal CTA on seal import', async () => {
      const mockSealImport: WotImportResultDto = {
        senderDid: 'did:key:zSealIssuer',
        senderProfile: null,
        imported: 1,
        updated: 0,
        merged: 0,
        skippedUnchanged: 0,
        rejectedSpam: 0,
        isKnownContact: false,
        existingTrustLevel: 0,
        isProviderFilter: true,
        providerName: 'Solidarfonds Süd',
        providerMemberCount: 120,
        providerDescription: 'Hilfe bei Ausfall bis 300 Minuto pro Fall.',
        providerInfoUrl: 'https://solidarfonds.example/bedingungen',
      };

      (invoke as unknown as Mock).mockImplementation((cmd: string) => {
        if (cmd === 'get_voucher_standards') return Promise.resolve([]);
        if (cmd === 'get_app_config') {
          return Promise.resolve({
            uiPreferences: {},
            securityPolicy: {},
            lifecycle: {},
          });
        }
        if (cmd === 'import_wot_package') return Promise.resolve(mockSealImport);
        if (cmd === 'set_wot_provider_trust') return Promise.resolve([]);
        return Promise.resolve();
      });

      (open as unknown as Mock).mockResolvedValue('/tmp/seal.wot');
      (readFile as unknown as Mock).mockResolvedValue(new Uint8Array([1, 2, 3]));

      render(<ReceiveView onBack={vi.fn()} onReceiveSuccess={vi.fn()} />);

      fireEvent.click(screen.getByTestId('receive-tab-import'));
      fireEvent.click(screen.getByText(/transfer\.importFile\.selectFile|Select File/i));

      await waitFor(() => {
        expect(
          screen.getByText(/transfer\.wotImport\.providerTitle|Import Community Seal/i),
        ).toBeInTheDocument();
      });

      expect(screen.getByText('Hilfe bei Ausfall bis 300 Minuto pro Fall.')).toBeInTheDocument();

      fireEvent.click(
        screen.getByRole('button', { name: /contacts\.sealInfoLink|Open info & terms/i }),
      );
      await waitFor(() => {
        expect(openUrl).toHaveBeenCalledWith('https://solidarfonds.example/bedingungen');
      });

      fireEvent.click(
        screen.getByRole('button', { name: /contacts\.trustLevel2|Good Contact|Friend|Freund/i }),
      );
      const saveBtn = screen.getByRole('button', {
        name: /transfer\.wotImport\.saveSealAction|Save Community Seal/i,
      });
      expect(saveBtn).toBeInTheDocument();
      fireEvent.click(saveBtn);

      await waitFor(() => {
        expect(invoke).toHaveBeenCalledWith('set_wot_provider_trust', {
          issuerDid: 'did:key:zSealIssuer',
          level: 2,
          password: null,
        });
      });
    });

    it('suppresses info link button in seal import preview when providerInfoUrl is insecure', async () => {
      const insecureSealImport: WotImportResultDto = {
        senderDid: 'did:key:zInsecureSeal',
        senderProfile: null,
        imported: 1,
        updated: 0,
        merged: 0,
        skippedUnchanged: 0,
        rejectedSpam: 0,
        isKnownContact: false,
        existingTrustLevel: 0,
        isProviderFilter: true,
        providerName: 'Unverified Seal',
        providerMemberCount: 5,
        providerDescription: 'Test description',
        providerInfoUrl: 'http://evil.example/phish',
      };

      (invoke as unknown as Mock).mockImplementation((cmd: string) => {
        if (cmd === 'get_voucher_standards') return Promise.resolve([]);
        if (cmd === 'get_app_config') {
          return Promise.resolve({
            uiPreferences: {},
            securityPolicy: {},
            lifecycle: {},
          });
        }
        if (cmd === 'import_wot_package') return Promise.resolve(insecureSealImport);
        return Promise.resolve();
      });

      (open as unknown as Mock).mockResolvedValue('/tmp/insecure-seal.wot');
      (readFile as unknown as Mock).mockResolvedValue(new Uint8Array([1, 2, 3]));

      render(<ReceiveView onBack={vi.fn()} onReceiveSuccess={vi.fn()} />);

      fireEvent.click(screen.getByTestId('receive-tab-import'));
      fireEvent.click(screen.getByText(/transfer\.importFile\.selectFile|Select File/i));

      await waitFor(() => {
        expect(
          screen.getByText(/transfer\.wotImport\.providerTitle|Import Community Seal/i),
        ).toBeInTheDocument();
      });

      expect(screen.getByText('Test description')).toBeInTheDocument();
      expect(
        screen.queryByRole('button', { name: /contacts\.sealInfoLink|Open info & terms/i }),
      ).toBeNull();
    });
  });
});
