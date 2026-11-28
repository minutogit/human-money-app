// src/components/marketplace/ProfileCardEditor.tsx
import React, { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { User } from 'lucide-react';
import {
    FrontendMyMarketProfile,
    FrontendSaveMyMarketProfileRequest,
} from '../../types';
import { ModalShell } from '../ui/ModalShell';
import { Disclosure } from '../ui/Disclosure';
import { Button } from '../ui/Button';
import {
    CARD_VISIBILITY_PRESETS,
    CardPresetId,
    detectCardPreset,
    useProfileCardEditor,
} from './useProfileCardEditor';
import { ProfileCardVisibilitySection } from './ProfileCardVisibilitySection';
import { ProfileCardMediaSection } from './ProfileCardMediaSection';
import { ProfileCardContactSection } from './ProfileCardContactSection';
import { ProfileCardBioSkillsSection } from './ProfileCardBioSkillsSection';
import { ProfileCardPreview } from './ProfileCardPreview';
import { extractUserIdPrefix } from '../../utils/userIdHelper';

export type { CardPresetId };
export { CARD_VISIBILITY_PRESETS, detectCardPreset };

export interface ProfileCardEditorProps {
    isOpen: boolean;
    onClose: () => void;
    myProfile: FrontendMyMarketProfile;
    onSave: (req: FrontendSaveMyMarketProfileRequest) => Promise<void>;
}

export const ProfileCardEditor: React.FC<ProfileCardEditorProps> = ({
    isOpen,
    onClose,
    myProfile,
    onSave,
}) => {
    const { t } = useTranslation();
    const [showMobilePreview, setShowMobilePreview] = useState(false);
    useEffect(() => {
        if (!isOpen) {
            setShowMobilePreview(false);
        }
    }, [isOpen]);
    const {
        profile,
        setProfile,
        visibility,
        skills,
        allowInquiries,
        setAllowInquiries,
        published,
        setPublished,
        previewPerspective,
        setPreviewPerspective,
        isSaving,
        error,
        coordPrecision,
        geoMode,
        wideGeoPrecision,
        isLocating,
        geoError,
        applyPreset,
        cycleVisibility,
        handlePrecisionChange,
        handleGeoModeChange,
        handleWideGeoPrecisionChange,
        handleAddGeoFromCityOrInput,
        handleRemoveGeo,
        handleCoordinatesChange,
        handleFetchGps,
        handleGeocodeAddress,
        handleHideCityAndZip,
        handleAvatarFile,
        handleAddSkill,
        handleRemoveSkill,
        handleMoveSkill,
        handleSkillChange,
        handleSubmit,
    } = useProfileCardEditor({ isOpen, myProfile, onSave, onClose });

    const activePrefix = extractUserIdPrefix(myProfile.profile.id || '');

    return (
        <ModalShell
            isOpen={isOpen}
            onClose={onClose}
            maxWidth="2xl"
            className="max-w-4xl"
            title={
                <div className="flex items-center gap-2.5">
                    <div className="w-9 h-9 rounded-xl bg-theme-primary/10 text-theme-primary flex items-center justify-center">
                        <User size={18} />
                    </div>
                    <div>
                        <h2 className="text-base font-bold text-theme-secondary">
                            {t('marketplace.profileCardEditorTitle', 'Mein Profil & Visitenkarte')}
                        </h2>
                        <p className="text-xs text-theme-light">
                            {t('marketplace.profileCardEditorSubtitle', 'Gemeinsamer Editor für dein Profil und deine Visitenkarte')}
                        </p>
                    </div>
                </div>
            }
            footer={
                <div className="flex items-center justify-end gap-3">
                    <Button variant="secondary" type="button" onClick={onClose} disabled={isSaving}>
                        {t('common.cancel', 'Abbrechen')}
                    </Button>
                    <Button
                        variant="primary"
                        type="button"
                        onClick={() => void handleSubmit()}
                        data-testid="save-profile-card-button"
                        disabled={isSaving}
                    >
                        {isSaving ? t('common.saving', 'Speichern...') : t('common.save', 'Speichern')}
                    </Button>
                </div>
            }
        >
            <form id="profile-card-editor-form" onSubmit={handleSubmit} className="space-y-6 pt-2">
                {error && (
                    <div className="text-xs p-3 rounded-xl bg-rose-50 text-rose-800 border border-rose-200">
                        {error}
                    </div>
                )}

                <ProfileCardVisibilitySection
                    published={published}
                    onPublishedChange={setPublished}
                    visibility={visibility}
                    onApplyPreset={applyPreset}
                    activePrefix={activePrefix}
                />

                <div className="flex lg:hidden bg-bg-app p-1 rounded-xl border border-theme-subtle">
                    <button
                        type="button"
                        data-testid="mobile-editor-tab"
                        onClick={() => setShowMobilePreview(false)}
                        className={`flex-1 py-1.5 rounded-lg text-xs font-bold transition-colors cursor-pointer ${
                            !showMobilePreview
                                ? 'bg-white text-theme-secondary shadow-xs'
                                : 'text-theme-light hover:text-theme-secondary'
                        }`}
                    >
                        {t('marketplace.editCardBtn', 'Bearbeiten')}
                    </button>
                    <button
                        type="button"
                        data-testid="mobile-preview-toggle"
                        onClick={() => setShowMobilePreview(true)}
                        className={`flex-1 py-1.5 rounded-lg text-xs font-bold transition-colors cursor-pointer ${
                            showMobilePreview
                                ? 'bg-white text-theme-secondary shadow-xs'
                                : 'text-theme-light hover:text-theme-secondary'
                        }`}
                    >
                        {t('marketplace.mobilePreviewTab', 'Vorschau')}
                    </button>
                </div>

                <div className="grid grid-cols-1 lg:grid-cols-12 gap-8 items-start">
                    <div className={`${showMobilePreview ? 'hidden lg:block' : 'block'} lg:col-span-7 space-y-6`}>
                        <ProfileCardMediaSection
                            profile={profile}
                            visibility={visibility}
                            onProfileChange={setProfile}
                            onCycleVisibility={cycleVisibility}
                            onAvatarFile={handleAvatarFile}
                        />

                        <ProfileCardContactSection
                            profile={profile}
                            visibility={visibility}
                            coordPrecision={coordPrecision}
                            geoMode={geoMode}
                            wideGeoPrecision={wideGeoPrecision}
                            isLocating={isLocating}
                            geoError={geoError}
                            allowInquiries={allowInquiries}
                            onProfileChange={setProfile}
                            onCycleVisibility={cycleVisibility}
                            onPrecisionChange={handlePrecisionChange}
                            onGeoModeChange={handleGeoModeChange}
                            onWideGeoPrecisionChange={handleWideGeoPrecisionChange}
                            onAddGeoFromCityOrInput={handleAddGeoFromCityOrInput}
                            onRemoveGeo={handleRemoveGeo}
                            onCoordinatesChange={handleCoordinatesChange}
                            onFetchGps={handleFetchGps}
                            onGeocodeAddress={handleGeocodeAddress}
                            onHideCityAndZip={handleHideCityAndZip}
                            onAllowInquiriesChange={setAllowInquiries}
                        />

                        <Disclosure
                            title={t('marketplace.sectionSkills', 'Fähigkeiten & Angebote')}
                            badge={skills.length > 0 ? String(skills.length) : undefined}
                            defaultOpen={skills.length > 0}
                            toggleTestId="profile-skills-disclosure-toggle"
                            className="border border-theme-subtle rounded-2xl bg-white/50 overflow-hidden"
                            buttonClassName="px-4 py-3 text-xs font-black uppercase tracking-wider text-theme-secondary"
                            contentClassName="px-4 pb-4"
                        >
                            <ProfileCardBioSkillsSection
                                skills={skills}
                                onAddSkill={handleAddSkill}
                                onRemoveSkill={handleRemoveSkill}
                                onMoveSkill={handleMoveSkill}
                                onSkillChange={handleSkillChange}
                            />
                        </Disclosure>
                    </div>

                    <div className={`${showMobilePreview ? 'block' : 'hidden lg:block'} lg:col-span-5 lg:sticky lg:top-2 lg:self-start`}>
                        <ProfileCardPreview
                            profile={profile}
                            visibility={visibility}
                            skills={skills}
                            previewPerspective={previewPerspective}
                            onPerspectiveChange={setPreviewPerspective}
                        />
                    </div>
                </div>
            </form>
        </ModalShell>
    );
};
