// src/components/wot/WotNetworkOptionsPanel.tsx
import { useTranslation } from 'react-i18next';
import { Shield, MoreHorizontal, CloudOff, Settings } from 'lucide-react';
import { PageOptionsPanel } from '../ui/PageOptionsPanel';
import { Advanced } from '../ui/Advanced';
import { Button } from '../ui/Button';
import { ReachPresetSelector } from '../settings/ReachPresetSelector';
import { ReachPresetDto, WotSummaryDto } from '../../types';

export interface WotNetworkOptionsPanelProps {
    wotSummary: WotSummaryDto | null;
    currentMaxHops: number;
    isUpdatingHops: boolean;
    hasSyncService: boolean;
    protectAction?: <T>(fn: (password: string | null) => Promise<T>) => Promise<T | void>;
    onSelectMaxHops: (hops: number) => void;
    onRefreshWot?: (dto: ReachPresetDto) => void;
    onOpenTrustListModal: () => void;
    onNavigateToSyncSettings: () => void;
    onClose?: () => void;
    className?: string;
}

export function WotNetworkOptionsPanel({
    wotSummary,
    currentMaxHops,
    isUpdatingHops,
    hasSyncService,
    protectAction,
    onSelectMaxHops,
    onRefreshWot,
    onOpenTrustListModal,
    onNavigateToSyncSettings,
    onClose,
    className = '',
}: WotNetworkOptionsPanelProps) {
    const { t } = useTranslation();

    return (
        <PageOptionsPanel
            title={t('contacts.networkOptionsModalTitle', 'Netzwerk-Optionen & Reichweite')}
            icon={<Shield size={18} />}
            helpTopic="wotNetwork"
            onClose={onClose}
            className={className}
            data-testid="wot-network-options-panel"
        >
            <div className="space-y-4">
                {/* Block 1 – Scoped 3-tier WoT Reach Selector */}
                <div className="space-y-3" data-testid="expanded-network-options">
                    <ReachPresetSelector
                        scope="wot"
                        protectAction={protectAction}
                        initialOwnListMaxHops={currentMaxHops}
                        disabled={isUpdatingHops}
                        onWotMaxHopsChange={onSelectMaxHops}
                        onChanged={onRefreshWot}
                    />
                </div>

                {/* Block 2 – Offline Trust Lists card (Expert only) */}
                <Advanced>
                    <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-3 p-3 bg-white/70 border border-theme-subtle rounded-xl">
                        <div className="flex-1 min-w-0">
                            <h5 className="text-xs font-bold text-theme-secondary">
                                {t('contacts.trustListMenuBtn', 'Vertrauensliste')}
                            </h5>
                            <p className="text-[11px] text-theme-light mt-0.5 leading-relaxed">
                                {wotSummary && (wotSummary.ratedContactsCount > 0 || wotSummary.importedPeerListsCount > 0)
                                    ? `${t('contacts.wotBannerStats', {
                                          rated: wotSummary.ratedContactsCount,
                                          lists: wotSummary.importedPeerListsCount,
                                      })} · ${t('contacts.trustListMenuDesc', 'Vertrauenslisten offline teilen oder einlesen')}`
                                    : t('contacts.trustListMenuDesc', 'Vertrauenslisten offline teilen oder einlesen')}
                            </p>
                        </div>
                        <Button
                            type="button"
                            variant="secondary"
                            size="sm"
                            onClick={onOpenTrustListModal}
                            className="rounded-xl text-xs py-1.5 px-3 gap-1.5 whitespace-nowrap self-start sm:self-auto shrink-0"
                            title={t('contacts.trustListMenuDesc', 'Vertrauenslisten offline teilen oder einlesen')}
                            data-testid="trust-list-menu-button"
                        >
                            <MoreHorizontal size={13} />
                            <span>{t('contacts.trustListMenuBtn', 'Vertrauensliste')}</span>
                        </Button>
                    </div>
                </Advanced>

                {/* Block 3 – Sync Service recommendation banner */}
                {!hasSyncService && (
                    <div
                        data-testid="sync-service-recommendation"
                        className="p-3 rounded-xl bg-amber-500/10 border border-amber-500/20 flex flex-col sm:flex-row sm:items-center justify-between gap-3 text-amber-950"
                    >
                        <div className="flex items-start sm:items-center gap-2.5">
                            <CloudOff size={16} className="text-amber-600 shrink-0 mt-0.5 sm:mt-0" />
                            <p className="text-xs font-medium text-amber-900 leading-relaxed">
                                <span className="font-bold text-amber-950">
                                    {t('contacts.syncRecommendationTitle', 'Empfohlen')}:
                                </span>{' '}
                                {t('contacts.syncRecommendationDesc', 'Verbinde einen Sync-Dienst, damit Zahlungen, Gutschein-Garantien und Vertrauenseinstufungen automatisch im Hintergrund fließen und du Dateien nicht manuell austauschen musst.')}
                            </p>
                        </div>
                        <Button
                            type="button"
                            size="xs"
                            variant="secondary"
                            onClick={onNavigateToSyncSettings}
                            className="self-start sm:self-auto shrink-0 bg-white hover:bg-amber-50 border-amber-200 text-amber-900 font-bold text-xs gap-1.5 shadow-xs"
                        >
                            <Settings size={13} />
                            <span>{t('contacts.connectSyncServiceBtn', 'Sync-Dienst verbinden')}</span>
                        </Button>
                    </div>
                )}
            </div>
        </PageOptionsPanel>
    );
}

export default WotNetworkOptionsPanel;
