import { render, screen, waitFor, fireEvent } from '@testing-library/react';
import { describe, it, expect, beforeEach, vi, Mock } from 'vitest';
import { CreateNewProfile } from '../CreateNewProfile';
import { invoke } from '@tauri-apps/api/core';

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(),
}));

vi.mock('@tauri-apps/plugin-log', () => ({
  info: vi.fn(),
  error: vi.fn(),
}));

vi.mock('../../../utils/log', () => ({
  logger: {
    debug: vi.fn(),
    info: vi.fn(),
    warn: vi.fn(),
    error: vi.fn(),
  },
}));

describe('CreateNewProfile Component', () => {
  const mockOnProfileCreated = vi.fn();
  const mockOnSwitchToLogin = vi.fn();

  const mockSeed12 = 'apple banana cherry date elderberry fig grape honey iris jasmine kiwi lemon';
  const mockSeed24 = 'apple banana cherry date elderberry fig grape honey iris jasmine kiwi lemon mango nut olive peach quince raspberry strawberry tangerine umbrella violet watermelon xylem yellow zebra';

  beforeEach(() => {
    vi.clearAllMocks();
    (invoke as Mock).mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'generate_mnemonic') {
        if (args?.wordCount === 24) {
          return Promise.resolve(mockSeed24);
        }
        return Promise.resolve(mockSeed12);
      }
      if (cmd === 'get_local_instance_id') {
        return Promise.resolve('test-instance-id');
      }
      if (cmd === 'create_profile') {
        return Promise.resolve(undefined);
      }
      return Promise.resolve(undefined);
    });
  });

  describe('Initialization & Seed Generation', () => {
    it('renders the initial seed display step', async () => {
      render(
        <CreateNewProfile
          defaultExpertMode={true}
          onProfileCreated={mockOnProfileCreated}
          onSwitchToLogin={mockOnSwitchToLogin}
        />
      );

      await waitFor(() => {
        expect(screen.getByText('Step 1: Your Secret Recovery Words')).toBeInTheDocument();
      });
    });

    it('calls generate_mnemonic on component mount', async () => {
      render(
        <CreateNewProfile
          defaultExpertMode={true}
          onProfileCreated={mockOnProfileCreated}
          onSwitchToLogin={mockOnSwitchToLogin}
        />
      );

      await waitFor(() => {
        expect(invoke).toHaveBeenCalledWith('generate_mnemonic', {
          wordCount: 12,
          language: 'english',
        });
      });
    });

    it('displays 12 seed words correctly', async () => {
      render(
        <CreateNewProfile
          defaultExpertMode={true}
          onProfileCreated={mockOnProfileCreated}
          onSwitchToLogin={mockOnSwitchToLogin}
        />
      );

      await waitFor(() => {
        const words = mockSeed12.split(' ');
        words.forEach((word, index) => {
          expect(screen.getByTestId(`word-display-${index}`)).toHaveTextContent(new RegExp(`${index + 1}\\s*${word}`));
        });
      });
    });

    it('regenerates seed when word count changes from 12 to 24', async () => {
      render(
        <CreateNewProfile
          defaultExpertMode={true}
          onProfileCreated={mockOnProfileCreated}
          onSwitchToLogin={mockOnSwitchToLogin}
        />
      );

      await waitFor(() => {
        expect(screen.getByDisplayValue('12 Words (Standard Security)')).toBeInTheDocument();
      });

      const wordCountSelect = screen.getByDisplayValue('12 Words (Standard Security)');
      fireEvent.change(wordCountSelect, { target: { value: '24' } });

      await waitFor(() => {
        expect(invoke).toHaveBeenCalledWith('generate_mnemonic', {
          wordCount: 24,
          language: 'english',
        });
      });
    });

    it('regenerates seed when language changes', async () => {
      render(
        <CreateNewProfile
          defaultExpertMode={true}
          onProfileCreated={mockOnProfileCreated}
          onSwitchToLogin={mockOnSwitchToLogin}
        />
      );

      await waitFor(() => {
        expect(screen.getByDisplayValue('English')).toBeInTheDocument();
      });

      const languageSelect = screen.getByDisplayValue('English');
      fireEvent.change(languageSelect, { target: { value: 'german' } });

      await waitFor(() => {
        expect(invoke).toHaveBeenCalledWith('generate_mnemonic', {
          wordCount: 12,
          language: 'german',
        });
      });
    });
  });

  describe('Step 1 -> 2 Navigation', () => {
    it('navigates to confirmation step when clicking "I\'ve Saved My Seed Phrase"', async () => {
      render(
        <CreateNewProfile
          defaultExpertMode={true}
          onProfileCreated={mockOnProfileCreated}
          onSwitchToLogin={mockOnSwitchToLogin}
        />
      );

      await waitFor(() => {
        expect(screen.getByText("I've Saved My Recovery Words")).toBeInTheDocument();
      });

      const nextButton = screen.getByText("I've Saved My Recovery Words");
      fireEvent.click(nextButton);

      await waitFor(() => {
        expect(screen.getByText('Step 2: Confirm Your Recovery Words')).toBeInTheDocument();
      });
    });

    it('disables button while loading and re-enables once seed generation resolves', async () => {
      let resolveSeed!: (val: string) => void;
      const seedPromise = new Promise<string>((resolve) => {
        resolveSeed = resolve;
      });
      (invoke as Mock).mockImplementation((cmd: string) => {
        if (cmd === 'generate_mnemonic') return seedPromise;
        if (cmd === 'get_local_instance_id') return Promise.resolve('test-instance-id');
        return Promise.resolve([]);
      });

      render(
        <CreateNewProfile
          defaultExpertMode={true}
          onProfileCreated={mockOnProfileCreated}
          onSwitchToLogin={mockOnSwitchToLogin}
        />
      );

      const nextButton = await screen.findByText("I've Saved My Recovery Words");
      expect(nextButton).toBeDisabled();

      resolveSeed(mockSeed12);

      await waitFor(() => {
        expect(screen.getByTestId('word-display-0')).toHaveTextContent(/1\s*apple/);
        expect(screen.getByText("I've Saved My Recovery Words")).not.toBeDisabled();
      });
    });
  });

  describe('Step 2: Seed Confirmation (Standard Mode)', () => {
    beforeEach(() => {
      vi.clearAllMocks();
      (invoke as Mock).mockImplementation((cmd: string) => {
        if (cmd === 'generate_mnemonic') return Promise.resolve(mockSeed12);
        if (cmd === 'get_local_instance_id') return Promise.resolve('test-instance-id');
        if (cmd === 'create_profile') return Promise.resolve(undefined);
        return Promise.resolve(undefined);
      });
    });

    it('shows 3 random word inputs for confirmation', async () => {
      render(
        <CreateNewProfile
          defaultExpertMode={true}
          onProfileCreated={mockOnProfileCreated}
          onSwitchToLogin={mockOnSwitchToLogin}
        />
      );

      // Navigate to step 2
      await waitFor(() => {
        const nextButton = screen.getByText("I've Saved My Recovery Words");
        expect(nextButton).not.toBeDisabled();
        fireEvent.click(nextButton);
      }, { timeout: 3000 });

      await waitFor(() => {
        expect(screen.getByText('Step 2: Confirm Your Recovery Words')).toBeInTheDocument();
        // Should have 3 word input fields
        const wordInputs = screen.getAllByTestId(/word-input-/);
        expect(wordInputs.length).toBe(3);
      });
    });

    it('shows error when confirmation words are incorrect', async () => {
      render(
        <CreateNewProfile
          defaultExpertMode={true}
          onProfileCreated={mockOnProfileCreated}
          onSwitchToLogin={mockOnSwitchToLogin}
        />
      );

      // Navigate to step 2
      await waitFor(() => {
        const nextButton = screen.getByText("I've Saved My Recovery Words");
        expect(nextButton).not.toBeDisabled();
        fireEvent.click(nextButton);
      }, { timeout: 3000 });

      await waitFor(() => {
        expect(screen.getByText('Step 2: Confirm Your Recovery Words')).toBeInTheDocument();
      });

      // Fill with wrong words
      const wordInputs = screen.getAllByTestId(/word-input-/);
      wordInputs.forEach((input) => {
        fireEvent.change(input, { target: { value: 'wrongword' } });
      });

      await waitFor(() => {
        const confirmButton = screen.getByText('Confirm Words');
        expect(confirmButton).not.toBeDisabled();
        fireEvent.click(confirmButton);
      }, { timeout: 3000 });

      await waitFor(() => {
        expect(screen.getByText(/Error: One or more words are incorrect/i)).toBeInTheDocument();
        expect(screen.getByText('Step 2: Confirm Your Recovery Words')).toBeInTheDocument();
        expect(screen.queryByText(/Step 3:/i)).not.toBeInTheDocument();
      }, { timeout: 3000 });
    });

    it('proceeds to step 3 when confirmation words are correct', async () => {
      render(
        <CreateNewProfile
          defaultExpertMode={true}
          onProfileCreated={mockOnProfileCreated}
          onSwitchToLogin={mockOnSwitchToLogin}
        />
      );

      // Navigate to step 2
      await waitFor(() => {
        const nextButton = screen.getByText("I've Saved My Recovery Words");
        expect(nextButton).not.toBeDisabled();
        fireEvent.click(nextButton);
      }, { timeout: 3000 });

      await waitFor(() => {
        expect(screen.getByText('Step 2: Confirm Your Recovery Words')).toBeInTheDocument();
      });

      // Get the word numbers being asked and fail loudly if test IDs are malformed
      const wordLabels = screen.getAllByTestId(/word-input-/);
      expect(wordLabels).toHaveLength(3);
      const words = mockSeed12.split(' ');

      wordLabels.forEach((input) => {
        const testId = input.getAttribute('data-testid') || '';
        const indexMatch = testId.match(/word-input-(\d+)/);
        expect(indexMatch).not.toBeNull();
        const wordIndex = parseInt(indexMatch![1], 10);
        fireEvent.change(input, { target: { value: words[wordIndex] } });
      });

      await waitFor(() => {
        const confirmButton = screen.getByText('Confirm Words');
        expect(confirmButton).not.toBeDisabled();
        fireEvent.click(confirmButton);
      }, { timeout: 3000 });

      await waitFor(() => {
        expect(screen.getByText(/Step 3: Secure Your (Profile|Wallet)/i)).toBeInTheDocument();
      }, { timeout: 4000 });
    });

    it('renders green confirmation feedback rather than red shake alert when words match', async () => {
      render(
        <CreateNewProfile
          defaultExpertMode={true}
          onProfileCreated={mockOnProfileCreated}
          onSwitchToLogin={mockOnSwitchToLogin}
        />
      );

      await waitFor(() => {
        const nextButton = screen.getByText("I've Saved My Recovery Words");
        expect(nextButton).not.toBeDisabled();
        fireEvent.click(nextButton);
      }, { timeout: 3000 });

      const words = mockSeed12.split(' ');
      const wordLabels = await screen.findAllByTestId(/word-input-/);
      wordLabels.forEach((input) => {
        const indexMatch = (input.getAttribute('data-testid') || '').match(/word-input-(\d+)/);
        expect(indexMatch).not.toBeNull();
        fireEvent.change(input, { target: { value: words[parseInt(indexMatch![1], 10)] } });
      });

      fireEvent.click(screen.getByText('Confirm Words'));

      const feedbackBanner = await screen.findByTestId('create-profile-feedback');
      expect(feedbackBanner).toHaveTextContent('Recovery words confirmed!');
      expect(feedbackBanner).toHaveClass('bg-emerald-50');
      expect(feedbackBanner).not.toHaveClass('bg-rose-50');
      expect(feedbackBanner).not.toHaveClass('shake');
    });
  });

  describe('Step 2: Seed Confirmation (Bulk Mode)', () => {
    beforeEach(() => {
      vi.clearAllMocks();
      (invoke as Mock).mockImplementation((cmd: string) => {
        if (cmd === 'generate_mnemonic') return Promise.resolve(mockSeed12);
        if (cmd === 'get_local_instance_id') return Promise.resolve('test-instance-id');
        if (cmd === 'create_profile') return Promise.resolve(undefined);
        return Promise.resolve(undefined);
      });
    });

    it('switches to bulk mode when clicking toggle', async () => {
      render(
        <CreateNewProfile
          defaultExpertMode={true}
          onProfileCreated={mockOnProfileCreated}
          onSwitchToLogin={mockOnSwitchToLogin}
        />
      );

      // Navigate to step 2
      await waitFor(() => {
        const nextButton = screen.getByText("I've Saved My Recovery Words");
        expect(nextButton).not.toBeDisabled();
        fireEvent.click(nextButton);
      }, { timeout: 3000 });

      await waitFor(() => {
        expect(screen.getByText('Step 2: Confirm Your Recovery Words')).toBeInTheDocument();
      });

      const bulkToggle = await screen.findByText(/Switch to Bulk Paste/i);
      fireEvent.click(bulkToggle);

      await waitFor(() => {
        expect(screen.getByLabelText(/Paste All Recovery Words/i)).toBeInTheDocument();
        expect(screen.getByPlaceholderText(/Paste here/i)).toBeInTheDocument();
      });
    });

    it('auto-cleans bulk input with numbers and punctuation', async () => {
      render(
        <CreateNewProfile
          defaultExpertMode={true}
          onProfileCreated={mockOnProfileCreated}
          onSwitchToLogin={mockOnSwitchToLogin}
        />
      );

      // Navigate to step 2
      await waitFor(() => {
        const nextButton = screen.getByText("I've Saved My Recovery Words");
        expect(nextButton).not.toBeDisabled();
        fireEvent.click(nextButton);
      }, { timeout: 3000 });

      await waitFor(() => {
        expect(screen.getByText('Step 2: Confirm Your Recovery Words')).toBeInTheDocument();
      });

      const bulkToggle = await screen.findByText(/Switch to Bulk Paste/i);
      fireEvent.click(bulkToggle);

      await waitFor(() => {
        expect(screen.getByLabelText(/Paste All Recovery Words/i)).toBeInTheDocument();
      });

      const textarea = screen.getByPlaceholderText(/Paste here/i);
      fireEvent.change(textarea, { 
        target: { value: '1. apple 2. banana 3. cherry 4. date 5. elderberry 6. fig 7. grape 8. honey 9. iris 10. jasmine 11. kiwi 12. lemon' } 
      });

      await waitFor(() => {
        // The textarea should be cleaned
        expect(textarea).toHaveValue(mockSeed12);
      });
    });

    it('shows error when bulk phrase does not match', async () => {
      render(
        <CreateNewProfile
          defaultExpertMode={true}
          onProfileCreated={mockOnProfileCreated}
          onSwitchToLogin={mockOnSwitchToLogin}
        />
      );

      // Navigate to step 2
      await waitFor(() => {
        const nextButton = screen.getByText("I've Saved My Recovery Words");
        expect(nextButton).not.toBeDisabled();
        fireEvent.click(nextButton);
      }, { timeout: 3000 });

      await waitFor(() => {
        expect(screen.getByText('Step 2: Confirm Your Recovery Words')).toBeInTheDocument();
      });

      const bulkToggle = await screen.findByText(/Switch to Bulk Paste/i);
      fireEvent.click(bulkToggle);

      await waitFor(() => {
        expect(screen.getByLabelText(/Paste All Recovery Words/i)).toBeInTheDocument();
      });

      const textarea = screen.getByPlaceholderText(/Paste here/i);
      fireEvent.change(textarea, { target: { value: 'wrong phrase words here' } });

      await waitFor(() => {
        const confirmButton = screen.getByText('Confirm Words');
        expect(confirmButton).not.toBeDisabled();
        fireEvent.click(confirmButton);
      }, { timeout: 3000 });

      await waitFor(() => {
        expect(screen.getByText(/Error: The recovery words do not match/i)).toBeInTheDocument();
        expect(screen.getByText('Step 2: Confirm Your Recovery Words')).toBeInTheDocument();
        expect(screen.queryByText(/Step 3:/i)).not.toBeInTheDocument();
      });
    });
  });

  describe('Navigation Buttons', () => {
    it('calls onSwitchToLogin when clicking back button', async () => {
      render(
        <CreateNewProfile
          defaultExpertMode={true}
          onProfileCreated={mockOnProfileCreated}
          onSwitchToLogin={mockOnSwitchToLogin}
        />
      );

      await waitFor(() => {
        expect(screen.getByText('Back to Login')).toBeInTheDocument();
      });

      const backButton = screen.getByText('Back to Login');
      fireEvent.click(backButton);

      expect(mockOnSwitchToLogin).toHaveBeenCalled();
    });

    it('shows back button in step 2', async () => {
      render(
        <CreateNewProfile
          defaultExpertMode={true}
          onProfileCreated={mockOnProfileCreated}
          onSwitchToLogin={mockOnSwitchToLogin}
        />
      );

      await waitFor(() => {
        const nextButton = screen.getByText("I've Saved My Recovery Words");
        expect(nextButton).not.toBeDisabled();
        fireEvent.click(nextButton);
      }, { timeout: 3000 });

      await waitFor(() => {
        expect(screen.getByText('Back')).toBeInTheDocument();
      });

      const backButton = screen.getByText('Back');
      fireEvent.click(backButton);

      await waitFor(() => {
        expect(screen.getByText('Step 1: Your Secret Recovery Words')).toBeInTheDocument();
      });
    });
  });

  describe('Standard Quick Onboarding Mode', () => {
    it('renders standard quick create form by default', async () => {
      render(
        <CreateNewProfile
          onProfileCreated={mockOnProfileCreated}
          onSwitchToLogin={mockOnSwitchToLogin}
        />
      );

      await waitFor(() => {
        expect(screen.getByText(/Quick Start: Set up profile/i)).toBeInTheDocument();
        expect(screen.getByPlaceholderText(/My Secure Profile/i)).toBeInTheDocument();
      });
    });

    it('switches to expert options when clicking the link', async () => {
      render(
        <CreateNewProfile
          onProfileCreated={mockOnProfileCreated}
          onSwitchToLogin={mockOnSwitchToLogin}
        />
      );

      await waitFor(() => {
        expect(screen.getByText(/Expert options/i)).toBeInTheDocument();
      });

      fireEvent.click(screen.getByText(/Expert options/i));

      await waitFor(() => {
        expect(screen.getByText('Step 1: Your Secret Recovery Words')).toBeInTheDocument();
      });
    });

    it('submits standard profile creation with default medium reach preset and retainMnemonic = true', async () => {
      let profileCreated = false;
      (invoke as Mock).mockImplementation((cmd: string) => {
        if (cmd === 'generate_mnemonic') return Promise.resolve(mockSeed12);
        if (cmd === 'get_local_instance_id') return Promise.resolve('test-instance-id');
        if (cmd === 'create_profile') {
          profileCreated = true;
          return Promise.resolve(undefined);
        }
        if (cmd === 'list_profiles') {
          return Promise.resolve(
            profileCreated ? [{ profileName: 'Alice', folderName: 'alice_folder' }] : []
          );
        }
        return Promise.resolve(undefined);
      });

      render(
        <CreateNewProfile
          onProfileCreated={mockOnProfileCreated}
          onSwitchToLogin={mockOnSwitchToLogin}
        />
      );

      await waitFor(() => {
        expect(screen.getByPlaceholderText(/My Secure Profile/i)).toBeInTheDocument();
      });

      const nameInput = screen.getByPlaceholderText(/My Secure Profile/i);
      const passwordInputs = screen.getAllByPlaceholderText('••••••••');

      fireEvent.change(nameInput, { target: { value: 'Alice' } });
      fireEvent.change(passwordInputs[0], { target: { value: 'password123' } });
      fireEvent.change(passwordInputs[1], { target: { value: 'password123' } });

      expect(screen.getByTestId('simple-mode-notice')).toBeInTheDocument();
      expect(screen.queryByTestId('reach-preset-selector')).not.toBeInTheDocument();

      fireEvent.click(screen.getByTestId('onboarding-finish-button'));

      await waitFor(() => {
        expect(invoke).toHaveBeenCalledWith('create_profile', {
          profileName: 'Alice',
          mnemonic: mockSeed12,
          passphrase: undefined,
          userPrefix: undefined,
          password: 'password123',
          localInstanceId: 'test-instance-id',
          language: 'english',
          retainMnemonic: true,
          isSeedRecovery: false,
          initialReachPreset: 'medium',
          initialSyncTargets: null,
        });
        expect(mockOnProfileCreated).toHaveBeenCalledWith('Alice', 'alice_folder');
      });
    });

    it('blocks quick profile creation on blank name, password mismatch, and < 8 char password until exact 8-char boundary passes', async () => {
      (invoke as Mock).mockImplementation((cmd: string) => {
        if (cmd === 'generate_mnemonic') return Promise.resolve(mockSeed12);
        if (cmd === 'get_local_instance_id') return Promise.resolve('test-instance-id');
        if (cmd === 'list_profiles') return Promise.resolve([]);
        if (cmd === 'create_profile') return Promise.resolve(undefined);
        return Promise.resolve(undefined);
      });

      render(
        <CreateNewProfile
          onProfileCreated={mockOnProfileCreated}
          onSwitchToLogin={mockOnSwitchToLogin}
        />
      );

      const nameInput = await screen.findByPlaceholderText(/My Secure Profile/i);
      const passwordInputs = screen.getAllByPlaceholderText('••••••••');
      const finishBtn = screen.getByTestId('onboarding-finish-button');

      // Wait for initial mnemonic generation to finish
      await waitFor(() => {
        expect(invoke).toHaveBeenCalledWith('generate_mnemonic', {
          wordCount: 12,
          language: 'english',
        });
      });

      // 1. Blank/whitespace profile name is rejected before create_profile
      fireEvent.change(nameInput, { target: { value: '   ' } });
      fireEvent.change(passwordInputs[0], { target: { value: '12345678' } });
      fireEvent.change(passwordInputs[1], { target: { value: '12345678' } });
      fireEvent.click(finishBtn);
      expect(await screen.findByText('Please enter a profile name.')).toBeInTheDocument();
      expect(invoke).not.toHaveBeenCalledWith('create_profile', expect.anything());

      // 2. Password mismatch disables submit button and rejects form submit
      fireEvent.change(nameInput, { target: { value: 'Alice' } });
      fireEvent.change(passwordInputs[0], { target: { value: '12345678' } });
      fireEvent.change(passwordInputs[1], { target: { value: '12345679' } });
      expect(finishBtn).toBeDisabled();
      fireEvent.submit(finishBtn.closest('form')!);
      expect(await screen.findByText('Error: The passwords do not match')).toBeInTheDocument();
      expect(invoke).not.toHaveBeenCalledWith('create_profile', expect.anything());

      // 3. 7-char password fails minimum 8-char check
      fireEvent.change(passwordInputs[0], { target: { value: '1234567' } });
      fireEvent.change(passwordInputs[1], { target: { value: '1234567' } });
      fireEvent.click(finishBtn);
      expect(
        await screen.findByText('Error: Password must be at least 8 characters')
      ).toBeInTheDocument();
      expect(invoke).not.toHaveBeenCalledWith('create_profile', expect.anything());

      // 4. Positive boundary: exact 8-char matching password creates profile
      fireEvent.change(passwordInputs[0], { target: { value: '12345678' } });
      fireEvent.change(passwordInputs[1], { target: { value: '12345678' } });
      fireEvent.click(finishBtn);

      await waitFor(() => {
        expect(invoke).toHaveBeenCalledWith(
          'create_profile',
          expect.objectContaining({
            profileName: 'Alice',
            password: '12345678',
          })
        );
        expect(mockOnProfileCreated).toHaveBeenCalled();
      });
    });

    it('renders sibling sync and contact inheritance checkboxes under expert subaccount mode', async () => {
      render(
        <CreateNewProfile
          defaultExpertMode={true}
          onProfileCreated={mockOnProfileCreated}
          onSwitchToLogin={mockOnSwitchToLogin}
        />
      );

      await waitFor(() => {
        const nextBtn = screen.getByText("I've Saved My Recovery Words");
        expect(nextBtn).not.toBeDisabled();
        fireEvent.click(nextBtn);
      }, { timeout: 3000 });

      const words = mockSeed12.split(' ');
      const wordLabels = await screen.findAllByTestId(/word-input-/);
      wordLabels.forEach((input) => {
        const match = (input.getAttribute('data-testid') || '').match(/word-input-(\d+)/);
        expect(match).not.toBeNull();
        fireEvent.change(input, { target: { value: words[parseInt(match![1], 10)] } });
      });
      fireEvent.click(screen.getByText('Confirm Words'));

      await screen.findByTestId('onboarding-finish-button', {}, { timeout: 4000 });
      fireEvent.click(screen.getByLabelText(/Set up as sub-account/i));

      const copySyncs = await screen.findByTestId('checkbox-copy-syncs-sibling');
      const copyContacts = screen.getByTestId('checkbox-copy-contacts-sibling');
      expect(copySyncs).toBeChecked();
      expect(copyContacts).not.toBeChecked();

      fireEvent.click(copySyncs);
      fireEvent.click(copyContacts);
      expect(copySyncs).not.toBeChecked();
      expect(copyContacts).toBeChecked();

      fireEvent.change(screen.getByPlaceholderText(/laptop, phone, or my-company/i), {
        target: { value: 'firma' },
      });
      fireEvent.change(screen.getByPlaceholderText(/My Secure Profile/i), {
        target: { value: 'Firma Profil' },
      });
      const pwInputs = screen.getAllByPlaceholderText('••••••••');
      fireEvent.change(pwInputs[0], { target: { value: 'StrongPw123!' } });
      fireEvent.change(pwInputs[1], { target: { value: 'StrongPw123!' } });
      fireEvent.click(screen.getByTestId('onboarding-finish-button'));

      await waitFor(() => {
        expect(invoke).toHaveBeenCalledWith(
          'create_profile',
          expect.objectContaining({
            profileName: 'Firma Profil',
            userPrefix: 'firma',
            copySyncsFromSibling: false,
            copyContactsFromSibling: true,
          })
        );
      });
    });
  });
});
