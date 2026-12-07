// src/components/messages/MessagesView.tsx
import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Info, MessageSquare, RefreshCw, X } from "lucide-react";
import {
    Contact,
    FrontendMarketSnapshot,
    FrontendMessageThread,
    FrontendMyMarketProfile,
    FrontendPostInboxSummary,
} from "../../types";
import { useNavigation } from "../../context/NavigationContext";
import { useOptionalSession, type ProtectActionOptions } from "../../context/SessionContext";
import { protectCommandOptions } from "../../services/commandPolicy";
import { contactService } from "../../services/contactService";
import { marketService } from "../../services/marketService";
import { postService } from "../../services/postService";
import { APP_EVENTS } from "../../utils/appEvents";
import { translateError } from "../../utils/errorHelper";
import { logger } from "../../utils/log";
import { isExactSameUserId } from "../../utils/userIdHelper";
import { buildPaymentRequestUri } from "../../utils/humocoUri";
import ContactDialog from "../contacts/ContactDialog";
import { Button } from "../ui/Button";
import { PageLayout } from "../ui/PageLayout";
import { PageEmptyState, PageLoadingState } from "../ui/PageState";
import { MessageThreadCard } from "./MessageThreadCard";

export type MessagesCategoryFilter = "all" | "marketplace" | "contacts";

export interface MessagesViewProps {
    initialThreadId?: string;
    initialFilterAdId?: string;
    onBack?: () => void;
}

