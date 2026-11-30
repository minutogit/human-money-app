import { User, UserPlus, MoreVertical, Shield, MapPin, Building2, ExternalLink, ShieldAlert, CheckCircle2, Heart, Briefcase } from 'lucide-react';
import { Card } from '../ui/Card';
import { Button } from '../ui/Button';
import { InfoRow } from '../ui/InfoRow';
import { HelpIcon } from '../ui/HelpIcon';
import { Advanced } from '../ui/Advanced';
import { TechId } from '../ui/TechId';
import { useTranslation } from 'react-i18next';
import { PublicProfile, TrustStatus } from '../../types';
import { formatGeoChipLabel } from '../../utils/offlineGeoMap';
import { buildCleanAddress } from '../../utils/profileDisclosure';

interface CreatorSectionProps {
  creator: PublicProfile;
  trustStatus: TrustStatus;
  isContact: boolean;
  isOwnVoucher?: boolean;
  onManageContact: () => void;
}

export function CreatorSection({
  creator,
  trustStatus,
  isContact,
  isOwnVoucher = false,
  onManageContact
}: CreatorSectionProps) {
  const { t } = useTranslation();

  return (
    <div className="space-y-6">
      <Card className="border-none shadow-premium" header={
        <div className="flex items-center justify-between w-full">
          <div className="flex items-center gap-1.5">
            <User size={18} className="text-theme-primary" />
            <span className="font-black text-xs uppercase tracking-widest">{t('voucher.creatorHeader')}</span>
            <HelpIcon topic="voucherCreator" size={13} />
          </div>
          {!isOwnVoucher && (
            <Button 
              variant="outline" 
              size="xs" 
              data-testid="creator-manage-contact-btn"
              aria-label={isContact ? t('contacts.editContact') : t('history.saveAsContact')}
              className="h-8 rounded-lg"
              onClick={onManageContact}
            >
              {isContact ? <MoreVertical size={14} /> : <UserPlus size={14} />}
            </Button>
          )}
        </div>
      }>
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-8 p-2">
          <div className="space-y-6">
            <InfoRow label={t('voucher.legalNameLabel')} icon={User}>{[creator.firstName, creator.lastName].filter(Boolean).join(' ')}</InfoRow>
            {creator.id && (
              <Advanced>
                <InfoRow label={t('voucher.accountIdLabel')} icon={Shield}>
                  <TechId value={creator.id} kind="did" />
                </InfoRow>
              </Advanced>
            )}
            {(() => {
              const cleanAddr = buildCleanAddress(creator.address);
              if (!cleanAddr) return null;
              const streetLine = [cleanAddr.street, cleanAddr.houseNumber].filter(Boolean).join(' ');
              const cityLine = [cleanAddr.zipCode, cleanAddr.city].filter(Boolean).join(' ');
              const lines = [streetLine, cityLine, cleanAddr.country].filter(Boolean);
              const displayLines = lines.length > 0 ? lines : [cleanAddr.fullAddress].filter(Boolean);
              return (
                <InfoRow label={t('voucher.postalAddressLabel')} icon={MapPin}>
                  {displayLines.map((line, idx) => (
                    <span key={`${idx}-${line}`} className="block">
                      {line}
                    </span>
                  ))}
                </InfoRow>
              );
            })()}
            <Advanced>
              <InfoRow label={t('voucher.geoLabel', 'Einlöse-Region')} icon={MapPin}>
                {creator.geo && creator.geo.length > 0
                  ? creator.geo.map((entry) => formatGeoChipLabel(entry, t)).join(' · ')
                  : '—'}
              </InfoRow>
            </Advanced>
          </div>
          <div className="space-y-6">
            <InfoRow label={t('voucher.orgCommunityLabel')} icon={Building2}>
              {[creator.organization?.trim(), creator.community?.trim()].filter(Boolean).join(' · ') ||
                t('voucher.independent')}
            </InfoRow>
            {(creator.email?.trim() || creator.phone?.trim() || creator.url?.trim()) && (
              <InfoRow label={t('voucher.contactChannelsLabel')} icon={ExternalLink}>
                {creator.email && <div className="text-theme-accent">{creator.email}</div>}
                {creator.phone && <div>{creator.phone}</div>}
                {creator.url && (() => {
                  let isSafeHttpUrl = false;
                  try {
                    const parsed = new URL(creator.url);
                    isSafeHttpUrl = parsed.protocol === 'http:' || parsed.protocol === 'https:';
                  } catch {
                    isSafeHttpUrl = false;
                  }
                  return isSafeHttpUrl ? (
                    <a href={creator.url} target="_blank" rel="noopener noreferrer" className="text-theme-primary hover:underline block">{creator.url}</a>
                  ) : (
                    <span className="block">{creator.url}</span>
                  );
                })()}
              </InfoRow>
            )}
            {(creator.gender === "1" || creator.gender === "2") && (
              <InfoRow label={t('voucher.genderOrientationLabel')}>
                {creator.gender === "1" ? t('gender.male') : t('gender.female')}
              </InfoRow>
            )}
            <InfoRow label={t('voucher.reputationStatusLabel')}>
              {typeof trustStatus === 'object' && trustStatus !== null && 'knownOffender' in trustStatus ? (
                <span className="text-rose-500 font-black uppercase text-[10px] tracking-widest flex items-center gap-2">
                  <ShieldAlert size={14} /> {t('voucher.highRiskAccount')}
                </span>
              ) : (
                <span className="text-emerald-500 font-black uppercase text-[10px] tracking-widest flex items-center gap-2">
                  <CheckCircle2 size={14} /> {t('voucher.cleanReputation')}
                </span>
              )}
            </InfoRow>
          </div>
        </div>
      </Card>

      {(creator.serviceOffer || creator.needs) && (
        <Card className="border-none shadow-premium" header={
          <div className="flex items-center gap-2">
            <Heart size={18} className="text-theme-primary" />
            <span className="font-black text-xs uppercase tracking-widest">{t('voucher.communityOfferingsHeader')}</span>
          </div>
        }>
          <div className="grid grid-cols-1 md:grid-cols-2 gap-8 p-2">
            <InfoRow label={t('voucher.helpWithLabel')} icon={Briefcase}>{creator.serviceOffer}</InfoRow>
            <InfoRow label={t('voucher.lookingForLabel')} icon={Heart}>{creator.needs}</InfoRow>
          </div>
        </Card>
      )}
    </div>
  );
}
