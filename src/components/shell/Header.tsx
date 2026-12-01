// src/components/Header.tsx
import React, { useState } from "react";
import { useTranslation } from "react-i18next";
import { QrCode } from "lucide-react";
import logo from "../../assets/logo.png";
import { useNavigation } from "../../context/NavigationContext";
import { useSession } from "../../context/SessionContext";
import { StatusChip } from "./StatusChip";
import { NotificationBell } from "./NotificationBell";
import { INTERNAL_VIEWS, VIEW_TITLE_KEYS, resolveHeaderTitleKey } from "./shellRoutes";
import { QuickContactModal } from "../profile/QuickContactModal";

export { VIEW_TITLE_KEYS, resolveHeaderTitleKey };

export const Header: React.FC = () => {
    const { t } = useTranslation();
    const { appState, navigate, setSidebarOpen } = useNavigation();
    const { isAuthenticated } = useSession();
    const isLoggedIn = isAuthenticated;

    const [isQuickModalOpen, setIsQuickModalOpen] = useState(false);

    if (!INTERNAL_VIEWS.includes(appState.view) || !isLoggedIn) {
        return null;
    }

    const titleKey = resolveHeaderTitleKey(appState);

    return (
        <header className="relative shrink-0 z-30 flex min-h-16 pt-[env(safe-area-inset-top,0px)] items-center justify-between gap-2 border-b border-theme-subtle bg-white dark:bg-gray-900 px-2.5 sm:px-4 md:px-6 shadow-xs">
            <div className="flex items-center gap-1.5 sm:gap-3 flex-1 min-w-0 overflow-hidden">
                <button
                    onClick={() => setSidebarOpen(true)}
                    className="rounded-xl p-1.5 sm:p-2 text-theme-secondary hover:bg-bg-app focus:outline-none focus:ring-2 focus:ring-theme-accent md:hidden shrink-0"
                    aria-label={t('sidebar.openNavigation', 'Navigation öffnen')}
                >
                    <svg className="h-6 w-6" fill="none" stroke="currentColor" viewBox="0 0 24 24">
                        <path strokeLinecap="round" strokeLinejoin="round" strokeWidth="2" d="M4 6h16M4 12h16M4 18h16"></path>
                    </svg>
                </button>
                <div className="flex items-center gap-1.5 sm:gap-2.5 min-w-0 flex-1">
                    <img src={logo} alt={t('common.logo', 'Logo')} className="w-6 h-6 sm:w-7 sm:h-7 object-contain md:hidden shrink-0" />
                    <h1 className="text-[13px] sm:text-base md:text-lg font-bold text-theme-primary leading-tight line-clamp-2 break-words min-w-0">
                        {t(titleKey)}
                    </h1>
                </div>
            </div>

            <div className="flex items-center gap-1.5 sm:gap-3 shrink-0">
                <button
                    type="button"
                    onClick={() => setIsQuickModalOpen(true)}
                    data-testid="header-paste-link-btn"
                    title={t("common.shareAndScanTooltip", "Mein Profil teilen oder Link, Code & Datei empfangen")}
                    className="inline-flex items-center justify-center gap-1.5 min-h-[36px] min-w-[36px] sm:min-h-[40px] sm:min-w-[40px] px-2 sm:px-3 py-1.5 sm:py-2 rounded-full border border-theme-subtle bg-white dark:bg-gray-800 text-xs font-semibold text-theme-secondary hover:text-theme-primary hover:border-theme-primary/40 transition-colors cursor-pointer shadow-xs"
                >
                    <QrCode size={14} />
                    <span className="hidden lg:inline">{t("common.shareAndScanBtn", "Teilen & Scannen")}</span>
                </button>
                <NotificationBell />
                <StatusChip />
            </div>

            <QuickContactModal
                isOpen={isQuickModalOpen}
                onClose={() => setIsQuickModalOpen(false)}
                onNavigate={navigate}
            />
        </header>
    );
};

export default Header;
