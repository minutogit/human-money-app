// src/components/marketplace/MarketplaceView.tsx
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
    ChevronDown,
    ChevronUp,
    LayoutGrid,
    Plus,
    RefreshCw,
    SlidersHorizontal,
    User,
    Users,
} from 'lucide-react';
import { formatLastSyncLabel } from '../../utils/appNotices';
import { isExactSameUserId } from '../../utils/userIdHelper';
import { Button } from '../ui/Button';
import { ConfirmationModal } from '../ui/ConfirmationModal';
import { PageLayout } from '../ui/PageLayout';
import { PageLoadingState } from '../ui/PageState';
import { SegmentedTabs } from '../ui/SegmentedTabs';
import { WotNetworkPill, WotTrustCircleDetails } from '../wot/WotTrustCircleCard';
import { BoardTab } from './BoardTab';
import { MarketplaceModals } from './MarketplaceModals';
import { MarketplaceOptionsPanel } from './MarketplaceOptionsPanel';
import { MarketPersonView } from './MarketPersonView';
import { MineTab } from './MineTab';
import { PeopleTab } from './PeopleTab';
import { useMarketplaceView, type MarketplaceTab } from './useMarketplaceView';

export type { MarketplaceTab } from './useMarketplaceView';

export interface MarketplaceViewProps {
    onBack?: () => void;
    initialSelectedDid?: string;
    initialTab?: MarketplaceTab;
    initialOpenEditor?: boolean;
}

