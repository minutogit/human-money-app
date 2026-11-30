// src/components/transfer/receive/ReceivePaymentRequestCard.tsx
import { useState, useEffect, useRef } from 'react';
import { useTranslation } from 'react-i18next';
import { Globe, Send } from 'lucide-react';
import { profileService } from '../../../services/profileService';
import { contactService } from '../../../services/contactService';
import { postService } from '../../../services/postService';
import { protectCommandOptions } from '../../../services/commandPolicy';
import { useOptionalSession } from '../../../context/SessionContext';
import { buildPaymentRequestText, buildPaymentRequestUri, MAX_PAYMENT_AMOUNT_CHARS, MAX_PAYMENT_NOTE_CHARS } from '../../../utils/humocoUri';
import { normalizeGeoList } from '../../../utils/geoUtils';
import { formatGeoChipLabel } from '../../../utils/offlineGeoMap';
import { translateError } from '../../../utils/errorHelper';
import { parseStandardInfo } from '../../../hooks/useParsedStandards';
import { Input } from '../../ui/Input';
import { Button } from '../../ui/Button';
import { Advanced } from '../../ui/Advanced';
import { Disclosure } from '../../ui/Disclosure';
import { CopyButton } from '../../ui/CopyButton';
import { QrCodeDisplay } from '../../ui/QrCodeDisplay';
import type { Contact, PublicProfile, VoucherStandardInfo } from '../../../types';

interface ReceivePaymentRequestCardProps {
    ownUserId: string;
    ownProfile: PublicProfile | null;
    voucherStandards: VoucherStandardInfo[];
    onCopyError: (message: string) => void;
}

