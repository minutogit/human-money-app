import React, { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Share2, ShieldCheck, Globe } from 'lucide-react';
import { profileService } from '../../../services/profileService';
import { buildSyncShareUri } from '../../../utils/humocoUri';
import { formatShortSyncUrl, isSyncListJsonUrl } from '../../../utils/syncUrl';
import { Button } from '../../ui/Button';
import { CopyButton } from '../../ui/CopyButton';
import { ModalShell } from '../../ui/ModalShell';
import { QrCodeDisplay } from '../../ui/QrCodeDisplay';

export interface SyncShareModalProps {
    isOpen: boolean;
    onClose: () => void;
    syncUrl: string;
    isTrustCircle?: boolean;
    title?: string;
}

export const SyncShareModal: React.FC<SyncShareModalProps> = ({
    isOpen,
    onClose,
    syncUrl,
    isTrustCircle = false,
    title,
}) => {
    const { t } = useTranslation();
    const [qrSvg, setQrSvg] = useState<string | null>(null);

    const shortUrl = formatShortSyncUrl(syncUrl);
    const deepLinkUri = buildSyncShareUri(syncUrl);
    const isList = isSyncListJsonUrl(syncUrl);

    useEffect(() => {
        if (!isOpen || !deepLinkUri) {
            setQrSvg(null);
            return;
        }
        let active = true;
        if (typeof profileService?.encodeTextQrSvg === 'function') {
            profileService
                .encodeTextQrSvg(deepLinkUri)
                .then((svg) => {
                    if (active && typeof svg === 'string' && svg.includes('<svg')) {
                        setQrSvg(svg);
                    }
                })
                .catch(() => {
                    if (active) setQrSvg(null);
                });
        }
        return () => {
            active = false;
        };
    }, [isOpen, deepLinkUri]);

    const resolvedTitle =
        title ||
        t('settings.syncShareModalTitle', 'Sync-Dienst teilen');

    return (
        <ModalShell
            isOpen={isOpen}
            onClose={onClose}
            maxWidth="md"
            title={
                <span className="flex items-center gap-2">
                    <Share2 size={18} className="text-theme-primary shrink-0" />
                    <span>{resolvedTitle}</span>
                </span>
            }
            footer={
                <div className="flex justify-end">
                    <Button type="button" variant="secondary" size="sm" onClick={onClose}>
                        {t('common.close', 'Schließen')}
                    </Button>
                </div>
            }
        >
            <div className="space-y-4">
                <div className="flex flex-col items-center justify-center p-4 rounded-xl border border-theme-subtle bg-theme-surface/50">
                    <QrCodeDisplay
                        svg={qrSvg}
                        value={deepLinkUri || shortUrl}
                        size={200}
                        ariaLabel={resolvedTitle}
                        qrTestId="sync-share-qr"
                    />
                    <p className="mt-2 text-[11px] text-theme-muted text-center">
                        {t(
                            'settings.syncShareQrHint',
                            'Freunde können diesen QR-Code direkt in der App scannen.',
                        )}
                    </p>
                </div>

                <div
                    className={`p-3 rounded-xl border text-xs flex items-start gap-2.5 ${
                        isTrustCircle
                            ? 'bg-emerald-50/70 border-emerald-200 text-emerald-950'
                            : 'bg-sky-50/70 border-sky-200 text-sky-950'
                    }`}
                    data-testid="sync-share-context-notice"
                >
                    {isTrustCircle ? (
                        <ShieldCheck size={16} className="text-emerald-600 shrink-0 mt-0.5" />
                    ) : (
                        <Globe size={16} className="text-sky-600 shrink-0 mt-0.5" />
                    )}
                    <p>
                        {isTrustCircle
                            ? t(
                                  'settings.syncShareNoticeTrustCircle',
                                  'Nur für deinen Vertrauenskreis: Nur freigeschaltete Kontakte oder eingeladene Mitglieder können diesen Dienst nutzen.',
                              )
                            : isList
                            ? t(
                                  'settings.syncShareNoticeList',
                                  'Öffentliche Sync-Liste: Wer diesen Link öffnet, kann die darin aufgeführten Gemeinschafts-Dienste in der App nutzen.',
                              )
                            : t(
                                  'settings.syncShareNoticePublic',
                                  'Öffentlich erreichbarer Sync-Dienst: Jeder mit diesem Link oder QR-Code kann den Dienst zum Verbinden prüfen.',
                              )}
                    </p>
                </div>

                <div className="space-y-2.5">
                    <div className="p-2.5 rounded-lg border border-theme-subtle bg-white space-y-1.5">
                        <div className="text-[11px] font-semibold text-theme-muted">
                            {t('settings.syncShareAddressLabel', 'Kurze Sync-Adresse')}
                        </div>
                        <div className="flex items-center justify-between gap-2">
                            <span
                                className="font-mono text-xs text-theme-secondary break-all"
                                data-testid="sync-share-short-url"
                            >
                                {shortUrl}
                            </span>
                            <CopyButton value={shortUrl} size="xs" />
                        </div>
                    </div>

                    {deepLinkUri && (
                        <div className="p-2.5 rounded-lg border border-theme-subtle bg-white space-y-1.5">
                            <div className="text-[11px] font-semibold text-theme-muted">
                                {t('settings.syncShareAppLinkLabel', 'Direkt-Link für die App')}
                            </div>
                            <div className="flex items-center justify-between gap-2">
                                <span
                                    className="font-mono text-[11px] text-theme-muted break-all"
                                    data-testid="sync-share-deep-link"
                                >
                                    {deepLinkUri}
                                </span>
                                <CopyButton value={deepLinkUri} size="xs" />
                            </div>
                        </div>
                    )}
                </div>
            </div>
        </ModalShell>
    );
};
