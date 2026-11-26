import { render, screen, fireEvent } from '@testing-library/react';
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { MyProfileCard } from '../MyProfileCard';
import { FrontendMyMarketProfile } from '../../../types';
import { useSession } from '../../../context/SessionContext';

vi.mock('../../../context/SessionContext', () => ({
  useSession: vi.fn(),
}));

const baseVisibility = {
  name: 'everyone' as const,
  organization: 'everyone' as const,
  community: 'everyone' as const,
  city: 'everyone' as const,
  street: 'contacts' as const,
  email: 'contacts' as const,
  phone: 'contacts' as const,
  coordinates: 'everyone' as const,
  gender: 'nobody' as const,
  url: 'everyone' as const,
  picture: 'everyone' as const,
};

describe('MyProfileCard Component', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    (useSession as unknown as ReturnType<typeof vi.fn>).mockReturnValue({
      profileName: 'Local Wallet Name',
      userAvatarUrl: undefined,
      protectAction: vi.fn(),
    });
  });

  it('shows empty-card hint instead of spoofing session.profileName and opens editor when publishing an empty card', () => {
    const onEdit = vi.fn();
    const onTogglePublished = vi.fn().mockResolvedValue(undefined);
    const emptyCardProfile: FrontendMyMarketProfile = {
      profile: { id: 'did:key:z6MkEmpty' },
      visibility: baseVisibility,
      skills: [],
      maxHops: 2,
      validityYears: 2,
      allowInquiries: true,
      published: false,
      qrIsPartial: false,
      ads: [],
    };

    render(
      <MyProfileCard
        myProfile={emptyCardProfile}
        onEdit={onEdit}
        onTogglePublished={onTogglePublished}
      />
    );

    expect(screen.queryByText('Local Wallet Name')).not.toBeInTheDocument();
    expect(screen.getByText(/Visitenkarte noch leer|Business card is still empty/i)).toBeInTheDocument();

    fireEvent.click(screen.getByTestId('my-card-publish-checkbox'));
    expect(onTogglePublished).not.toHaveBeenCalled();
    expect(onEdit).toHaveBeenCalledTimes(1);
  });
});
