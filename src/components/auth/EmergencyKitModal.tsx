// src/components/EmergencyKitModal.tsx
import React, { useState, useEffect, useRef } from 'react';
import { useTranslation } from 'react-i18next';
import { ModalShell } from '../ui/ModalShell';
import { Button } from '../ui/Button';
import { Input } from '../ui/Input';
import { AlertBanner } from '../ui/AlertBanner';
import { QrCodeDisplay, sanitizeQrSvg } from '../ui/QrCodeDisplay';
import { recoveryService } from '../../services/recoveryService';
import { ExportedMnemonicKitDto } from '../../types';
import { stringifyError, translateError } from '../../utils/errorHelper';
import { saveBytesToFile } from '../../utils/fileIo';
import { isAndroidPlatform } from '../../utils/platform';
import { logger } from '../../utils/log';
import {
    FileText,
    Printer,
    Download,
    CheckCircle2,
    KeyRound,
    ArrowRight,
    Info,
} from 'lucide-react';

interface EmergencyKitModalProps {
    isOpen: boolean;
    onClose: () => void;
    onSuccess?: () => void;
}

type ModalStep = 'unlock' | 'view_sheet' | 'confirm_word' | 'success';

function formatPassphraseWordOrdinal(wordCount: number, lang: string): string {
    const next = wordCount === 12 ? 13 : 25;
    const base = (lang || 'en').split('-')[0].toLowerCase();
    if (base === 'de') return `${next}.`;
    if (base === 'es') return `${next}.º`;
    if (base === 'fr') return `${next}e`;
    if (base === 'it') return `${next}ª`;
    return next === 13 ? '13th' : '25th';
}

