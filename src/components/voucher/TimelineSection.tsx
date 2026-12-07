import { FileSignature, History, CheckCircle2, Trash2, MapPin, Building2, ExternalLink } from 'lucide-react';
import { Card } from '../ui/Card';
import { HelpIcon } from '../ui/HelpIcon';
import { ExternalContactLink } from '../ui/ExternalContactLink';
import { Advanced } from '../ui/Advanced';
import { TechId } from '../ui/TechId';
import { useTranslation } from 'react-i18next';
import { VoucherDetails, VoucherStatus } from '../../types';
import { translateSignatureRole } from '../../utils/signatureHints';
import { buildCleanAddress } from '../../utils/profileDisclosure';

interface TimelineSectionProps {
  signatures: VoucherDetails['voucher']['signatures'];
  transactions: VoucherDetails['voucher']['transactions'];
  displayCurrency: string;
  onRemoveSignature: (id: string) => void;
  voucherStatus: VoucherStatus;
}

export function TimelineSection({
  signatures,
  transactions,
  displayCurrency,
  onRemoveSignature,
  voucherStatus
}: TimelineSectionProps) {
  const { t } = useTranslation();
  const formatDateTime = (iso?: string) => iso ? new Date(iso).toLocaleString() : t('common.na');
  const normalizedStatus = (
    typeof voucherStatus === 'string'
      ? voucherStatus
      : Object.keys(voucherStatus || {})[0] || ''
  ).toLowerCase();

  return (
    <div className="space-y-6">
      <Card className="border-none shadow-premium" header={
        <div className="flex items-center gap-1.5">
          <FileSignature size={18} className="text-theme-primary" />
          <span className="font-black text-xs uppercase tracking-widest">{t('voucher.signaturesHeader')}</span>
          <HelpIcon topic="voucherSignatures" size={13} />
        </div>
      }>
        <div className="space-y-4">
          {signatures.map((sig) => {
            const isCreator = sig.role === "creator" || sig.role === "issuer";
            const signerName = [sig.details?.firstName, sig.details?.lastName]
              .filter(Boolean)
              .join(' ');
            const signerOrg = [
              sig.details?.organization?.trim(),
              sig.details?.community?.trim(),
            ]
              .filter(Boolean)
              .join(' · ');
            const cleanAddr = buildCleanAddress(sig.details?.address);
            const hasContact = Boolean(
              sig.details?.email?.trim() || sig.details?.phone?.trim() || sig.details?.url?.trim(),
            );
            const safeUrl = (() => {
              const raw = sig.details?.url?.trim();
              if (!raw) return null;
              try {
                const parsed = new URL(raw);
                return parsed.protocol === 'http:' || parsed.protocol === 'https:' ? raw : null;
              } catch {
                return null;
              }
            })();

            return (
              <div key={sig.signatureId} className="relative pl-8 pb-4 last:pb-0">
                <div className="absolute left-[11px] top-2 bottom-0 w-0.5 bg-theme-subtle/30"></div>
                <div className={`absolute left-0 top-1.5 w-[24px] h-[24px] rounded-full flex items-center justify-center border-4 border-bg-app z-10 ${isCreator ? 'bg-theme-primary text-white' : 'bg-theme-subtle text-theme-light'}`}>
                  <CheckCircle2 size={10} />
                </div>
                
                <div className="bg-white/40 border border-theme-subtle/30 rounded-2xl p-4 flex items-start justify-between gap-3 group hover:border-theme-primary/30 transition-all shadow-sm">
                  <div className="space-y-1.5 min-w-0">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="text-[10px] font-black uppercase tracking-widest text-theme-light">
                        {translateSignatureRole(sig.role, t)}
                      </span>
                      <span className="text-xs font-bold text-theme-secondary">
                        {signerName || signerOrg || ''}
                      </span>
                      {signerName && signerOrg && (
                        <span className="inline-flex items-center gap-1 text-[11px] text-theme-light">
                          <Building2 size={11} />
                          <span>{signerOrg}</span>
                        </span>
                      )}
                    </div>
                    {(cleanAddr?.fullAddress || hasContact) && (
                      <div
                        data-testid="signature-extra-details"
                        className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px] text-theme-light"
                      >
                        {cleanAddr?.fullAddress && (
                          <span className="inline-flex items-center gap-1">
                            <MapPin size={11} className="shrink-0" />
                            <span>{cleanAddr.fullAddress}</span>
                          </span>
                        )}
                        {sig.details?.email?.trim() && (
                          <span className="text-theme-accent">{sig.details.email.trim()}</span>
                        )}
                        {sig.details?.phone?.trim() && (
                          <span>{sig.details.phone.trim()}</span>
                        )}
                        {sig.details?.url?.trim() &&
                          (safeUrl ? (
                            <ExternalContactLink
                              kind="url"
                              value={sig.details.url.trim()}
                              className="inline-flex items-center gap-0.5 text-theme-primary hover:underline cursor-pointer"
                            >
                              <ExternalLink size={10} />
                              <span>{safeUrl}</span>
                            </ExternalContactLink>
                          ) : (
                            <span>{sig.details.url.trim()}</span>
                          ))}
                      </div>
                    )}
                    {sig.statement && (
                      <p className="mt-1 text-xs italic text-theme-secondary bg-theme-surface/70 px-2 py-1 rounded border border-theme-border/60">
                        &ldquo;{sig.statement}&rdquo;
                      </p>
                    )}
                    {sig.signerId && (
                      <Advanced>
                        <TechId value={sig.signerId} kind="did" />
                      </Advanced>
                    )}
                  </div>
                  <div className="flex items-center gap-3 shrink-0">
                    <span className="text-[10px] font-bold text-theme-light opacity-60">{formatDateTime(sig.signatureTime)}</span>
                    {normalizedStatus === "incomplete" && !isCreator && (
                      <button 
                        type="button"
                        className="p-1.5 rounded-lg opacity-100 sm:opacity-0 sm:group-hover:opacity-100 focus-visible:opacity-100 hover:bg-rose-50 text-rose-500 transition-all"
                        onClick={() => onRemoveSignature(sig.signatureId)}
                        aria-label={t('voucher.removeSignatureTitle', 'Unterschrift entfernen')}
                        data-testid="remove-signature"
                      >
                        <Trash2 size={14} />
                      </button>
                    )}
                  </div>
                </div>
              </div>
            );
          })}
        </div>
      </Card>

      <Advanced>
        <Card className="border-none shadow-premium" header={
          <div className="flex items-center gap-2">
            <History size={18} className="text-theme-primary" />
            <span className="font-black text-xs uppercase tracking-widest">{t('voucher.transactionHistoryHeader')}</span>
          </div>
        }>
          <div className="space-y-3 max-h-[300px] overflow-y-auto pr-2 custom-scrollbar">
            {transactions.slice().reverse().map((tItem) => (
              <div key={tItem.tId} className="p-3 bg-white/40 border border-theme-subtle/30 rounded-xl relative">
                <div className="flex justify-between items-start mb-2">
                  <span className={`text-[8px] font-black uppercase px-2 py-0.5 rounded-full ${tItem.tType === 'init' ? 'bg-emerald-500 text-white' : 'bg-theme-secondary text-white'}`}>
                    {t(`voucher.txType.${tItem.tType}`, { defaultValue: tItem.tType })}
                  </span>
                  <span className="text-xs font-black text-theme-primary">
                    {tItem.amount} {displayCurrency}
                  </span>
                </div>
                <div className="space-y-1.5">
                  <div className="text-[9px] text-theme-light flex items-center justify-between gap-2 flex-wrap">
                    <span className="inline-flex items-center gap-1.5">
                      <span>{t('transfer.from')}:</span>
                      {tItem.senderId ? <TechId value={tItem.senderId} kind="did" /> : <span>{t('voucher.timelineSystem').toUpperCase()}</span>}
                    </span>
                    <span>{formatDateTime(tItem.tTime).split(',')[0]}</span>
                  </div>
                </div>
              </div>
            ))}
          </div>
        </Card>
      </Advanced>
    </div>
  );
}