export function ReceivePaymentRequestCard({
    ownUserId,
    ownProfile,
    voucherStandards,
    onCopyError,
}: ReceivePaymentRequestCardProps) {
    const { t } = useTranslation();
    const session = useOptionalSession();
    const protectAction = session?.protectAction ?? (async <T,>(fn: (pwd: string | null) => Promise<T>) => fn(null));
    const [reqStandardId, setReqStandardId] = useState('');
    const [reqAmount, setReqAmount] = useState('');
    const [reqNote, setReqNote] = useState('');
    const [reqIsTest, setReqIsTest] = useState(false);
    const [qrSvg, setQrSvg] = useState<string | null>(null);
    const [qrError, setQrError] = useState(false);

    const ownGeo = normalizeGeoList(ownProfile?.geo);
    const hasOwnGeo = ownGeo.length > 0;
    const [includeGeo, setIncludeGeo] = useState<boolean>(hasOwnGeo);
    const userTouchedIncludeGeoRef = useRef(false);

    const [contacts, setContacts] = useState<Contact[]>([]);
    const [directRecipientDid, setDirectRecipientDid] = useState('');
    const [includeOwnWotList, setIncludeOwnWotList] = useState(false);
    const [isSendingDirect, setIsSendingDirect] = useState(false);
    const [directSendMsg, setDirectSendMsg] = useState<{ type: 'success' | 'error'; text: string } | null>(null);

    useEffect(() => {
        if (!hasOwnGeo) {
            setIncludeGeo(false);
        } else if (!userTouchedIncludeGeoRef.current) {
            setIncludeGeo(true);
        }
    }, [hasOwnGeo]);

    useEffect(() => {
        let active = true;
        if (typeof contactService?.getContacts === 'function') {
            contactService
                .getContacts()
                .then((list) => {
                    if (active) setContacts(Array.isArray(list) ? list : []);
                })
                .catch(() => {
                    if (active) setContacts([]);
                });
        }
        return () => {
            active = false;
        };
    }, []);

    const hasAutoSelectedRef = useRef(false);

    useEffect(() => {
        if (!hasAutoSelectedRef.current && !reqStandardId && voucherStandards.length > 0) {
            hasAutoSelectedRef.current = true;
            const preferred =
                voucherStandards.find((s) => !parseStandardInfo(s)?.testOnly) ?? voucherStandards[0];
            setReqStandardId(preferred.id);
        }
    }, [reqStandardId, voucherStandards]);

    const hasCurrencySelected = Boolean(reqStandardId);
    const selectedReqStandard = reqStandardId
        ? voucherStandards.find((s) => s.id === reqStandardId)
        : undefined;
    const parsedStd = selectedReqStandard ? parseStandardInfo(selectedReqStandard) : null;
    const reqStdUuid = parsedStd?.uuid || selectedReqStandard?.id;
    const reqUnit = parsedStd?.unit || selectedReqStandard?.displayName;
    const reqNameParts = [ownProfile?.firstName, ownProfile?.lastName].filter(Boolean);
    const reqName =
        reqNameParts.length > 0 ? reqNameParts.join(' ') : ownProfile?.organization || '';

    // Hard "Kein Ort" lock: when ownGeo is empty, geo is ALWAYS undefined and NEVER backfilled from coordinates or cards.
    const effectiveGeo = includeGeo && hasOwnGeo ? ownGeo : undefined;
    const selectedDirectContact = contacts.find((c) => c.did === directRecipientDid);
    const showIncludeWotOption = Boolean(selectedDirectContact && (selectedDirectContact.trustLevel ?? 0) < 1);

    const requestParams = {
        to: ownUserId,
        name: reqName || undefined,
        standardUuid: reqStdUuid,
        standardName: selectedReqStandard?.displayName,
        unit: reqUnit,
        amount: hasCurrencySelected && reqAmount.trim() ? reqAmount.trim() : undefined,
        note: reqNote.trim() || undefined,
        isTest: reqIsTest,
        geo: effectiveGeo,
    };

    const handleSendDirectPaymentRequest = async () => {
        if (!directRecipientDid || isSendingDirect) return;
        setIsSendingDirect(true);
        setDirectSendMsg(null);
        try {
            await protectAction(async (pwd) => {
                await postService.sendPaymentRequestViaPost({
                    recipientDid: directRecipientDid,
                    standardUuid: reqStdUuid || null,
                    standardName: selectedReqStandard?.displayName || null,
                    unit: reqUnit || null,
                    amount: hasCurrencySelected && reqAmount.trim() ? reqAmount.trim() : null,
                    note: reqNote.trim() || null,
                    isTest: reqIsTest ? true : null,
                    includeGeo: Boolean(effectiveGeo),
                    includeOwnWotList: showIncludeWotOption ? includeOwnWotList : false,
                    password: pwd || undefined,
                });
            }, protectCommandOptions('send_payment_request_via_post'));
            setDirectSendMsg({
                type: 'success',
                text: t('transfer.requestPayment.directSent', 'Zahlungsaufforderung direkt gesendet.'),
            });
        } catch (err) {
            setDirectSendMsg({ type: 'error', text: translateError(err, t) });
        } finally {
            setIsSendingDirect(false);
        }
    };

    const generatedPaymentUri = ownUserId ? buildPaymentRequestUri(requestParams) : '';
    const generatedPaymentRequest = buildPaymentRequestText(requestParams, t);

    useEffect(() => {
        if (!generatedPaymentUri) {
            setQrSvg(null);
            setQrError(false);
            return;
        }
        let active = true;
        profileService
            .encodeTextQrSvg(generatedPaymentUri)
            .then((svg) => {
                if (active) {
                    const valid = typeof svg === 'string' && svg.includes('<svg');
                    setQrSvg(valid ? svg : null);
                    setQrError(!valid);
                }
            })
            .catch(() => {
                if (active) {
                    setQrSvg(null);
                    setQrError(true);
                }
            });
        return () => {
            active = false;
        };
    }, [generatedPaymentUri]);

    return (
        <div className="bg-white border border-theme-subtle rounded-3xl p-6 shadow-sm space-y-5">
            <div>
                <h3 className="text-base font-black text-theme-secondary">
                    {t('transfer.myCodeTitle')}
                </h3>
            </div>

            <div className="grid grid-cols-1 md:grid-cols-12 gap-6 items-center">
                <div className="md:col-span-5 flex flex-col items-center gap-3">
                    <QrCodeDisplay
                        svg={qrSvg}
                        qrTestId="receive-qr-svg"
                        size={256}
                        ariaLabel={t('transfer.myCodeTitle')}
                    />
                    {qrError && (
                        <p
                            data-testid="payment-request-qr-fallback-notice"
                            className="text-xs text-amber-800 bg-amber-50 border border-amber-200 rounded-xl px-3 py-2 text-center"
                        >
                            {t('transfer.requestPayment.qrTooLargeHint', 'QR code unavailable for this length — shorten the note or copy the payment link below.')}
                        </p>
                    )}
                    <CopyButton
                        value={generatedPaymentRequest}
                        label={t('transfer.requestPayment.copyButton')}
                        copiedLabel={t('transfer.requestPayment.copied')}
                        variant="primary"
                        size="sm"
                        resetDelayMs={2500}
                        onCopyFailed={() => onCopyError(t('transfer.requestPayment.copyFailed'))}
                        className="w-full py-2.5 rounded-xl gap-2 font-bold text-xs shadow-sm"
                    />
                </div>

                <div className="md:col-span-7 space-y-4">
                    <div>
                        <label className="block text-xs font-bold text-theme-light uppercase tracking-widest mb-1.5">
                            {t('transfer.requestPayment.selectStandard')}
                        </label>
                        <select
                            data-testid="payment-request-standard-select"
                            value={reqStandardId}
                            onChange={(e) => {
                                const nextId = e.target.value;
                                setReqStandardId(nextId);
                                if (!nextId) {
                                    setReqAmount('');
                                }
                            }}
                            className="w-full bg-white border border-theme-subtle rounded-xl px-4 py-2.5 text-theme-secondary text-sm font-medium focus:outline-none focus:ring-2 focus:ring-theme-primary/20 shadow-sm"
                        >
                            {voucherStandards.length !== 1 && (
                                <option value="">
                                    {t('transfer.requestPayment.anyCurrency', 'Beliebige Währung / Alle akzeptieren')}
                                </option>
                            )}
                            {voucherStandards.map((std) => (
                                <option key={std.id} value={std.id}>
                                    {std.displayName}
                                </option>
                            ))}
                        </select>
                    </div>

                    <div>
                        <label className="block text-xs font-bold text-theme-light uppercase tracking-widest mb-1.5">
                            {t('transfer.requestPayment.amount')} ({t('common.optional')})
                            {hasCurrencySelected && reqUnit ? ` · ${reqUnit}` : ''}
                        </label>
                        <Input
                            data-testid="payment-request-amount-input"
                            type="number"
                            min="0"
                            step="any"
                            maxLength={MAX_PAYMENT_AMOUNT_CHARS}
                            disabled={!hasCurrencySelected}
                            value={hasCurrencySelected ? reqAmount : ''}
                            onChange={(e) => setReqAmount(e.target.value.slice(0, MAX_PAYMENT_AMOUNT_CHARS))}
                            placeholder={
                                hasCurrencySelected
                                    ? t('transfer.requestPayment.amountPlaceholder', 'z. B. 15')
                                    : t('transfer.requestPayment.selectCurrencyFirstPlaceholder', 'Erst Währung wählen')
                            }
                            className="text-sm font-medium"
                        />
                    </div>

                    <div>
                        <div className="flex items-center justify-between mb-1.5">
                            <label className="block text-xs font-bold text-theme-light uppercase tracking-widest">
                                {t('transfer.requestPayment.purpose')} ({t('common.optional')})
                            </label>
                            <span className="text-[10px] font-bold text-theme-light tabular-nums">
                                {reqNote.length}/{MAX_PAYMENT_NOTE_CHARS}
                            </span>
                        </div>
                        <Input
                            data-testid="payment-request-note-input"
                            type="text"
                            maxLength={MAX_PAYMENT_NOTE_CHARS}
                            value={reqNote}
                            onChange={(e) => setReqNote(e.target.value.slice(0, MAX_PAYMENT_NOTE_CHARS))}
                            placeholder={t('transfer.requestPayment.purposePlaceholder')}
                            className="text-sm font-medium"
                        />
                    </div>

                    {hasOwnGeo && (
                        <div className="pt-1 space-y-2">
                            <label
                                className="flex items-center gap-2.5 text-xs cursor-pointer select-none"
                                data-testid="payment-request-include-geo-label"
                            >
                                <input
                                    type="checkbox"
                                    data-testid="payment-request-include-geo-checkbox"
                                    checked={includeGeo}
                                    onChange={(e) => {
                                        userTouchedIncludeGeoRef.current = true;
                                        setIncludeGeo(e.target.checked);
                                    }}
                                    className="rounded accent-theme-primary h-4 w-4"
                                />
                                <Globe size={14} className="text-theme-primary shrink-0" />
                                <span className="font-semibold text-theme-secondary">
                                    {t('transfer.requestPayment.includeGeo', {
                                        regions: ownGeo.map((g) => formatGeoChipLabel(g, t)).join(', '),
                                        defaultValue: 'Ungefähre Region(en) mitsenden ({{regions}})',
                                    })}
                                </span>
                            </label>
                        </div>
                    )}

                    <Advanced>
                        <label className="flex items-center gap-3 cursor-pointer select-none pt-1">
                            <input
                                type="checkbox"
                                checked={reqIsTest}
                                onChange={(e) => setReqIsTest(e.target.checked)}
                                className="rounded accent-theme-primary h-4 w-4"
                            />
                            <span className="text-xs font-bold text-theme-secondary">
                                {t('transfer.requestPayment.isTest')}
                            </span>
                        </label>
                    </Advanced>

                    {contacts.length > 0 && (
                        <div className="pt-3 border-t border-theme-subtle/60" data-testid="payment-request-direct-send">
                            <Disclosure
                                defaultOpen={false}
                                toggleTestId="payment-request-direct-send-toggle"
                                title={
                                    <span className="text-xs font-bold text-theme-secondary">
                                        {t('transfer.requestPayment.directSendTitle', 'Direkt an einen Kontakt senden')}
                                    </span>
                                }
                                indicatorDot={Boolean(directRecipientDid)}
                                className="border border-theme-subtle/70 rounded-2xl overflow-hidden bg-slate-50/40"
                                buttonClassName="w-full flex items-center justify-between gap-2 px-3.5 py-2.5 text-left hover:bg-slate-50 transition-colors cursor-pointer"
                                contentClassName="p-3.5 pt-2 space-y-2.5 border-t border-theme-subtle/50 bg-white"
                            >
                            <div className="flex flex-col md:flex-row flex-wrap gap-2">
                                <select
                                    data-testid="payment-request-direct-recipient-select"
                                    value={directRecipientDid}
                                    onChange={(e) => {
                                        setDirectRecipientDid(e.target.value);
                                        setIncludeOwnWotList(false);
                                        setDirectSendMsg(null);
                                    }}
                                    className="w-full md:flex-1 min-w-0 bg-white border border-theme-subtle rounded-xl px-3 py-2 text-xs font-medium text-theme-secondary"
                                >
                                    <option value="">
                                        {t('transfer.requestPayment.selectContactPlaceholder', 'Kontakt wählen...')}
                                    </option>
                                    {contacts.map((c) => {
                                        const label =
                                            [c.profile.firstName, c.profile.lastName].filter(Boolean).join(' ') ||
                                            c.profile.organization ||
                                            c.did;
                                        return (
                                            <option key={c.did} value={c.did}>
                                                {label}
                                            </option>
                                        );
                                    })}
                                </select>
                                <Button
                                    type="button"
                                    size="sm"
                                    variant="secondary"
                                    disabled={!directRecipientDid || isSendingDirect}
                                    onClick={() => void handleSendDirectPaymentRequest()}
                                    data-testid="payment-request-direct-send-btn"
                                    className="gap-1.5 w-full md:w-auto"
                                >
                                    <Send size={13} />
                                    <span>
                                        {isSendingDirect
                                            ? t('common.sending', 'Sende...')
                                            : t('transfer.requestPayment.directSendBtn', 'Direkt anfordern')}
                                    </span>
                                </Button>
                            </div>

                            {showIncludeWotOption && (
                                <div className="space-y-1">
                                    <label
                                        className="flex items-center gap-2 text-xs text-theme-secondary cursor-pointer select-none"
                                        data-testid="payment-request-include-wot-label"
                                    >
                                        <input
                                            type="checkbox"
                                            data-testid="payment-request-include-wot-checkbox"
                                            checked={includeOwnWotList}
                                            onChange={(e) => setIncludeOwnWotList(e.target.checked)}
                                            className="rounded accent-theme-primary h-4 w-4"
                                        />
                                        <span>
                                            {t(
                                                'transfer.requestPayment.includeOwnWotList',
                                                'Meine Vertrauensliste beifügen (hilft bei unbekanntem Kontakt)',
                                            )}
                                        </span>
                                    </label>
                                    <p
                                        data-testid="payment-request-include-wot-privacy-hint"
                                        className="text-[11px] text-theme-light pl-6 leading-snug"
                                    >
                                        {t(
                                            'transfer.requestPayment.includeOwnWotListPrivacyHint',
                                            'Es wird ausschließlich deine eigene Vertrauensliste mitgeschickt — Listen von Freunden und Kontakten werden niemals weitergegeben.',
                                        )}
                                    </p>
                                </div>
                            )}

                            {directSendMsg && (
                                <p
                                    className={`text-xs font-medium ${directSendMsg.type === 'success' ? 'text-emerald-700' : 'text-rose-600'}`}
                                    data-testid="payment-request-direct-send-feedback"
                                >
                                    {directSendMsg.text}
                                </p>
                            )}
                            </Disclosure>
                        </div>
                    )}
                </div>
            </div>

            <Advanced>
                <div className="bg-slate-50 border border-theme-subtle rounded-2xl p-4 space-y-2.5">
                    <div className="flex items-center justify-between">
                        <h4 className="text-[10px] font-black uppercase tracking-widest text-theme-light">
                            {t('transfer.requestPayment.previewTitle')}
                        </h4>
                        <span className="text-[10px] font-bold text-theme-light bg-white border border-theme-subtle/50 px-2 py-0.5 rounded-full">
                            {t('transfer.requestPayment.readyToShare')}
                        </span>
                    </div>
                    <pre className="p-3 bg-white border border-theme-subtle rounded-xl text-xs font-mono text-theme-secondary whitespace-pre-wrap break-all shadow-inner">
                        {generatedPaymentRequest}
                    </pre>
                </div>
            </Advanced>
        </div>
    );
}