export const EmergencyKitModal: React.FC<EmergencyKitModalProps> = ({
    isOpen,
    onClose,
    onSuccess,
}) => {
    const { t, i18n } = useTranslation();
    const isAndroid = isAndroidPlatform();
    const [step, setStep] = useState<ModalStep>('unlock');
    const [password, setPassword] = useState<string>('');
    const [kitData, setKitData] = useState<ExportedMnemonicKitDto | null>(null);
    const [isNotRetained, setIsNotRetained] = useState<boolean>(false);

    // Confirmation step state
    const [controlWordIndex, setControlWordIndex] = useState<number>(4); // Word #4 (1-based index)
    const [controlWordInput, setControlWordInput] = useState<string>('');

    const [isLoading, setIsLoading] = useState<boolean>(false);
    const [isSavingHtml, setIsSavingHtml] = useState<boolean>(false);
    const [errorMsg, setErrorMsg] = useState<string>('');
    const openGenRef = useRef<number>(0);

    useEffect(() => {
        openGenRef.current += 1;
        if (!isOpen) {
            setStep('unlock');
            setPassword('');
            setKitData(null);
            setIsNotRetained(false);
            setControlWordInput('');
            setErrorMsg('');
            setIsLoading(false);
            setIsSavingHtml(false);
            return;
        }

        setStep('unlock');
        setPassword('');
        setKitData(null);
        setIsNotRetained(false);
        setControlWordInput('');
        setErrorMsg('');
        setIsLoading(false);
        setIsSavingHtml(false);
    }, [isOpen]);

    const handleUnlock = async (e: React.FormEvent) => {
        e.preventDefault();
        if (!password || isLoading) return;

        setIsLoading(true);
        setErrorMsg('');

        try {
            const dto = await recoveryService.exportProfileMnemonic(password);
            if (!dto) {
                setIsNotRetained(true);
            } else {
                setKitData(dto);
                const phraseWords = dto.phrase.trim().split(/\s+/).filter(Boolean);
                const wordCount = Math.max(12, phraseWords.length);
                const rndIndex = Math.floor(Math.random() * wordCount) + 1;
                setControlWordIndex(rndIndex);
                setStep('view_sheet');
            }
        } catch (err) {
            setErrorMsg(translateError(err, t));
        } finally {
            setIsLoading(false);
        }
    };

    const handlePrint = () => {
        window.print();
    };

    const escapeHtml = (val: string): string =>
        val
            .replace(/&/g, '&amp;')
            .replace(/</g, '&lt;')
            .replace(/>/g, '&gt;')
            .replace(/"/g, '&quot;');

    const handleDownloadHtml = async () => {
        if (!kitData || isSavingHtml) return;
        const words = kitData.phrase.split(' ');
        const wordNumber = formatPassphraseWordOrdinal(words.length, i18n.language);
        const wordsHtml = words
            .map(
                (w, i) =>
                    `<div style="display:inline-block;width:30%;margin:5px;padding:8px;border:1px solid #ccc;border-radius:6px;font-family:monospace;"><b>${i + 1}.</b> ${escapeHtml(w)}</div>`
            )
            .join('');

        const syncsHtml =
            kitData.syncUrls && kitData.syncUrls.length > 0
                ? kitData.syncUrls.map((s) => `<li>${escapeHtml(s)}</li>`).join('')
                : `<li>${escapeHtml(t('backup.emergencyKitNoSyncs'))}</li>`;

        const guardiansHtml =
            kitData.guardianNames && kitData.guardianNames.length > 0
                ? kitData.guardianNames.map((g) => `<li>${escapeHtml(g)}</li>`).join('')
                : `<li>${escapeHtml(t('backup.emergencyKitNoGuardians'))}</li>`;

        const prefixHtml = kitData.userPrefix
            ? `<p><b>${escapeHtml(t('backup.emergencyKitPrefixLabel'))}</b> <code>${escapeHtml(kitData.userPrefix)}</code></p>`
            : '';

        const passphraseNote = kitData.hasBip39Passphrase
            ? `<div class="warn"><b>${escapeHtml(t('backup.emergencyKitPassphraseActiveTitle', { wordNumber }))}</b> ${escapeHtml(t('backup.emergencyKitPassphraseActiveNote', { wordNumber }))}</div>`
            : `<p style="font-size:13px;color:#444;">${escapeHtml(t('backup.emergencyKitPassphraseNoneNote', { wordNumber }))}</p>`;

        const safeQrSvg = sanitizeQrSvg(kitData.qrSvg);
        const qrHtml = safeQrSvg
            ? `<div class="section"><h3>${escapeHtml(t('backup.emergencyKitQrHeading'))}</h3><div style="width:200px;height:200px;padding:8px;border:1px solid #ccc;border-radius:8px;background:#fff;">${safeQrSvg}</div></div>`
            : '';

        const htmlLang = escapeHtml((i18n.language || 'en').split('-')[0] || 'en');
        const fullHtml = `<!DOCTYPE html>
<html lang="${htmlLang}">
<head>
<meta charset="utf-8">
<title>${escapeHtml(t('backup.emergencyKitDocTitle'))}</title>
<style>
body { font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif; margin: 40px; color: #111; line-height: 1.5; }
.alert { background: #fee2e2; border: 2px solid #ef4444; color: #991b1b; padding: 16px; border-radius: 8px; font-weight: bold; text-align: center; margin-bottom: 24px; }
.warn { background: #fef3c7; border: 1px solid #f59e0b; color: #92400e; padding: 12px; border-radius: 8px; margin-bottom: 16px; font-size: 13px; }
.section { margin-bottom: 24px; }
.words-grid { margin: 16px 0; }
.footer { font-size: 12px; color: #666; margin-top: 40px; border-top: 1px solid #eee; padding-top: 10px; word-break: break-all; }
</style>
</head>
<body>
<div class="alert">
  ${escapeHtml(t('backup.emergencyKitRedAlert'))}
</div>
<h2>${escapeHtml(t('backup.emergencyKitHtmlHeading'))}</h2>
${prefixHtml}
${passphraseNote}
<div class="section">
  <h3>${escapeHtml(t('backup.emergencyKitManualWordsTitle', { count: words.length }))}</h3>
  <div class="words-grid">${wordsHtml}</div>
</div>
${qrHtml}
<div class="section">
  <h3>${escapeHtml(t('backup.emergencyKitSyncUrls'))}</h3>
  <ul>${syncsHtml}</ul>
</div>
<div class="section">
  <h3>${escapeHtml(t('backup.emergencyKitGuardianNames'))}</h3>
  <ul>${guardiansHtml}</ul>
</div>
<div class="section">
  <h3>${escapeHtml(t('backup.emergencyKitInstructionsHeading'))}</h3>
  <ol>
    <li>${escapeHtml(t('backup.emergencyKitInstructions1').replace(/^\d+\.\s*/, ''))}</li>
    <li>${escapeHtml(t('backup.emergencyKitInstructions2').replace(/^\d+\.\s*/, ''))}</li>
    <li>${escapeHtml(t('backup.emergencyKitInstructions3').replace(/^\d+\.\s*/, ''))}</li>
  </ol>
</div>
<div class="footer">${escapeHtml(t('backup.emergencyKitFooterPrefix'))} &bull; URI: <code>${escapeHtml(kitData.kitUri)}</code> </div>
</body>
</html>`;

        const saveGen = openGenRef.current;
        setIsSavingHtml(true);
        setErrorMsg('');
        try {
            await saveBytesToFile(new TextEncoder().encode(fullHtml), {
                defaultFilename: `humoco-emergency-kit-${Date.now()}.html`,
                filters: [{ name: 'HTML', extensions: ['html'] }],
                mimeType: 'text/html;charset=utf-8',
            });
        } catch (err) {
            if (openGenRef.current !== saveGen) return;
            logger.error(`Emergency kit HTML export failed: ${stringifyError(err)}`);
            setErrorMsg(translateError(err, t));
        } finally {
            if (openGenRef.current === saveGen) {
                setIsSavingHtml(false);
            }
        }
    };

    const handleConfirmWord = async (e: React.FormEvent) => {
        e.preventDefault();
        if (!controlWordInput.trim() || isLoading) return;

        setIsLoading(true);
        setErrorMsg('');

        try {
            await recoveryService.confirmEmergencySheetSaved(
                password,
                controlWordIndex,
                controlWordInput.trim()
            );
            setPassword('');
            setKitData(null);
            setControlWordInput('');
            setStep('success');
            onSuccess?.();
        } catch (err) {
            setErrorMsg(translateError(err, t));
        } finally {
            setIsLoading(false);
        }
    };

    if (!isOpen) return null;

    const words = kitData?.phrase ? kitData.phrase.split(' ') : [];

    return (
        <ModalShell
            isOpen={isOpen}
            onClose={onClose}
            title={t('backup.emergencyKitTitle')}
        >
            <div className="space-y-6">
                {errorMsg && (
                    <AlertBanner
                        variant="error"
                        onDismiss={() => setErrorMsg('')}
                    >
                        {errorMsg}
                    </AlertBanner>
                )}

                {/* Case 0: Mnemonic was not retained */}
                {isNotRetained && (
                    <div className="space-y-4 animate-in fade-in duration-300">
                        <div className="p-4 bg-amber-500/10 border border-amber-500/20 rounded-2xl flex items-start gap-3">
                            <Info className="text-amber-500 shrink-0 mt-0.5" size={20} />
                            <p className="text-xs text-theme-secondary font-medium leading-relaxed">
                                {t('backup.emergencyKitNotRetainedHint')}
                            </p>
                        </div>
                        <div className="flex justify-end">
                            <Button type="button" variant="primary" onClick={onClose}>
                                {t('common.close')}
                            </Button>
                        </div>
                    </div>
                )}

                {/* Step 1: Unlock with Password */}
                {!isNotRetained && step === 'unlock' && (
                    <form onSubmit={handleUnlock} className="space-y-4 animate-in fade-in duration-300">
                        <p className="text-xs text-theme-light">
                            {isAndroid ? t('backup.emergencyKitDescAndroid') : t('backup.emergencyKitDesc')}
                        </p>

                        <div className="space-y-1.5">
                            <label className="text-xs font-bold text-theme-secondary uppercase tracking-wider flex items-center gap-1.5">
                                <KeyRound size={15} className="text-theme-primary" />
                                {t('profile.accessPassword')}
                            </label>
                            <Input
                                type="password"
                                showToggle
                                value={password}
                                onChange={(e) => setPassword(e.target.value)}
                                placeholder={t('auth.enterAccessPassword')}
                                className="text-xs"
                            />
                        </div>

                        <div className="flex justify-end gap-3 pt-2">
                            <Button type="button" variant="outline" onClick={onClose} disabled={isLoading}>
                                {t('common.cancel')}
                            </Button>
                            <Button
                                type="submit"
                                variant="primary"
                                disabled={!password || isLoading}
                                data-testid="unlock-emergency-kit-btn"
                                className="flex items-center gap-2"
                            >
                                <FileText size={16} />
                                {isLoading ? t('common.loading') : t('common.confirm')}
                            </Button>
                        </div>
                    </form>
                )}

                {/* Step 2: View Printable Sheet */}
                {!isNotRetained && step === 'view_sheet' && kitData && (
                    <div className="space-y-6 animate-in fade-in duration-300">
                        {/* Top action row */}
                        <div className="flex flex-wrap gap-2 justify-end">
                            {!isAndroid && (
                                <Button
                                    type="button"
                                    variant="secondary"
                                    size="sm"
                                    onClick={handlePrint}
                                    className="flex items-center gap-2 text-xs"
                                >
                                    <Printer size={15} />
                                    {t('backup.emergencyKitPrintButton')}
                                </Button>
                            )}
                            <Button
                                type="button"
                                variant="secondary"
                                size="sm"
                                onClick={handleDownloadHtml}
                                disabled={isSavingHtml}
                                className="flex items-center gap-2 text-xs"
                            >
                                <Download size={15} />
                                {t('backup.emergencyKitDownloadHtmlButton')}
                            </Button>
                        </div>

                        {/* Main sheet preview */}
                        <div
                            id="emergency-sheet-printable"
                            className="p-4 sm:p-5 bg-white text-slate-900 rounded-2xl border border-slate-200 shadow-sm space-y-5"
                        >
                            {/* Red warning alert */}
                            <div className="p-3.5 bg-rose-600 text-white rounded-xl font-black text-xs text-center tracking-wide uppercase shadow-sm">
                                {t('backup.emergencyKitRedAlert')}
                            </div>

                            {/* QR and Title */}
                            <div className="flex flex-col sm:flex-row items-center gap-4 justify-between border-b border-slate-100 pb-4">
                                <div>
                                    <h3 className="font-black text-sm uppercase tracking-wider text-slate-900">
                                        {t('backup.emergencyKitDocTitle')}
                                    </h3>
                                    <p className="text-xs text-slate-500 mt-0.5">
                                        {t('backup.emergencyKitScanQr')}
                                    </p>
                                </div>
                                {kitData.qrSvg ? (
                                    <QrCodeDisplay
                                        svg={kitData.qrSvg}
                                        value={kitData.kitUri}
                                        size={200}
                                        includeMargin={true}
                                        ariaLabel={t('backup.emergencyKitQrHeading')}
                                        className="shrink-0"
                                    />
                                ) : (
                                    <p
                                        data-testid="emergency-kit-qr-omitted"
                                        className="text-xs text-slate-600 max-w-xs bg-slate-50 border border-slate-200 rounded-xl px-3 py-2"
                                    >
                                        {t('backup.emergencyKitQrOmitted', 'QR code omitted because multiple sync URLs exceed scannable print density — all sync addresses and your recovery words are printed below.')}
                                    </p>
                                )}
                            </div>

                            {/* 12 or 24 Cleartext Words */}
                            <div className="space-y-2">
                                <span className="text-[11px] font-bold uppercase tracking-wider text-slate-600 block">
                                    {t('backup.emergencyKitManualWordsTitle', { count: words.length })}
                                </span>
                                <div className="grid grid-cols-2 sm:grid-cols-3 gap-2">
                                    {words.map((word, idx) => (
                                        <div
                                            key={idx}
                                            className="p-2 bg-slate-50 border border-slate-200 rounded-lg text-xs font-mono font-bold flex items-center justify-between"
                                        >
                                            <span className="text-slate-400 text-[10px]">#{idx + 1}</span>
                                            <span className="text-slate-900">{word}</span>
                                        </div>
                                    ))}
                                </div>
                            </div>

                            {/* Optional Subaccount Prefix & Passphrase Note */}
                            {(kitData.userPrefix || kitData.hasBip39Passphrase) && (
                                <div className="p-3 bg-amber-50/70 border border-amber-200 rounded-xl text-[11px] text-amber-950 space-y-1">
                                    {kitData.userPrefix && (
                                        <p>
                                            <span className="font-bold">
                                                {t('backup.kitSubaccountPrefixLabel')}:
                                            </span>{' '}
                                            <code className="font-mono font-bold">{kitData.userPrefix}</code>
                                        </p>
                                    )}
                                    {kitData.hasBip39Passphrase && (
                                        <p className="font-medium">
                                            {t('backup.kitPassphraseOmittedHint', {
                                                wordNumber: formatPassphraseWordOrdinal(
                                                    words.length,
                                                    i18n.language
                                                ),
                                            })}
                                        </p>
                                    )}
                                </div>
                            )}

                            {/* Sync URLs & Guardians */}
                            <div className="grid grid-cols-1 sm:grid-cols-2 gap-4 text-xs pt-2 border-t border-slate-100">
                                <div>
                                    <span className="font-bold text-slate-700 block mb-1">
                                        {t('backup.emergencyKitSyncUrls')}
                                    </span>
                                    <ul className="space-y-0.5 text-slate-600 font-mono text-[11px]">
                                        {kitData.syncUrls && kitData.syncUrls.length > 0 ? (
                                            kitData.syncUrls.map((s, i) => (
                                                <li key={i} className="break-all">
                                                    {s}
                                                </li>
                                            ))
                                        ) : (
                                            <li className="italic text-slate-400">-</li>
                                        )}
                                    </ul>
                                </div>
                                <div>
                                    <span className="font-bold text-slate-700 block mb-1">
                                        {t('backup.emergencyKitGuardianNames')}
                                    </span>
                                    <ul className="space-y-0.5 text-slate-600 text-[11px]">
                                        {kitData.guardianNames && kitData.guardianNames.length > 0 ? (
                                            kitData.guardianNames.map((g, i) => (
                                                <li key={i} className="break-words">
                                                    {g}
                                                </li>
                                            ))
                                        ) : (
                                            <li className="italic text-slate-400">-</li>
                                        )}
                                    </ul>
                                </div>
                            </div>

                            {/* Recovery Instructions (included in print view too) */}
                            <div className="pt-3 border-t border-slate-100 space-y-1.5 text-xs text-slate-700">
                                <span className="font-bold text-slate-800 block">
                                    {t('backup.emergencyKitInstructionsHeading')}
                                </span>
                                <ol className="list-decimal list-inside space-y-1 text-[11px] text-slate-600">
                                    <li>{t('backup.emergencyKitInstructions1').replace(/^\d+\.\s*/, '')}</li>
                                    <li>{t('backup.emergencyKitInstructions2').replace(/^\d+\.\s*/, '')}</li>
                                    <li>{t('backup.emergencyKitInstructions3').replace(/^\d+\.\s*/, '')}</li>
                                </ol>
                            </div>
                        </div>

                        {/* Continue to confirmation step */}
                        <div className="flex justify-between items-center pt-2">
                            <Button type="button" variant="outline" onClick={onClose}>
                                {t('common.cancel')}
                            </Button>
                            <Button
                                type="button"
                                variant="primary"
                                onClick={() => setStep('confirm_word')}
                                data-testid="proceed-confirm-sheet-btn"
                                className="flex items-center gap-2"
                            >
                                <span>{t('backup.emergencyKitConfirmationTitle')}</span>
                                <ArrowRight size={16} />
                            </Button>
                        </div>
                    </div>
                )}

                {/* Step 3: Confirm 1 Word */}
                {!isNotRetained && step === 'confirm_word' && (
                    <form onSubmit={handleConfirmWord} className="space-y-4 animate-in fade-in duration-300">
                        <div className="p-4 bg-bg-app rounded-2xl border border-theme-subtle space-y-3">
                            <label className="text-xs font-bold text-theme-secondary block">
                                {t('backup.emergencyKitConfirmationPrompt', { index: controlWordIndex })}
                            </label>
                            <Input
                                type="text"
                                value={controlWordInput}
                                onChange={(e) => setControlWordInput(e.target.value)}
                                placeholder={t('backup.kitVerifyPlaceholder', 'z. B. Beispielwort')}
                                data-testid="control-word-input"
                                className="text-xs font-mono"
                                autoFocus
                            />
                        </div>

                        <div className="flex justify-between items-center pt-2">
                            <Button
                                type="button"
                                variant="outline"
                                onClick={() => setStep('view_sheet')}
                                disabled={isLoading}
                            >
                                {t('common.back')}
                            </Button>
                            <Button
                                type="submit"
                                variant="primary"
                                disabled={!controlWordInput.trim() || isLoading}
                                data-testid="submit-confirm-word-btn"
                                className="flex items-center gap-2"
                            >
                                <CheckCircle2 size={16} />
                                {isLoading ? t('common.loading') : t('common.confirm')}
                            </Button>
                        </div>
                    </form>
                )}

                {/* Step 4: Success confirmation */}
                {!isNotRetained && step === 'success' && (
                    <div className="space-y-4 text-center py-4 animate-in fade-in duration-300">
                        <div className="w-12 h-12 rounded-full bg-emerald-500/10 text-emerald-500 mx-auto flex items-center justify-center">
                            <CheckCircle2 size={28} />
                        </div>
                        <h4 className="text-sm font-bold text-theme-secondary">
                            {t('backup.emergencyKitConfirmedSuccess')}
                        </h4>
                        <div className="flex justify-center pt-2">
                            <Button type="button" variant="primary" onClick={onClose}>
                                {t('common.done', 'Fertig')}
                            </Button>
                        </div>
                    </div>
                )}
            </div>
        </ModalShell>
    );
};