export function MarketplaceView({
    onBack,
    initialSelectedDid,
    initialTab,
    initialOpenEditor = false,
}: MarketplaceViewProps) {
    const { t } = useTranslation();
    const view = useMarketplaceView({
        onBack,
        initialSelectedDid,
        initialTab,
        initialOpenEditor,
    });
    const [muteTarget, setMuteTarget] = useState<{ did: string; name: string } | null>(null);
    const [isMuting, setIsMuting] = useState(false);
    const [isNetworkOpen, setIsNetworkOpen] = useState(false);

    const requestMutePerson = (did: string, name: string) => {
        setMuteTarget({ did, name });
    };

    const confirmMutePerson = async () => {
        if (!muteTarget) return;
        setIsMuting(true);
        try {
            await view.handleMutePerson(muteTarget.did);
            setMuteTarget(null);
        } catch {
            // Error banner handled by useMarketplaceView
            setMuteTarget(null);
        } finally {
            setIsMuting(false);
        }
    };

    const muteConfirmationModal = (
        <ConfirmationModal
            isOpen={muteTarget !== null}
            title={t('marketplace.mutePersonConfirmTitle', 'Person ausblenden?')}
            description={t('marketplace.mutePersonConfirmDesc', {
                name: muteTarget?.name || t('marketplace.unknownPerson', 'Unbekannte Person'),
                defaultValue:
                    'Alle Inserate von {{name}} werden ausgeblendet und die Visitenkarte wird nicht mehr an deine Kontakte weitergeleitet. Du kannst das jederzeit in den Marktplatz-Optionen rückgängig machen.',
            })}
            confirmVariant="danger"
            confirmText={t('marketplace.mutePersonConfirmBtn', 'Ausblenden')}
            isProcessing={isMuting}
            onConfirm={confirmMutePerson}
            onCancel={() => {
                if (!isMuting) setMuteTarget(null);
            }}
        />
    );

    if (view.isLoading) {
        return (
            <PageLayout
                title={t('marketplace.title', 'Marktplatz')}
                onBack={view.handleBack}
                description={t('marketplace.subtitle', 'Angebote & Gesuche im Netzwerk')}
            >
                <PageLoadingState message={t('common.loading', 'Laden...')} />
            </PageLayout>
        );
    }

    if (view.selectedPerson) {
        return (
            <>
                <MarketPersonView
                    key={view.selectedPerson.recipientDid || view.selectedPerson.did}
                    person={view.selectedPerson}
                    initialInquiryAd={view.inquiryTargetAd}
                    mediaAutoLoadMaxHops={view.mediaAutoLoadMaxHops}
                    wifiOnly={view.marketPollWifiOnly}
                    onMutePerson={requestMutePerson}
                    onBack={() => {
                        view.setSelectedPersonDid(null);
                        view.setInquiryTargetAd(null);
                    }}
                />
                {muteConfirmationModal}
            </>
        );
    }

    return (
        <PageLayout
            title={t('marketplace.title', 'Marktplatz')}
            onBack={view.handleBack}
            description={t('marketplace.subtitle', 'Angebote & Gesuche im Netzwerk')}
            optionsPanel={
                view.isOptionsOpen ? (
                    <MarketplaceOptionsPanel
                        myProfile={view.currentProfile}
                        onUpdateMyProfile={view.handleUpdateMyProfileOptions}
                        storedCardCount={view.snapshot?.storedCardCount}
                        mutedPeople={view.snapshot?.mutedPeople}
                        onUnmutePerson={view.handleUnmutePerson}
                        onSettingsChanged={() => view.refreshData(false)}
                        onClose={() => view.setIsOptionsOpen(false)}
                        hasSyncService={(view.connectedSyncCount ?? 0) > 0}
                        onNavigateToSyncSettings={() => view.navigateToSettingsSection?.('sync')}
                    />
                ) : null
            }
            actions={
                <div className="flex flex-wrap items-center gap-2">
                    <Button
                        size="sm"
                        variant="outline"
                        onClick={view.handleManualSync}
                        disabled={view.isSyncing}
                        data-testid="refresh-marketplace-button"
                        title={t('marketplace.refresh')}
                        aria-label={t('marketplace.refresh')}
                        className="flex items-center gap-1.5"
                    >
                        <RefreshCw size={15} className={view.isSyncing ? 'animate-spin' : ''} />
                        <span className="hidden sm:inline text-xs font-bold">
                            {t('marketplace.refresh')}
                        </span>
                    </Button>
                    <Button
                        size="sm"
                        variant={view.isOptionsOpen ? 'secondary' : 'outline'}
                        onClick={() => view.setIsOptionsOpen((prev) => !prev)}
                        className={
                            view.isOptionsOpen
                                ? 'flex items-center gap-1.5 border-theme-primary bg-theme-primary/10 text-theme-secondary font-bold'
                                : 'flex items-center gap-1.5'
                        }
                        data-testid="toggle-marketplace-options-button"
                        title={t('marketplace.optionsTitle', 'Marktplatz-Optionen & Reichweite')}
                        aria-label={t('marketplace.optionsTitle', 'Marktplatz-Optionen & Reichweite')}
                    >
                        <SlidersHorizontal size={15} />
                        <span>{t('marketplace.optionsBtn', 'Optionen')}</span>
                        {view.isOptionsOpen ? <ChevronUp size={14} /> : <ChevronDown size={14} />}
                    </Button>
                    {view.activeTab !== 'mine' && (
                        <Button
                            size="sm"
                            onClick={view.handleCreateAdClick}
                            className="flex items-center gap-1.5 shadow-sm"
                        >
                            <Plus size={15} />
                            <span>{t('marketplace.createAdBtn', 'Inserat aufgeben')}</span>
                        </Button>
                    )}
                </div>
            }
        >
            <div className="space-y-6">
                {view.error && (
                    <div className="p-3.5 rounded-2xl bg-rose-50 border border-rose-200 text-rose-800 text-xs flex items-center justify-between gap-3">
                        <span>{view.error}</span>
                        <Button
                            size="xs"
                            variant="outline"
                            onClick={() => view.setError(null)}
                            className="text-rose-700 hover:text-rose-900 border-rose-300"
                        >
                            {t('common.dismiss', 'Ausblenden')}
                        </Button>
                    </div>
                )}

                {/* Segmented Control Tabs & Last Updated */}
                <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-2">
                    <SegmentedTabs<MarketplaceTab>
                        className="self-center sm:self-auto"
                        activeTab={view.activeTab}
                        onChange={(tab) => {
                            view.setActiveTab(tab);
                            if (tab === 'mine') {
                                view.setSelectedPersonDid(null);
                                view.setInquiryTargetAd(null);
                            }
                        }}
                        tabs={[
                            {
                                id: 'board',
                                label: t('marketplace.tabBoard', 'Pinnwand'),
                                icon: <LayoutGrid size={15} />,
                                badge:
                                    view.snapshot && view.snapshot.board.length > 0
                                        ? view.snapshot.board.length
                                        : undefined,
                            },
                            {
                                id: 'people',
                                label: t('marketplace.tabPeople', 'Menschen'),
                                icon: <Users size={15} />,
                                badge:
                                    view.snapshot && view.snapshot.people.length > 0
                                        ? view.snapshot.people.length
                                        : undefined,
                            },
                            {
                                id: 'mine',
                                label: t('marketplace.tabMine', 'Meins'),
                                icon: <User size={15} />,
                                badge: view.totalMineAdsCount > 0 ? view.totalMineAdsCount : undefined,
                            },
                        ]}
                    />
                    <div className="flex flex-wrap items-center justify-center sm:justify-end gap-2.5">
                        {view.lastSyncAt && (
                            <span
                                className="text-[11px] text-theme-light"
                                data-testid="marketplace-last-sync"
                            >
                                {t('common.lastUpdatedPrefix', 'Zuletzt aktualisiert:')}{' '}
                                {formatLastSyncLabel(view.lastSyncAt, t)}
                            </span>
                        )}
                        <WotNetworkPill
                            wotSummary={view.wotSummary}
                            contactsCount={view.wotSummary?.ratedContactsCount ?? 0}
                            isOpen={isNetworkOpen}
                            onToggle={() => setIsNetworkOpen((prev) => !prev)}
                        />
                    </div>
                </div>

                {isNetworkOpen && (
                    <WotTrustCircleDetails
                        wotSummary={view.wotSummary}
                        contactsCount={view.wotSummary?.ratedContactsCount ?? 0}
                    />
                )}

                {/* Tab content */}
                <div>
                    {view.activeTab === 'board' && (
                        <BoardTab
                            items={view.snapshot?.board || []}
                            people={view.snapshot?.people || []}
                            myCoordinates={view.currentProfile.profile.coordinates}
                            myPictureUrl={view.currentProfile.profile.pictureUrl}
                            maxDistanceKm={view.maxDistanceKm}
                            onMaxDistanceChange={view.setMaxDistanceKm}
                            mediaAutoLoadMaxHops={view.mediaAutoLoadMaxHops}
                            wifiOnly={view.marketPollWifiOnly}
                            hasSyncService={
                                view.connectedSyncCount !== null && view.connectedSyncCount > 0
                            }
                            onCreateAd={view.handleCreateAdClick}
                            onImportCard={() => view.setIsImportModalOpen(true)}
                            onNavigateToSyncSettings={() =>
                                view.navigateToSettingsSection('sync')
                            }
                            onInquire={view.handleBoardInquire}
                            onPay={view.handleBoardPay}
                            onMutePerson={requestMutePerson}
                            onOwnerClick={(ownerDid, isOwn) => {
                                if (
                                    isOwn ||
                                    (view.currentProfile?.profile?.id &&
                                        isExactSameUserId(ownerDid, view.currentProfile.profile.id))
                                ) {
                                    view.setActiveTab('mine');
                                    view.setSelectedPersonDid(null);
                                    view.setInquiryTargetAd(null);
                                } else {
                                    view.setSelectedPersonDid(ownerDid);
                                }
                            }}
                            onEditOwnAd={(ad) => {
                                const found = view.currentProfile?.ads.find((a) => a.id === ad.id);
                                view.setEditingAd(found || ad);
                                view.setIsCreateAdOpen(true);
                            }}
                        />
                    )}

                    {view.activeTab === 'people' && (
                        <PeopleTab
                            people={view.snapshot?.people || []}
                            myCoordinates={view.currentProfile.profile.coordinates}
                            maxDistanceKm={view.maxDistanceKm}
                            onMaxDistanceChange={view.setMaxDistanceKm}
                            onSelectPerson={(person) =>
                                view.setSelectedPersonDid(person.recipientDid || person.did)
                            }
                        />
                    )}

                    {view.activeTab === 'mine' && (
                        <MineTab
                            myProfile={view.currentProfile}
                            inbox={view.inboxSummary || view.defaultEmptyInbox}
                            onOpenProfileEditor={() => {
                                if (view.myProfile) view.setIsProfileEditorOpen(true);
                            }}
                            onOpenShareCard={() => view.setIsShareModalOpen(true)}
                            onTogglePublished={view.handleTogglePublished}
                            onCreateAd={view.handleCreateAdClick}
                            onEditAd={(ad) => {
                                view.setEditingAd(ad);
                                view.setIsCreateAdOpen(true);
                            }}
                            onToggleAdPublished={view.handleToggleAdPublished}
                            onRenewAd={(ad) => view.setRenewingAd(ad)}
                            onQuickRenewAd={(ad) => view.handleRenewAd(ad.id, 90)}
                            onDeleteAd={view.handleDeleteAd}
                            onOpenAdMessages={view.handleOpenAdMessages}
                        />
                    )}
                </div>
            </div>

            <MarketplaceModals
                myProfile={view.myProfile}
                currentProfile={view.currentProfile}
                activePublishedMyAdsCount={view.activePublishedMyAdsCount}
                isCreateAdOpen={view.isCreateAdOpen}
                editingAd={view.editingAd}
                renewingAd={view.renewingAd}
                isProfileEditorOpen={view.isProfileEditorOpen}
                isShareModalOpen={view.isShareModalOpen}
                isImportModalOpen={view.isImportModalOpen}
                isPublishPromptOpen={view.isPublishPromptOpen}
                onCloseAdEditor={() => {
                    view.setIsCreateAdOpen(false);
                    view.setEditingAd(null);
                }}
                onSaveAd={view.handleSaveAd}
                onCloseRenewModal={() => view.setRenewingAd(null)}
                onRenewAd={view.handleRenewAd}
                onCloseProfileEditor={() => view.setIsProfileEditorOpen(false)}
                onSaveProfile={view.handleSaveProfile}
                onCloseShareModal={() => view.setIsShareModalOpen(false)}
                onCloseImportModal={() => view.setIsImportModalOpen(false)}
                onImportSuccess={(did) => {
                    view.refreshData(false);
                    if (did) {
                        view.setSelectedPersonDid(did);
                    }
                }}
                onCancelPublishPrompt={() => {
                    view.setIsPublishPromptOpen(false);
                    view.setPendingPublishAdId(null);
                }}
                onConfirmPublishAndAd={view.handleConfirmPublishAndAd}
            />
            {muteConfirmationModal}
        </PageLayout>
    );
}

export default MarketplaceView;
