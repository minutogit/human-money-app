// src/types/update.ts

export interface FrontendUpdateSettingsDto {
    autoCheckOptIn: boolean;
    lastCheckedAt: number | null;
    distChannel: string;
    canDownloadInstaller: boolean;
    syncLatestVersion: string | null;
    syncReleaseUrl: string | null;
}

export interface FrontendUpdateStatusDto {
    checked: boolean;
    currentVersion: string;
    updateAvailable: boolean;
    latestVersion: string | null;
    security: boolean;
    requiresBackupNotice: boolean;
    notesI18n: Record<string, string>;
    distChannel: string;
    canDownloadInstaller: boolean;
    hasMatchingArtifact: boolean;
    artifactFilename: string | null;
    artifactBytes: number | null;
    releaseUrl: string | null;
    syncLatestVersion: string | null;
    syncReleaseUrl: string | null;
    lastCheckedAt: number | null;
    autoCheckOptIn: boolean;
}

export interface FrontendUpdateDownloadResultDto {
    savedPath: string;
    sha256: string;
    bytes: number;
    openedInstaller: boolean;
    savedToDownloadsOnly: boolean;
    distChannel: string;
}
