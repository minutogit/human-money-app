// src/components/settings/ProfileTab.tsx
import React, { useState, useEffect } from 'react';
import { useTranslation } from 'react-i18next';
import {
    Fingerprint,
    Globe,
    User,
    SlidersHorizontal,
    Shield,
    Eye,
    EyeOff,
    CheckCircle2,
} from 'lucide-react';
import { Card } from '../ui/Card';
import { LanguageSelector } from '../ui/LanguageSelector';
import { UiModeToggle } from '../ui/UiModeToggle';
import { HelpIcon } from '../ui/HelpIcon';
import { TechId } from '../ui/TechId';
import { MyProfileCard } from '../profile/MyProfileCard';
import { useSession } from '../../context/SessionContext';
import { AppConfigDto, PrivacyDefault, SecurityPolicyPatch } from '../../types';
import { settingsService } from '../../services/settingsService';
import { logger } from '../../utils/log';
import { stringifyError, translateError } from '../../utils/errorHelper';

export interface ProfileTabProps {
    userId: string;
    config?: AppConfigDto | null;
    onPatchSecurityPolicy?: (patch: SecurityPolicyPatch) => Promise<boolean | void> | void;
    onConfigUpdated?: (newConfig: AppConfigDto) => void;
}

export const ProfileTab: React.FC<ProfileTabProps> = ({
    userId,
    config,
    onPatchSecurityPolicy,
    onConfigUpdated,
}) => {
    const { t } = useTranslation();
    const { protectAction } = useSession();
    const [marketSendCardOnPayment, setMarketSendCardOnPayment] = useState<boolean>(
        config?.uiPreferences.marketSendCardOnPayment ?? false,
    );
    const [errorMsg, setErrorMsg] = useState<string | null>(null);
    const privacyDefault = config?.securityPolicy.privacyDefault;

    useEffect(() => {
        if (config) {
            setMarketSendCardOnPayment(config.uiPreferences.marketSendCardOnPayment ?? false);
        }
    }, [config]);

    const handleSaveSendCardToggle = async (val: boolean) => {
        const prev = marketSendCardOnPayment;
        setMarketSendCardOnPayment(val);
        setErrorMsg(null);
        try {
            const updatedUi = await protectAction(async (pwd) => {
                return await settingsService.patchUiPreferences(
                    { marketSendCardOnPayment: val },
                    pwd || undefined,
                );
            });
            if (updatedUi && config && onConfigUpdated) {
                onConfigUpdated({ ...config, uiPreferences: updatedUi });
            }
        } catch (err) {
            logger.error(`Failed to save marketSendCardOnPayment: ${stringifyError(err)}`);
            setMarketSendCardOnPayment(prev);
            setErrorMsg(translateError(err, t));
        }
    };

    return (
        <div id="settings-profile-section" className="space-y-6 animate-in fade-in slide-in-from-bottom-4 duration-500">
            {/* 1. Profil & Visitenkarte */}
            <Card header={
                <div className="flex items-center gap-2">
                    <User size={18} className="text-theme-primary" />
                    <span className="font-black text-xs uppercase tracking-widest">{t('settings.profileAndCardTitle')}</span>
                </div>
            }>
                <div className="space-y-4">
                    <MyProfileCard compact showSkills={false} />

                    {/* Marketplace Send Card On Payment Toggle */}
                    {errorMsg && (
                        <div className="p-3 bg-rose-50 border border-rose-200 text-rose-700 text-xs rounded-xl flex items-center justify-between">
                            <span>{errorMsg}</span>
                            <button type="button" onClick={() => setErrorMsg(null)} className="text-rose-500 hover:text-rose-700 font-bold ml-2">×</button>
                        </div>
                    )}
                    <div className="flex items-start gap-3 p-3 bg-white dark:bg-slate-900 border border-theme-subtle rounded-xl hover:border-theme-primary/40 transition-colors pt-3">
                        <input
                            type="checkbox"
                            id="profileSendCardOnPayment"
                            checked={marketSendCardOnPayment}
                            onChange={(e) => handleSaveSendCardToggle(e.target.checked)}
                            className="mt-0.5 accent-theme-primary cursor-pointer"
                        />
                        <div className="flex-1">
                            <label htmlFor="profileSendCardOnPayment" className="text-xs font-medium text-theme-secondary leading-relaxed cursor-pointer">
                                {t('settings.marketSendCardOnPayment')}
                            </label>
                            <label htmlFor="profileSendCardOnPayment" className="block text-[10px] text-theme-light/60 font-normal cursor-pointer">
                                {t('settings.marketSendCardOnPaymentDesc')}
                            </label>
                            <p className="mt-1 text-[10px] text-amber-700 bg-amber-50/70 p-2 rounded-lg border border-amber-200/60 leading-relaxed">
                                {t('settings.marketSendCardOnPaymentPrivacyNote')}
                            </p>
                        </div>
                    </div>
                </div>
            </Card>

            {/* 2. Privatsphäre beim Senden */}
            <div id="settings-privacy-section">
                <Card
                    header={
                        <div className="flex items-center gap-2">
                            <Shield size={18} className="text-theme-primary" />
                            <span className="font-black text-xs uppercase tracking-widest">
                                {t('settings.privacyProtocolsTitle')}
                            </span>
                            <HelpIcon topic="settingsPrivacy" size={15} />
                        </div>
                    }
                >
                    <div className="space-y-4">
                        <p className="text-xs text-theme-light font-medium">
                            {t('settings.privacyProtocolsDescription')}
                        </p>
                        <div className="grid grid-cols-1 md:grid-cols-3 gap-4">
                            {[
                                {
                                    id: 'ask',
                                    label: t('settings.privacyModeInteractive'),
                                    icon: Fingerprint,
                                    desc: t('settings.privacyModeInteractiveDesc'),
                                },
                                {
                                    id: 'stealth',
                                    label: t('settings.privacyModeStealth'),
                                    icon: EyeOff,
                                    desc: t('settings.privacyModeStealthDesc'),
                                },
                                {
                                    id: 'public',
                                    label: t('settings.privacyModePublic'),
                                    icon: Eye,
                                    desc: t('settings.privacyModePublicDesc'),
                                },
                            ].map((mode) => (
                                <label
                                    key={mode.id}
                                    className={`relative flex flex-col p-4 rounded-2xl border-2 transition-all cursor-pointer group ${
                                        privacyDefault === mode.id
                                            ? 'bg-theme-primary/5 border-theme-primary shadow-sm'
                                            : 'bg-white border-theme-subtle hover:border-theme-primary/30'
                                    }`}
                                >
                                    <input
                                        type="radio"
                                        name="privacyDefault"
                                        value={mode.id}
                                        checked={privacyDefault === mode.id}
                                        onChange={(e) =>
                                            void onPatchSecurityPolicy?.({
                                                privacyDefault: e.target.value as PrivacyDefault,
                                            })
                                        }
                                        className="absolute opacity-0"
                                    />
                                    <mode.icon
                                        className={`mb-3 transition-colors ${
                                            privacyDefault === mode.id
                                                ? 'text-theme-primary'
                                                : 'text-theme-light group-hover:text-theme-secondary'
                                        }`}
                                        size={20}
                                    />
                                    <span
                                        className={`text-sm font-black tracking-tight ${
                                            privacyDefault === mode.id
                                                ? 'text-theme-primary'
                                                : 'text-theme-secondary'
                                        }`}
                                    >
                                        {mode.label}
                                    </span>
                                    <span className="text-[10px] font-medium text-theme-light mt-1">
                                        {mode.desc}
                                    </span>
                                    {privacyDefault === mode.id && (
                                        <div className="absolute top-3 right-3 text-theme-primary">
                                            <CheckCircle2 size={16} />
                                        </div>
                                    )}
                                </label>
                            ))}
                        </div>
                    </div>
                </Card>
            </div>

            {/* 3. Sprache, Ansicht & Benutzer-ID (gebündelt in 1 Karte) */}
            <Card header={
                <div className="flex items-center gap-2">
                    <SlidersHorizontal size={18} className="text-theme-primary" />
                    <span className="font-black text-xs uppercase tracking-widest">
                        {t('settings.preferencesAndIdTitle', 'Sprache, Ansicht & Benutzer-ID')}
                    </span>
                </div>
            }>
                <div className="space-y-5">
                    <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-3">
                        <div className="flex items-center gap-2">
                            <Globe size={15} className="text-theme-primary shrink-0" />
                            <span className="text-xs font-bold text-theme-secondary">
                                {t('settings.languageTitle')}
                            </span>
                        </div>
                        <LanguageSelector variant="select" />
                    </div>

                    <div className="pt-4 border-t border-theme-subtle/50 space-y-2.5">
                        <span className="text-xs font-bold text-theme-secondary block">
                            {t('settings.viewModeTitle')}
                        </span>
                        <p className="text-xs text-theme-light leading-relaxed">
                            {t('settings.viewModeSubtitle')}
                        </p>
                        <UiModeToggle variant="full" />
                    </div>

                    <div className="pt-4 border-t border-theme-subtle/50 space-y-2">
                        <div className="flex items-center gap-2">
                            <Fingerprint size={15} className="text-theme-primary shrink-0" />
                            <span className="text-xs font-bold text-theme-secondary">
                                {t('profile.userIdTitle')}
                            </span>
                            <HelpIcon topic="benutzerId" size={14} />
                        </div>
                        <TechId value={userId} kind="did" className="py-1.5 px-3" />
                    </div>
                </div>
            </Card>
        </div>
    );
};

export default ProfileTab;
