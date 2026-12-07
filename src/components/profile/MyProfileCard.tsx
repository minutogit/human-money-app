// src/components/profile/MyProfileCard.tsx
import React, { useState, useEffect, useCallback, useRef } from "react";
import { useTranslation } from "react-i18next";
import { AlertCircle, Edit3, RefreshCw, Share2, Tag } from "lucide-react";
import { FrontendMyMarketProfile } from "../../types";
import { marketService } from "../../services/marketService";
import { useSession, SessionContextType } from "../../context/SessionContext";
import { MY_PROFILE_UPDATED_EVENT, openOwnProfileEditor } from "../../utils/syncEvents";
import { Button } from "../ui/Button";
import { UserAvatar } from "../ui/UserAvatar";
import { hasPublicCardContent } from "../marketplace/useProfileCardEditor";
import { normalizeGeoList } from "../../utils/geoUtils";
import { formatGeoChipLabel } from "../../utils/offlineGeoMap";
import { translateError } from "../../utils/errorHelper";

export interface MyProfileCardProps {
    myProfile?: FrontendMyMarketProfile | null;
    onEdit?: () => void;
    onShare?: () => void;
    onTogglePublished?: (published: boolean) => Promise<void>;
    showSkills?: boolean;
    compact?: boolean;
}

export const MyProfileCard: React.FC<MyProfileCardProps> = ({
    myProfile: externalProfile,
    onEdit,
    onShare,
    onTogglePublished,
    showSkills = true,
    compact = false,
}) => {
    const { t } = useTranslation();
    let session: SessionContextType | null = null;
    try {
        // eslint-disable-next-line react-hooks/rules-of-hooks
        session = useSession();
    } catch {
        session = null;
    }
    const [internalProfile, setInternalProfile] = useState<FrontendMyMarketProfile | null>(null);
    const [loadFailed, setLoadFailed] = useState(false);
    const [isRetrying, setIsRetrying] = useState(false);
    const [isTogglingPublish, setIsTogglingPublish] = useState(false);
    const [publishError, setPublishError] = useState<string | null>(null);
    const mountedRef = useRef(true);
    const loadSeqRef = useRef(0);

    useEffect(() => {
        mountedRef.current = true;
        return () => {
            mountedRef.current = false;
        };
    }, []);

    const loadOwnProfile = useCallback(async (isRetryAttempt = false) => {
        if (externalProfile !== undefined) return;
        if (typeof marketService?.getMyMarketProfile !== "function") return;
        const seq = ++loadSeqRef.current;
        if (isRetryAttempt) {
            setIsRetrying(true);
        }
        try {
            const p = await marketService.getMyMarketProfile();
            if (!mountedRef.current || seq !== loadSeqRef.current) return;
            setInternalProfile(p);
            setLoadFailed(false);
        } catch {
            if (!mountedRef.current || seq !== loadSeqRef.current) return;
            setLoadFailed(true);
        } finally {
            if (isRetryAttempt && mountedRef.current && seq === loadSeqRef.current) {
                setIsRetrying(false);
            }
        }
    }, [externalProfile]);

    useEffect(() => {
        if (externalProfile !== undefined) return;
        void loadOwnProfile(false);

        const handleProfileUpdated = (e: Event) => {
            const custom = e as CustomEvent<FrontendMyMarketProfile | undefined>;
            if (custom.detail?.profile) {
                loadSeqRef.current += 1;
                setInternalProfile(custom.detail);
                setLoadFailed(false);
                setIsRetrying(false);
            } else {
                void loadOwnProfile(false);
            }
        };

        window.addEventListener(MY_PROFILE_UPDATED_EVENT, handleProfileUpdated);
        return () => {
            window.removeEventListener(MY_PROFILE_UPDATED_EVENT, handleProfileUpdated);
        };
    }, [externalProfile, loadOwnProfile]);

    const effectiveProfile = externalProfile !== undefined ? externalProfile : internalProfile;

    const handleEditClick = () => {
        if (onEdit) {
            onEdit();
        } else {
            openOwnProfileEditor();
        }
    };

    const cardHasContent = effectiveProfile
        ? hasPublicCardContent(
              effectiveProfile.profile,
              effectiveProfile.visibility,
              effectiveProfile.skills,
              effectiveProfile.ads,
          )
        : false;
    const hasDraftAds = Boolean(effectiveProfile?.ads?.some((a) => !a.published));

    const handlePublishToggle = async () => {
        if (!effectiveProfile) return;
        const nextPublished = !effectiveProfile.published;
        setPublishError(null);
        if (nextPublished && !cardHasContent) {
            handleEditClick();
            return;
        }
        setIsTogglingPublish(true);
        try {
            if (onTogglePublished) {
                await onTogglePublished(nextPublished);
            } else if (session?.protectAction) {
                const updated = await session.protectAction(async (pwd) => {
                    return await marketService.setCardPublished(nextPublished, pwd || undefined);
                });
                if (updated) {
                    setInternalProfile(updated);
                }
            }
        } catch (err) {
            setPublishError(translateError(err, t));
        } finally {
            setIsTogglingPublish(false);
        }
    };

    if (!effectiveProfile) {
        return (
            <div className="p-4 rounded-2xl bg-bg-app border border-theme-subtle space-y-3">
                <div className="flex items-center justify-between gap-3">
                    <div className="flex items-center gap-3 min-w-0">
                        <UserAvatar
                            size={42}
                            pictureUrl={session?.userAvatarUrl}
                            name={session?.displayProfileName || session?.profileName}
                        />
                        <div className="min-w-0">
                            <p className="text-sm font-bold text-theme-secondary truncate">
                                {session?.displayProfileName || session?.profileName || t("marketplace.anonymousUser", "Mein Profil")}
                            </p>
                            <p className="text-xs text-theme-light">
                                {t("profile.localProfileHint", "Profil & Visitenkarte einrichten")}
                            </p>
                        </div>
                    </div>
                    {loadFailed ? (
                        <Button
                            type="button"
                            size="sm"
                            variant="secondary"
                            disabled={isRetrying}
                            onClick={() => void loadOwnProfile(true)}
                            data-testid="my-profile-card-retry-btn"
                            className="flex items-center gap-1.5 shrink-0"
                        >
                            <RefreshCw size={14} className={isRetrying ? "animate-spin" : ""} />
                            <span>{t("common.retry", "Erneut versuchen")}</span>
                        </Button>
                    ) : (
                        <Button
                            type="button"
                            size="sm"
                            variant="primary"
                            onClick={handleEditClick}
                            disabled={externalProfile === undefined && typeof marketService?.getMyMarketProfile === "function"}
                            aria-label={t("marketplace.editProfileCardBtn", "Visitenkarte bearbeiten")}
                            className="flex items-center gap-1.5 shrink-0"
                        >
                            <Edit3 size={14} />
                            <span>{t("marketplace.editCardBtn", "Bearbeiten")}</span>
                        </Button>
                    )}
                </div>
                {loadFailed && (
                    <div
                        role="alert"
                        data-testid="my-profile-card-error"
                        className="flex items-center gap-2 rounded-xl border border-rose-200 bg-rose-50 px-3 py-2 text-xs text-rose-700"
                    >
                        <AlertCircle size={14} className="shrink-0" />
                        <span>{t("marketplace.loadCardError", "Profilkarte konnte nicht geladen werden.")}</span>
                    </div>
                )}
            </div>
        );
    }

    const ownCardName =
        [effectiveProfile.profile.firstName, effectiveProfile.profile.lastName]
            .filter(Boolean)
            .join(" ")
            .trim() || effectiveProfile.profile.organization?.trim();

    const displayName = cardHasContent
        ? ownCardName || session?.profileName || t("marketplace.anonymousUser", "Mein Profil")
        : ownCardName || t("marketplace.emptyCardTitle", "Visitenkarte noch leer");

    const firstGeo = normalizeGeoList(effectiveProfile.profile.geo)[0];
    const subtitleParts = [
        effectiveProfile.profile.organization,
        effectiveProfile.profile.address?.city,
        firstGeo ? formatGeoChipLabel(firstGeo, t) : null,
        effectiveProfile.skills.length > 0
            ? (effectiveProfile.skills.length === 1
                  ? t("marketplace.skillsCountOne", "1 Fähigkeit")
                  : t("marketplace.skillsCount", "{{count}} Fähigkeiten", {
                        count: effectiveProfile.skills.length,
                    }))
            : null,
    ].filter(Boolean);

    return (
        <div
            className={`${
                compact ? "p-4 rounded-2xl bg-bg-app/60" : "p-5 sm:p-6 rounded-3xl bg-white shadow-xs"
            } border border-theme-subtle space-y-4`}
            data-testid={effectiveProfile.published ? "my-published-card-summary" : "my-local-card-summary"}
        >
            <div className="flex flex-col lg:flex-row items-start lg:items-center justify-between gap-4 min-w-0">
                <div className="flex items-center gap-3.5 min-w-0 flex-1 w-full">
                    <UserAvatar
                        size={48}
                        rounded="2xl"
                        pictureUrl={effectiveProfile.profile.pictureUrl}
                        name={displayName}
                    />
                    <div className="min-w-0 flex-1">
                        <div className="flex flex-wrap items-center gap-2">
                            <h4 className="text-sm font-bold text-theme-secondary truncate">
                                {displayName}
                            </h4>
                            {effectiveProfile.published ? (
                                <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[10px] font-bold bg-emerald-50 text-emerald-700 border border-emerald-200">
                                    <span className="w-1.5 h-1.5 rounded-full bg-emerald-500" />
                                    <span>{t("marketplace.publishedBadge", "Veröffentlicht")}</span>
                                </span>
                            ) : (
                                <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[10px] font-bold bg-slate-100 text-slate-600 border border-slate-200">
                                    <span className="w-1.5 h-1.5 rounded-full bg-slate-400" />
                                    <span>{t("marketplace.localDraftBadge", "Nur lokal")}</span>
                                </span>
                            )}
                        </div>
                        <p className="text-xs text-theme-light mt-0.5 leading-relaxed break-words">
                            {!cardHasContent
                                ? hasDraftAds
                                    ? t(
                                          "marketplace.emptyCardWithDraftsHint",
                                          "Bitte zuerst einen Namen eintragen oder dein Entwurfs-Inserat veröffentlichen."
                                      )
                                    : t(
                                          "marketplace.emptyCardHint",
                                          "Bitte zuerst mindestens einen Namen, Ort, eine Fähigkeit oder ein Inserat eintragen."
                                      )
                                : subtitleParts.length > 0
                                  ? subtitleParts.join(" · ")
                                  : t("marketplace.noCardDetailsYet", "Noch keine Fähigkeiten oder Ort eingetragen")}
                        </p>
                    </div>
                </div>

                <div className="flex flex-wrap items-center gap-2 self-start lg:self-auto">
                    <label
                        className="inline-flex items-center gap-2 px-3 py-1.5 rounded-xl bg-white border border-theme-subtle cursor-pointer text-xs font-semibold text-theme-secondary select-none hover:border-theme-primary/40 transition-colors"
                        title={t(
                            "marketplace.publishCardSwitchHint",
                            "Aus: Nur lokal auf diesem Gerät gespeichert. · An: Signiert, teilbar und gemäß Sichtbarkeit im Netzwerk auffindbar."
                        )}
                    >
                        <input
                            type="checkbox"
                            checked={effectiveProfile.published}
                            disabled={isTogglingPublish}
                            onChange={handlePublishToggle}
                            data-testid="my-card-publish-checkbox"
                            className="rounded accent-theme-primary w-4 h-4 cursor-pointer"
                        />
                        <span>{t("marketplace.publishedToggle", "Veröffentlicht")}</span>
                    </label>

                    <Button
                        type="button"
                        size="sm"
                        variant="outline"
                        onClick={handleEditClick}
                        aria-label={t("marketplace.editProfileCardBtn", "Visitenkarte bearbeiten")}
                        className="flex items-center gap-1.5"
                    >
                        <Edit3 size={14} />
                        <span>{t("marketplace.editCardBtn", "Bearbeiten")}</span>
                    </Button>

                    {effectiveProfile.published && onShare && (
                        <Button
                            type="button"
                            size="sm"
                            variant="primary"
                            onClick={onShare}
                            className="flex items-center gap-1.5"
                        >
                            <Share2 size={14} />
                            <span>{t("marketplace.shareCardBtn", "Teilen")}</span>
                        </Button>
                    )}
                </div>
            </div>

            {publishError && (
                <div className="text-xs p-2.5 rounded-xl border bg-rose-50 text-rose-800 border-rose-200">
                    {publishError}
                </div>
            )}

            {!effectiveProfile.published && (
                <p className="text-[11px] text-theme-light leading-relaxed">
                    {t(
                        "marketplace.unpublishedCardHint",
                        "Aktiviere „Veröffentlicht“, damit deine Visitenkarte signiert wird, geteilt werden kann und über Sync-Dienste auffindbar ist."
                    )}
                </p>
            )}

            {showSkills && effectiveProfile.skills.length > 0 && (
                <div className="pt-3 border-t border-theme-subtle/50 flex flex-wrap gap-2">
                    {effectiveProfile.skills.map((s, idx) => (
                        <span
                            key={idx}
                            className="inline-flex items-center gap-1 px-2.5 py-1 rounded-xl bg-bg-app border border-theme-subtle text-xs text-theme-secondary font-medium"
                        >
                            <Tag size={11} className="text-theme-primary" />
                            <span>{s.title}</span>
                            {s.pricing && (
                                <span className="text-[10px] text-theme-light">({s.pricing})</span>
                            )}
                        </span>
                    ))}
                </div>
            )}
        </div>
    );
};

export default MyProfileCard;