export const MessagesView: React.FC<MessagesViewProps> = ({
    initialThreadId,
    initialFilterAdId,
    onBack,
}) => {
    const { t } = useTranslation();
    const { navigate, goBack } = useNavigation();
    const session = useOptionalSession();
    const protectAction = useCallback(
        <T,>(
            fn: (pwd: string | null) => Promise<T>,
            options?: ProtectActionOptions,
        ): Promise<T | void> =>
            session?.protectAction ? session.protectAction(fn, options) : fn(null),
        [session],
    );

    const [inbox, setInbox] = useState<FrontendPostInboxSummary | null>(null);
    const [contacts, setContacts] = useState<Contact[]>([]);
    const [myProfile, setMyProfile] = useState<FrontendMyMarketProfile | null>(null);
    const [marketSnapshot, setMarketSnapshot] = useState<FrontendMarketSnapshot | null>(null);
    const [isLoading, setIsLoading] = useState(true);
    const [isSyncing, setIsSyncing] = useState(false);
    const [error, setError] = useState<string | null>(null);
    const [categoryFilter, setCategoryFilter] = useState<MessagesCategoryFilter>("all");
    const [adIdFilter, setAdIdFilter] = useState<string | null>(initialFilterAdId || null);
    const [expandedThreadIds, setExpandedThreadIds] = useState<Set<string>>(() =>
        initialThreadId ? new Set([initialThreadId]) : new Set()
    );
    const didInitDefaultExpandRef = useRef(Boolean(initialThreadId));
    const [addContactTarget, setAddContactTarget] = useState<{
        did: string;
        suggestedName?: string | null;
        pictureUrl?: string | null;
        replySyncs?: FrontendMessageThread["replySyncs"];
    } | null>(null);

    const mountedRef = useRef(true);
    const loadSeqRef = useRef(0);
    const initialThreadIdRef = useRef(initialThreadId);
    initialThreadIdRef.current = initialThreadId;

    useEffect(() => {
        mountedRef.current = true;
        return () => {
            mountedRef.current = false;
        };
    }, []);

    useEffect(() => {
        setAdIdFilter(initialFilterAdId || null);
    }, [initialFilterAdId]);

    const loadData = useCallback(async (isInitial = false) => {
        const seq = ++loadSeqRef.current;
        if (isInitial) setIsLoading(true);
        try {
            const [inboxRes, contactsRes, myProfRes, marketRes] = await Promise.allSettled([
                postService.getPostInboxSummary(),
                contactService.getContacts(),
                marketService.getMyMarketProfile(),
                marketService.getMarketView(),
            ]);
            if (!mountedRef.current || seq !== loadSeqRef.current) return;

            if (inboxRes.status === "fulfilled") {
                const nextInbox = inboxRes.value;
                setInbox(nextInbox);
                if (
                    !initialThreadIdRef.current &&
                    !didInitDefaultExpandRef.current &&
                    nextInbox.messageThreads.length > 0
                ) {
                    didInitDefaultExpandRef.current = true;
                    const firstUnread = nextInbox.messageThreads.find((tItem) => tItem.unread);
                    if (firstUnread) {
                        setExpandedThreadIds(new Set([firstUnread.threadId]));
                    }
                }
                setError(null);
            } else {
                setError(translateError(inboxRes.reason, t));
            }
            if (contactsRes.status === "fulfilled") {
                setContacts(contactsRes.value || []);
            }
            if (myProfRes.status === "fulfilled") {
                setMyProfile(myProfRes.value);
            }
            if (marketRes.status === "fulfilled") {
                setMarketSnapshot(marketRes.value);
            }
        } catch (err) {
            if (!mountedRef.current || seq !== loadSeqRef.current) return;
            logger.debug("Failed to load messages inbox: " + String(err));
        } finally {
            if (mountedRef.current && seq === loadSeqRef.current) {
                setIsLoading(false);
            }
        }
    }, [t]);

    useEffect(() => {
        void loadData(true);
        const onUpdated = () => {
            void loadData(false);
        };
        window.addEventListener(APP_EVENTS.POST_INBOX_UPDATED, onUpdated);
        return () => {
            window.removeEventListener(APP_EVENTS.POST_INBOX_UPDATED, onUpdated);
        };
    }, [loadData]);

    const allThreads = useMemo(() => inbox?.messageThreads || [], [inbox]);
    const hasMarketplaceThreads = useMemo(
        () => allThreads.some((tItem) => tItem.context.kind === "ad" || tItem.context.kind === "skill"),
        [allThreads]
    );
    const hasContactThreads = useMemo(
        () => allThreads.some((tItem) => tItem.context.kind === "direct"),
        [allThreads]
    );
    const showCategoryFilters = hasMarketplaceThreads && hasContactThreads;

    const filteredThreads = useMemo(() => {
        return allThreads.filter((thread) => {
            if (adIdFilter) {
                return thread.context.kind === "ad" && thread.context.adId === adIdFilter;
            }
            if (categoryFilter === "marketplace") {
                return thread.context.kind === "ad" || thread.context.kind === "skill";
            }
            if (categoryFilter === "contacts") {
                return thread.context.kind === "direct";
            }
            return true;
        });
    }, [allThreads, adIdFilter, categoryFilter]);

    const resolveAdMetadata = useCallback(
        (adId: string): { isOwnAd: boolean; adStatus: "active" | "ended" | null } => {
            const ownAd = myProfile?.ads?.find((a) => a.id === adId);
            if (ownAd) {
                return {
                    isOwnAd: true,
                    adStatus: ownAd.published && ownAd.status === "active" ? "active" : "ended",
                };
            }
            const knownBoard = marketSnapshot?.board?.find((b) => b.ad.id === adId);
            if (knownBoard) {
                const nowSecs = Math.floor(Date.now() / 1000);
                return {
                    isOwnAd: false,
                    adStatus: knownBoard.ad.expiresAt > nowSecs ? "active" : "ended",
                };
            }
            return { isOwnAd: false, adStatus: null };
        },
        [myProfile, marketSnapshot]
    );

    const hasKnownCardForDid = useCallback(
        (did: string) =>
            Boolean(marketSnapshot?.people?.some((p) => isExactSameUserId(p.did, did))),
        [marketSnapshot]
    );

    const handleSyncNow = async () => {
        if (isSyncing) return;
        setIsSyncing(true);
        try {
            await postService.syncPostChannels();
            await loadData(false);
        } catch (err) {
            setError(translateError(err, t));
        } finally {
            setIsSyncing(false);
        }
    };

    const scrolledThreadRef = useRef<string | null>(null);
    useEffect(() => {
        if (initialThreadId) {
            setExpandedThreadIds((prev) => {
                if (prev.has(initialThreadId)) return prev;
                const next = new Set(prev);
                next.add(initialThreadId);
                return next;
            });
            didInitDefaultExpandRef.current = true;
        }
    }, [initialThreadId]);

    const handleToggleThreadExpand = useCallback((threadId: string) => {
        setExpandedThreadIds((prev) => {
            const next = new Set(prev);
            if (next.has(threadId)) {
                next.delete(threadId);
            } else {
                next.add(threadId);
            }
            return next;
        });
    }, []);

    useEffect(() => {
        if (!initialThreadId || isLoading || scrolledThreadRef.current === initialThreadId) {
            return;
        }
        const el = document.querySelector(`[data-testid="message-thread-${initialThreadId}"]`);
        if (el) {
            scrolledThreadRef.current = initialThreadId;
            if (typeof el.scrollIntoView === "function") {
                el.scrollIntoView({ behavior: "smooth", block: "center" });
            }
        }
    }, [initialThreadId, isLoading, allThreads]);

    const handleSendReply = async (threadId: string, text: string) => {
        await protectAction(
            async (pwd) => {
                await postService.sendThreadReplyViaPost(threadId, text, pwd || undefined);
            },
            protectCommandOptions("send_thread_reply_via_post")
        );
        await loadData(false);
    };

    const handleMarkRead = useCallback(async (threadId: string) => {
        const target = allThreads.find((tItem) => tItem.threadId === threadId);
        if (!target || !target.unread) return;
        try {
            await protectAction(
                async (pwd) => {
                    await postService.markMessageThreadRead(threadId, pwd || undefined);
                },
                protectCommandOptions("mark_message_thread_read")
            );
            await loadData(false);
        } catch {
            // Non-critical background read status update
        }
    }, [allThreads, protectAction, loadData]);

    const autoMarkReadAttemptedRef = useRef<Map<string, number>>(new Map());
    useEffect(() => {
        if (isLoading || session?.hasCachedSession !== true) return;
        for (const thread of filteredThreads) {
            if (!thread.unread) {
                autoMarkReadAttemptedRef.current.delete(thread.threadId);
                continue;
            }
            if (!expandedThreadIds.has(thread.threadId)) continue;
            if (autoMarkReadAttemptedRef.current.get(thread.threadId) === thread.updatedAt) {
                continue;
            }
            autoMarkReadAttemptedRef.current.set(thread.threadId, thread.updatedAt);
            void handleMarkRead(thread.threadId);
        }
    }, [isLoading, session?.hasCachedSession, filteredThreads, expandedThreadIds, handleMarkRead]);

    const handleDismiss = async (threadId: string) => {
        await protectAction(
            async (pwd) => {
                await postService.dismissMessageThread(threadId, pwd || undefined);
            },
            protectCommandOptions("dismiss_message_thread")
        );
        await loadData(false);
    };

    const handleOpenContext = (thread: FrontendMessageThread) => {
        if (thread.context.kind === "ad") {
            const { isOwnAd } = resolveAdMetadata(thread.context.adId);
            if (isOwnAd) {
                navigate({ view: "marketplace", initialTab: "mine" });
                return;
            }
            navigate({
                view: "marketplace",
                selectedDid: thread.counterpartyDid,
            });
            return;
        }
        if (thread.context.kind === "skill") {
            navigate({
                view: "marketplace",
                selectedDid: thread.counterpartyDid,
            });
            return;
        }
        const searchHint =
            thread.counterpartyName?.trim() || thread.counterpartyDid;
        navigate({
            view: "address_book",
            initialSearchQuery: searchHint,
        });
    };

    const adFilterTitle = useMemo(() => {
        if (!adIdFilter) return null;
        const fromThread = allThreads.find(
            (tItem) => tItem.context.kind === "ad" && tItem.context.adId === adIdFilter
        );
        if (fromThread?.context.kind === "ad") {
            return fromThread.context.adTitle;
        }
        return myProfile?.ads?.find((a) => a.id === adIdFilter)?.title || null;
    }, [adIdFilter, allThreads, myProfile]);

    if (isLoading) {
        return (
            <PageLayout
                title={t("messages.title", "Nachrichten")}
                onBack={onBack || goBack}
            >
                <PageLoadingState message={t("common.loading", "Laden...")} />
            </PageLayout>
        );
    }

    return (
        <PageLayout
            title={t("messages.title", "Nachrichten")}
            onBack={onBack || goBack}
            actions={
                <Button
                    size="sm"
                    variant="outline"
                    onClick={handleSyncNow}
                    disabled={isSyncing}
                    data-testid="messages-sync-btn"
                    className="gap-1.5"
                >
                    <RefreshCw size={14} className={isSyncing ? "animate-spin" : ""} />
                    <span>{t("common.refreshBtn", "Aktualisieren")}</span>
                </Button>
            }
        >
            <div className="space-y-4">
                {/* Quiet 1-line async info banner */}
                <div
                    data-testid="messages-async-banner"
                    className="px-3.5 py-2 rounded-xl bg-bg-app border border-theme-subtle text-xs text-theme-light flex items-center gap-2"
                >
                    <Info size={14} className="text-theme-primary shrink-0" />
                    <span>
                        {t(
                            "messages.asyncBanner",
                            "Asynchrone Kurznachrichten über Sync-Dienste — Zustellung beim nächsten Abgleich, kein Echtzeit-Chat."
                        )}
                    </span>
                </div>

                {error && (
                    <div className="p-3 rounded-xl bg-rose-50 border border-rose-200 text-xs text-rose-700 font-medium">
                        {error}
                    </div>
                )}

                {/* Context filter bar */}
                {(showCategoryFilters || adIdFilter) && (
                    <div className="flex items-center justify-between gap-2 flex-wrap">
                        {showCategoryFilters && !adIdFilter && (
                            <div
                                className="inline-flex rounded-xl bg-bg-app p-1 border border-theme-subtle gap-1"
                                data-testid="messages-category-filter"
                            >
                                {(
                                    [
                                        { id: "all", label: t("messages.filterAll", "Alle") },
                                        {
                                            id: "marketplace",
                                            label: t("messages.filterMarketplace", "Marktplatz"),
                                        },
                                        {
                                            id: "contacts",
                                            label: t("messages.filterContacts", "Kontakte"),
                                        },
                                    ] as const
                                ).map((opt) => (
                                    <button
                                        key={opt.id}
                                        type="button"
                                        data-testid={`messages-filter-${opt.id}`}
                                        onClick={() => setCategoryFilter(opt.id)}
                                        className={`px-3 py-1 rounded-lg text-xs font-bold transition-colors cursor-pointer ${
                                            categoryFilter === opt.id
                                                ? "bg-white text-theme-secondary shadow-2xs"
                                                : "text-theme-light hover:text-theme-secondary"
                                        }`}
                                    >
                                        {opt.label}
                                    </button>
                                ))}
                            </div>
                        )}

                        {adIdFilter && (
                            <div
                                data-testid="messages-ad-filter-chip"
                                className="inline-flex items-center gap-2 px-3 py-1 rounded-full bg-theme-primary/10 text-theme-primary text-xs font-bold"
                            >
                                <span>
                                    {adFilterTitle
                                        ? t("messages.filteredByAd", "Inserat: {{title}}", {
                                              title: adFilterTitle,
                                          })
                                        : t("messages.filteredByAdFallback", "Nach Inserat gefiltert")}
                                </span>
                                <button
                                    type="button"
                                    aria-label={t("messages.clearAdFilter", "Filter aufheben")}
                                    onClick={() => setAdIdFilter(null)}
                                    className="p-0.5 rounded-full hover:bg-theme-primary/20 cursor-pointer"
                                >
                                    <X size={12} />
                                </button>
                            </div>
                        )}
                    </div>
                )}

                {inbox?.pendingPaymentRequests && inbox.pendingPaymentRequests.length > 0 && (
                    <div className="space-y-2.5" data-testid="pending-payment-requests-section">
                        <h3 className="text-xs font-black uppercase tracking-wider text-theme-secondary">
                            {t("messages.paymentRequestsTitle", "Zahlungsaufforderungen")}
                        </h3>
                        {inbox.pendingPaymentRequests.map((req) => {
                            const matchedContact = contacts.find((c) =>
                                isExactSameUserId(c.did, req.senderDid)
                            );
                            const senderLabel =
                                req.senderName ||
                                (matchedContact
                                    ? [matchedContact.profile.firstName, matchedContact.profile.lastName]
                                          .filter(Boolean)
                                          .join(" ") || matchedContact.profile.organization
                                    : null) ||
                                req.senderDid;
                            const amountLabel = [req.amount, req.unit || req.standardName].filter(Boolean).join(" ");
                            return (
                                <div
                                    key={req.msgId}
                                    data-testid={`pending-payment-request-${req.msgId}`}
                                    className="p-3.5 rounded-2xl bg-theme-primary/5 border border-theme-primary/20 flex flex-col sm:flex-row sm:items-center justify-between gap-3"
                                >
                                    <div className="min-w-0 space-y-1">
                                        <div className="flex flex-wrap items-center gap-2">
                                            <span className="text-sm font-bold text-theme-secondary truncate">
                                                {senderLabel}
                                            </span>
                                            {amountLabel && (
                                                <span className="px-2 py-0.5 rounded-full bg-theme-primary text-white text-[11px] font-bold">
                                                    {amountLabel}
                                                </span>
                                            )}
                                            {req.geo && req.geo.length > 0 && (
                                                <span className="px-2 py-0.5 rounded-full bg-emerald-50 text-emerald-800 border border-emerald-200 text-[10px] font-semibold">
                                                    {t("messages.paymentRequestWithGeo", "Mit Regionshinweis")}
                                                </span>
                                            )}
                                            {req.ephemeralWotList && (
                                                <span className="px-2 py-0.5 rounded-full bg-indigo-50 text-indigo-800 border border-indigo-200 text-[10px] font-semibold">
                                                    {t("messages.paymentRequestWithWot", "Mit Vertrauensnachweis")}
                                                </span>
                                            )}
                                        </div>
                                        {req.note && (
                                            <p className="text-xs text-theme-light truncate">{req.note}</p>
                                        )}
                                    </div>
                                    <div className="flex items-center gap-2 shrink-0">
                                        <Button
                                            size="sm"
                                            variant="primary"
                                            data-testid={`pay-request-${req.msgId}`}
                                            onClick={() => {
                                                const uri = buildPaymentRequestUri({
                                                    to: req.senderDid,
                                                    name: req.senderName ?? undefined,
                                                    standardUuid: req.standardUuid ?? undefined,
                                                    standardName: req.standardName ?? undefined,
                                                    unit: req.unit ?? undefined,
                                                    amount: req.amount ?? undefined,
                                                    note: req.note ?? undefined,
                                                    isTest: req.isTest ?? undefined,
                                                    geo: req.geo,
                                                });
                                                navigate({
                                                    view: "send_vouchers",
                                                    initialRecipientId: req.senderDid,
                                                    initialNote: req.note ?? undefined,
                                                    initialPaymentUri: uri,
                                                    initialRecipientGeo: req.geo,
                                                    initialEphemeralWotList: req.ephemeralWotList ?? undefined,
                                                });
                                            }}
                                        >
                                            {t("messages.payNowBtn", "Jetzt zahlen")}
                                        </Button>
                                        <Button
                                            size="sm"
                                            variant="outline"
                                            data-testid={`dismiss-request-${req.msgId}`}
                                            onClick={() => {
                                                void protectAction(
                                                    async (pwd) => {
                                                        await postService.dismissPendingPostItem(
                                                            "payment_request",
                                                            req.msgId,
                                                            pwd || undefined
                                                        );
                                                    },
                                                    protectCommandOptions("dismiss_pending_post_item")
                                                ).then(() => loadData(false));
                                            }}
                                        >
                                            {t("common.dismiss", "Verwerfen")}
                                        </Button>
                                    </div>
                                </div>
                            );
                        })}
                    </div>
                )}

                {filteredThreads.length === 0 ? (
                    <PageEmptyState
                        icon={<MessageSquare size={28} />}
                        title={t("messages.emptyTitle", "Noch keine Nachrichten")}
                        description={t(
                            "messages.emptyDesc",
                            "Du kannst anderen über ihre Inserate, ihre Visitenkarte oder direkt unter „Kontakte & Vertrauen“ schreiben."
                        )}
                    />
                ) : (
                    <div className="space-y-3" data-testid="messages-thread-list">
                        {filteredThreads.map((thread) => {
                            const adMeta =
                                thread.context.kind === "ad"
                                    ? resolveAdMetadata(thread.context.adId)
                                    : { isOwnAd: false, adStatus: null };
                            return (
                                <MessageThreadCard
                                    key={thread.threadId}
                                    thread={thread}
                                    contacts={contacts}
                                    isOwnAd={adMeta.isOwnAd}
                                    adStatus={adMeta.adStatus}
                                    highlighted={initialThreadId === thread.threadId}
                                    expanded={expandedThreadIds.has(thread.threadId)}
                                    onToggleExpand={() => handleToggleThreadExpand(thread.threadId)}
                                    onSendReply={handleSendReply}
                                    onMarkRead={handleMarkRead}
                                    onPay={(did) =>
                                        navigate({
                                            view: "send_vouchers",
                                            initialRecipientId: did,
                                        })
                                    }
                                    onDismiss={() => handleDismiss(thread.threadId)}
                                    onOpenContext={handleOpenContext}
                                    onAddContact={(did, suggestedName) =>
                                        setAddContactTarget({
                                            did,
                                            suggestedName,
                                            pictureUrl: thread.counterpartyPictureUrl,
                                            replySyncs: thread.replySyncs,
                                        })
                                    }
                                    onViewCard={
                                        hasKnownCardForDid(thread.counterpartyDid)
                                            ? (did) =>
                                                  navigate({
                                                      view: "marketplace",
                                                      selectedDid: did,
                                                  })
                                            : undefined
                                    }
                                />
                            );
                        })}
                    </div>
                )}
            </div>

            {addContactTarget && (() => {
                const trimmedName = addContactTarget.suggestedName?.trim() || "";
                const parts = trimmedName ? trimmedName.split(/\s+/) : [];
                const nameProfile =
                    parts.length > 1
                        ? {
                              firstName: parts.slice(0, -1).join(" "),
                              lastName: parts[parts.length - 1],
                          }
                        : parts.length === 1 && parts[0]
                        ? { firstName: parts[0] }
                        : {};
                const initialProfile =
                    trimmedName || addContactTarget.pictureUrl
                        ? {
                              ...nameProfile,
                              ...(addContactTarget.pictureUrl
                                  ? { pictureUrl: addContactTarget.pictureUrl }
                                  : {}),
                          }
                        : undefined;
                return (
                    <ContactDialog
                        isOpen={!!addContactTarget}
                        onClose={() => setAddContactTarget(null)}
                        onSave={async (contact) => {
                            await protectAction(
                                async (pwd) => {
                                    await contactService.saveContact(contact, pwd || undefined);
                                },
                                protectCommandOptions("save_contact")
                            );
                            setAddContactTarget(null);
                            await loadData(false);
                        }}
                        initialDid={addContactTarget.did}
                        initialProfile={initialProfile}
                        initialSyncs={addContactTarget.replySyncs}
                    />
                );
            })()}
        </PageLayout>
    );
};

export default MessagesView;
