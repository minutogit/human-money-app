// src/context/NavigationContext.tsx
import { createContext, useContext, useState, ReactNode, useEffect, useCallback, useRef } from 'react';
import { AppState, SettingsSection } from '../types';
import { getVersion } from "@tauri-apps/api/app";
import { profileService } from "../services/profileService";
import { authService } from "../services/authService";
import { logger } from "../utils/log";
import { useSession } from './SessionContext';
import { tourBridge } from '../utils/tourBridge';
import { registerBackHandler } from '../utils/mobileBackHandler';

export interface PendingDroppedFile {
    name: string;
    bytes: number[];
}

export interface NavigationContextType {
    appState: AppState;
    navigate: (newState: AppState) => void;
    navigateToSettingsSection: (section: SettingsSection) => void;
    goBack: () => void;
    isSidebarOpen: boolean;
    setSidebarOpen: (open: boolean) => void;
    appVersion: string;
    checkProfile: () => Promise<void>;
    pendingDroppedFile: PendingDroppedFile | null;
    setPendingDroppedFile: (file: PendingDroppedFile | null) => void;
}

const NavigationContext = createContext<NavigationContextType | null>(null);

export function useNavigation() {
    const context = useContext(NavigationContext);
    if (!context) throw new Error("useNavigation must be used within a NavigationProvider");
    return context;
}

export function useOptionalNavigation() {
    return useContext(NavigationContext);
}

const PRE_AUTH_VIEWS: ReadonlySet<AppState['view']> = new Set([
    'loading',
    'needs_login',
    'needs_profile',
    'needs_recovery',
    'restore_backup',
]);

export function NavigationProvider({ children }: { children: ReactNode }) {
    const [appState, setAppState] = useState<AppState>({ view: "loading" });
    const [isSidebarOpen, setSidebarOpen] = useState(false);
    const [appVersion, setAppVersion] = useState<string>("");
    const [pendingDroppedFile, setPendingDroppedFile] = useState<PendingDroppedFile | null>(null);
    const { notifyLogin } = useSession();

    // Store state in ref for checkProfile to avoid stale closures
    const notifyLoginRef = useRef(notifyLogin);
    useEffect(() => {
        notifyLoginRef.current = notifyLogin;
    }, [notifyLogin]);

    const historyRef = useRef<AppState[]>([]);
    const appStateRef = useRef<AppState>(appState);
    appStateRef.current = appState;
    const isSidebarOpenRef = useRef(isSidebarOpen);
    isSidebarOpenRef.current = isSidebarOpen;

    const navigate = useCallback((newState: AppState) => {
        const current = appStateRef.current;
        if (
            newState.view === 'logged_in' ||
            newState.view === 'needs_login' ||
            newState.view === 'loading' ||
            (PRE_AUTH_VIEWS.has(current.view) && !PRE_AUTH_VIEWS.has(newState.view))
        ) {
            historyRef.current = [];
        } else if (current.view !== 'loading' && current.view !== newState.view) {
            historyRef.current.push(current);
            if (historyRef.current.length > 20) {
                historyRef.current.shift();
            }
        }
        appStateRef.current = newState;
        setAppState(newState);
    }, []);

    const navigateToSettingsSection = useCallback((section: SettingsSection) => {
        navigate({ view: 'settings', initialSection: section });
    }, [navigate]);

    const goBack = useCallback(() => {
        const current = appStateRef.current;
        let nextState: AppState;
        if ('previousView' in current && current.previousView) {
            nextState = current.previousView;
            const last = historyRef.current[historyRef.current.length - 1];
            if (last && last.view === nextState.view) {
                historyRef.current.pop();
            }
        } else if (historyRef.current.length > 0) {
            nextState = historyRef.current.pop()!;
        } else {
            nextState = { view: "logged_in" };
        }
        appStateRef.current = nextState;
        setAppState(nextState);
    }, []);

    const checkProfile = useCallback(async () => {
        logger.debug("NavigationContext: Initializing profile check...");
        try {
            // First, check if we are already logged in (session active)
            try {
                const profile = await profileService.getProfile();
                const displayName = profile.firstName || profile.id;
                const profiles = await authService.listProfiles().catch(() => []);
                const matched = profiles.find((p) => p.userId && p.userId === profile.id);
                const resolvedName = matched?.profileName || displayName;
                logger.info("Auto-login successful.");
                if (matched?.folderName) {
                    notifyLoginRef.current(resolvedName, matched.folderName);
                } else {
                    notifyLoginRef.current(resolvedName);
                }
                if (tourBridge.getState().appState || appStateRef.current.view !== 'loading') return;
                historyRef.current = [];
                const nextState: AppState = { view: "logged_in" };
                appStateRef.current = nextState;
                setAppState(nextState);
                return;
            } catch {
                logger.debug("No active session found, checking available profiles.");
            }

            await authService.listProfiles();
            if (tourBridge.getState().appState || appStateRef.current.view !== 'loading') return;
            historyRef.current = [];
            const nextState: AppState = { view: "needs_login" };
            appStateRef.current = nextState;
            setAppState(nextState);
        } catch (e) {
            logger.error('Failed to check if profile exists', e);
            if (tourBridge.getState().appState || appStateRef.current.view !== 'loading') return;
            historyRef.current = [];
            const nextState: AppState = { view: "needs_login" };
            appStateRef.current = nextState;
            setAppState(nextState);
        }
    }, []);

    useEffect(() => {
        getVersion().then(setAppVersion);
        checkProfile();
    }, [checkProfile]);

    useEffect(() => {
        return registerBackHandler(() => {
            if (isSidebarOpenRef.current) {
                setSidebarOpen(false);
                return true;
            }
            const current = appStateRef.current;
            const hasExplicitBack =
                ('previousView' in current && Boolean(current.previousView)) ||
                historyRef.current.length > 0 ||
                (current.view !== 'logged_in' && !PRE_AUTH_VIEWS.has(current.view));
            if (hasExplicitBack) {
                goBack();
                return true;
            }
            return false;
        });
    }, [goBack]);

    useEffect(() => {
        const initial = tourBridge.getState();
        if (initial.appState) {
            historyRef.current = [];
            appStateRef.current = initial.appState;
            setAppState(initial.appState);
        }
        return tourBridge.subscribe((partial) => {
            if (partial.appState) {
                historyRef.current = [];
                appStateRef.current = partial.appState;
                setAppState(partial.appState);
            }
        });
    }, []);

    return (
        <NavigationContext.Provider value={{ 
            appState, 
            navigate, 
            navigateToSettingsSection,
            goBack, 
            isSidebarOpen, 
            setSidebarOpen, 
            appVersion,
            checkProfile,
            pendingDroppedFile,
            setPendingDroppedFile
        }}>
            {children}
        </NavigationContext.Provider>
    );
}
