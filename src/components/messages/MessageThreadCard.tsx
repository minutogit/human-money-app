// src/components/messages/MessageThreadCard.tsx
import React, { useState } from "react";
import { useTranslation } from "react-i18next";
import {
    AlertCircle,
    ArrowUpRight,
    ChevronDown,
    ChevronUp,
    CreditCard,
    MessageSquare,
    Send,
    Tag,
    Trash2,
    Wrench,
} from "lucide-react";
import { Contact, FrontendMessageThread } from "../../types";
import { translateError } from "../../utils/errorHelper";
import { Button } from "../ui/Button";
import { ContactBadge } from "../ui/ContactBadge";
import { BubblePosition, groupThreadMessages } from "./messageGrouping";

export const MAX_THREAD_MESSAGE_CHARS = 500;
export const MAX_MESSAGES_PER_THREAD = 200;

export interface MessageThreadCardProps {
    thread: FrontendMessageThread;
    contacts?: Contact[];
    adStatus?: "active" | "ended" | null;
    isOwnAd?: boolean;
    highlighted?: boolean;
    expanded?: boolean;
    onToggleExpand?: () => void;
    onSendReply?: (threadId: string, text: string) => Promise<void>;
    onMarkRead?: (threadId: string) => Promise<void> | void;
    onPay?: (counterpartyDid: string) => void;
    onDismiss?: () => Promise<void>;
    onOpenContext?: (thread: FrontendMessageThread) => void;
    onAddContact?: (did: string, suggestedName?: string | null) => void;
    onViewCard?: (did: string) => void;
}

function bubbleRadiusClass(isMe: boolean, position: BubblePosition): string {
    if (position === "single") {
        return isMe ? "rounded-2xl rounded-tr-sm" : "rounded-2xl rounded-tl-sm";
    }
    if (isMe) {
        if (position === "first") return "rounded-2xl rounded-br-sm rounded-tr-sm";
        if (position === "middle") return "rounded-2xl rounded-tr-sm rounded-br-sm";
        return "rounded-2xl rounded-tr-sm";
    }
    if (position === "first") return "rounded-2xl rounded-bl-sm rounded-tl-sm";
    if (position === "middle") return "rounded-2xl rounded-tl-sm rounded-bl-sm";
    return "rounded-2xl rounded-tl-sm";
}

export const MessageThreadCard: React.FC<MessageThreadCardProps> = ({
    thread,
    contacts = [],
    adStatus = null,
    isOwnAd = false,
    highlighted = false,
    expanded = true,
    onToggleExpand,
    onSendReply,
    onMarkRead,
    onPay,
    onDismiss,
    onOpenContext,
    onAddContact,
    onViewCard,
}) => {
    const { t } = useTranslation();
    const [draftText, setDraftText] = useState("");
    const [isSubmitting, setIsSubmitting] = useState(false);
    const [isDismissing, setIsDismissing] = useState(false);
    const [sendError, setSendError] = useState<string | null>(null);

    const hasReplyChannel = thread.replySyncs.length > 0 || thread.isContact;
    const isThreadFull = thread.messages.length >= MAX_MESSAGES_PER_THREAD;
    const trimmedDraft = draftText.trim();
    const groupedMessages = groupThreadMessages(thread.messages);
    const lastMessage = thread.messages[thread.messages.length - 1] ?? null;

    const markReadIfNeeded = () => {
        if (thread.unread && onMarkRead) {
            void onMarkRead(thread.threadId);
        }
    };

    const handleSend = async () => {
        if (
            !onSendReply ||
            isSubmitting ||
            !hasReplyChannel ||
            isThreadFull ||
            !trimmedDraft ||
            trimmedDraft.length > MAX_THREAD_MESSAGE_CHARS
        ) {
            return;
        }
        setIsSubmitting(true);
        setSendError(null);
        try {
            await onSendReply(thread.threadId, trimmedDraft);
            setDraftText("");
            markReadIfNeeded();
        } catch (err) {
            setSendError(translateError(err, t));
        } finally {
            setIsSubmitting(false);
        }
    };

    const renderContextBadge = () => {
        const ctx = thread.context;
        if (ctx.kind === "ad") {
            return (
                <button
                    type="button"
                    data-testid={`message-context-link-${thread.threadId}`}
                    onClick={(e) => {
                        e.stopPropagation();
                        markReadIfNeeded();
                        onOpenContext?.(thread);
                    }}
                    className="inline-flex items-center gap-1.5 text-[11px] font-bold text-theme-primary px-2.5 py-1 rounded-full bg-theme-primary/10 hover:bg-theme-primary/20 transition-colors cursor-pointer max-w-full"
                >
                    <Tag size={12} className="shrink-0" />
                    <span className="truncate">
                        {isOwnAd
                            ? t("messages.contextOwnAd", "Dein Inserat: „{{title}}“", {
                                  title: ctx.adTitle,
                              })
                            : t("messages.contextAdLabel", "Inserat: „{{title}}“", {
                                  title: ctx.adTitle,
                              })}
                    </span>
                    {adStatus === "active" && (
                        <span className="px-1.5 py-0 rounded-full text-[9px] font-bold bg-emerald-100 text-emerald-800 shrink-0">
                            {t("messages.adStatusActive", "Aktiv")}
                        </span>
                    )}
                    {adStatus === "ended" && (
                        <span className="px-1.5 py-0 rounded-full text-[9px] font-bold bg-slate-200 text-slate-700 shrink-0">
                            {t("messages.adStatusEnded", "Beendet")}
                        </span>
                    )}
                    <ArrowUpRight size={11} className="shrink-0 opacity-70" />
                </button>
            );
        }
        if (ctx.kind === "skill") {
            return (
                <button
                    type="button"
                    data-testid={`message-context-link-${thread.threadId}`}
                    onClick={(e) => {
                        e.stopPropagation();
                        markReadIfNeeded();
                        onOpenContext?.(thread);
                    }}
                    className="inline-flex items-center gap-1.5 text-[11px] font-bold text-indigo-700 px-2.5 py-1 rounded-full bg-indigo-50 hover:bg-indigo-100 border border-indigo-200/70 transition-colors cursor-pointer max-w-full"
                >
                    <Wrench size={12} className="shrink-0" />
                    <span className="truncate">
                        {t("messages.contextSkillLabel", "Fähigkeit: „{{title}}“", {
                            title: ctx.skillTitle,
                        })}
                    </span>
                    <ArrowUpRight size={11} className="shrink-0 opacity-70" />
                </button>
            );
        }
        return (
            <button
                type="button"
                data-testid={`message-context-link-${thread.threadId}`}
                onClick={(e) => {
                    e.stopPropagation();
                    markReadIfNeeded();
                    onOpenContext?.(thread);
                }}
                className="inline-flex items-center gap-1.5 text-[11px] font-bold text-slate-700 px-2.5 py-1 rounded-full bg-slate-100 hover:bg-slate-200/80 transition-colors cursor-pointer"
            >
                <MessageSquare size={12} className="shrink-0" />
                <span>{t("messages.contextDirectLabel", "Direktnachricht")}</span>
            </button>
        );
    };

    return (
        <div
            data-testid={`message-thread-${thread.threadId}`}
            onClick={() => {
                markReadIfNeeded();
                if (!expanded && onToggleExpand) {
                    onToggleExpand();
                }
            }}
            className={`p-4 rounded-2xl bg-white border space-y-3 shadow-xs transition-colors ${
                !expanded && onToggleExpand ? "cursor-pointer hover:border-theme-primary/40" : ""
            } ${
                highlighted
                    ? "border-theme-primary ring-2 ring-theme-primary/25"
                    : thread.unread
                    ? "border-theme-primary/50 ring-1 ring-theme-primary/15"
                    : "border-theme-subtle"
            }`}
        >
            {/* Header row: context pill + unread badge + date + pay & dismiss actions */}
            <div className="flex items-start justify-between gap-2 flex-wrap">
                <div className="flex items-center gap-1.5 flex-wrap min-w-0">
                    {thread.unread && (
                        <span
                            className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[10px] font-black bg-theme-primary text-white shrink-0"
                            data-testid={`message-unread-${thread.threadId}`}
                        >
                            {t("common.newBadge", "Neu")}
                        </span>
                    )}
                    {renderContextBadge()}
                </div>

                <div className="flex items-center gap-2 shrink-0">
                    {onPay && (
                        <Button
                            size="xs"
                            variant="outline"
                            onClick={(e) => {
                                e.stopPropagation();
                                markReadIfNeeded();
                                onPay(thread.counterpartyDid);
                            }}
                            data-testid={`message-pay-btn-${thread.threadId}`}
                            className="flex items-center gap-1"
                        >
                            <CreditCard size={12} />
                            <span>{t("messages.payBtn", "Bezahlen")}</span>
                        </Button>
                    )}
                    <span className="text-[10px] text-theme-light">
                        {new Date(thread.updatedAt * 1000).toLocaleString()}
                    </span>
                    {onDismiss && (
                        <button
                            type="button"
                            disabled={isDismissing}
                            onClick={async (e) => {
                                e.stopPropagation();
                                setIsDismissing(true);
                                try {
                                    await onDismiss();
                                } finally {
                                    setIsDismissing(false);
                                }
                            }}
                            title={t("common.remove", "Entfernen")}
                            aria-label={t("common.remove", "Entfernen")}
                            data-testid={`message-dismiss-btn-${thread.threadId}`}
                            className="p-1 rounded-lg text-theme-light hover:text-rose-600 hover:bg-rose-50 transition-colors cursor-pointer disabled:opacity-50"
                        >
                            <Trash2 size={13} />
                        </button>
                    )}
                    {onToggleExpand && (
                        <button
                            type="button"
                            onClick={(e) => {
                                e.stopPropagation();
                                if (!expanded) {
                                    markReadIfNeeded();
                                }
                                onToggleExpand();
                            }}
                            aria-expanded={expanded}
                            aria-label={
                                expanded
                                    ? t("messages.collapseThread", "Gespräch einklappen")
                                    : t("messages.expandThread", "Gespräch ausklappen")
                            }
                            title={
                                expanded
                                    ? t("messages.collapseThread", "Gespräch einklappen")
                                    : t("messages.expandThread", "Gespräch ausklappen")
                            }
                            data-testid={`message-thread-toggle-${thread.threadId}`}
                            className="p-1 rounded-lg text-theme-light hover:text-theme-primary hover:bg-bg-app transition-colors cursor-pointer"
                        >
                            {expanded ? <ChevronUp size={15} /> : <ChevronDown size={15} />}
                        </button>
                    )}
                </div>
            </div>

            {/* Counterparty Identity with Add Contact / View Card */}
            <ContactBadge
                did={thread.counterpartyDid}
                contacts={contacts}
                size="sm"
                fallbackName={thread.counterpartyName}
                fallbackPictureUrl={thread.counterpartyPictureUrl}
                onAddContact={
                    onAddContact
                        ? (did) => onAddContact(did, thread.counterpartyName)
                        : undefined
                }
                onViewCard={onViewCard}
            />

            {!expanded ? (
                lastMessage && (
                    <p
                        className="text-xs text-theme-light truncate px-1"
                        data-testid={`message-thread-preview-${thread.threadId}`}
                    >
                        {lastMessage.text}
                    </p>
                )
            ) : (
                <>
                    {/* Compact grouped message bubbles */}
                    <div className="max-h-72 overflow-y-auto px-1 py-1">
                        {groupedMessages.map((entry, idx) => {
                            const { message, position, showTimestamp, isGroupStart } = entry;
                            const isMe = message.sender === "me";
                            const topSpacing = idx === 0 ? "" : isGroupStart ? "mt-2.5" : "mt-0.5";

                            return (
                                <div
                                    key={message.msgId}
                                    className={`flex flex-col ${isMe ? "items-end" : "items-start"} ${topSpacing}`}
                                    data-testid={`message-bubble-${message.msgId}`}
                                    data-position={position}
                                >
                                    <div
                                        className={`max-w-[85%] px-3 py-1.5 text-xs shadow-2xs ${bubbleRadiusClass(
                                            isMe,
                                            position
                                        )} ${
                                            isMe
                                                ? "bg-theme-primary text-white"
                                                : "bg-bg-app text-theme-secondary border border-theme-subtle"
                                        }`}
                                    >
                                        <p className="whitespace-pre-wrap wrap-break-word">{message.text}</p>
                                    </div>
                                    {showTimestamp && (
                                        <span
                                            className={`mt-1 text-[9px] px-1 ${
                                                isMe ? "text-theme-light text-right" : "text-theme-light"
                                            }`}
                                            data-testid={`message-timestamp-${message.msgId}`}
                                        >
                                            {new Date(message.createdAt * 1000).toLocaleTimeString([], {
                                                hour: "2-digit",
                                                minute: "2-digit",
                                            })}
                                        </span>
                                    )}
                                </div>
                            );
                        })}
                    </div>

                    {/* Honest reply controls */}
                    {onSendReply && (
                        <div className="space-y-2 pt-2 border-t border-theme-subtle/50">
                            {!hasReplyChannel && (
                                <div className="flex items-start gap-2 text-[11px] text-amber-800 bg-amber-50 border border-amber-200 rounded-xl p-2.5">
                                    <AlertCircle size={14} className="shrink-0 mt-0.5 text-amber-600" />
                                    <span>
                                        {t(
                                            "messages.noReplyChannel",
                                            "Kein Rückkanal: Diese Person hat keinen Sync-Dienst für Antworten hinterlegt."
                                        )}
                                    </span>
                                </div>
                            )}

                            {isThreadFull && (
                                <div
                                    data-testid={`message-cap-notice-${thread.threadId}`}
                                    className="flex items-start gap-2 text-[11px] text-amber-800 bg-amber-50 border border-amber-200 rounded-xl p-2.5"
                                >
                                    <AlertCircle size={14} className="shrink-0 mt-0.5 text-amber-600" />
                                    <span>
                                        {t(
                                            "messages.threadLimitReached",
                                            "Maximale Länge dieses Gesprächs erreicht (200 Nachrichten). Bitte starte bei Bedarf ein neues Gespräch."
                                        )}
                                    </span>
                                </div>
                            )}

                            {hasReplyChannel && !isThreadFull && (
                                <div className="space-y-1.5">
                                    <div className="flex items-center gap-2">
                                        <input
                                            type="text"
                                            value={draftText}
                                            onChange={(e) => setDraftText(e.target.value)}
                                            onFocus={markReadIfNeeded}
                                            onKeyDown={(e) => {
                                                if (e.key === "Enter" && !e.shiftKey) {
                                                    e.preventDefault();
                                                    void handleSend();
                                                }
                                            }}
                                            maxLength={MAX_THREAD_MESSAGE_CHARS}
                                            placeholder={t(
                                                "messages.replyPlaceholder",
                                                "Nachricht schreiben..."
                                            )}
                                            className="flex-1 bg-bg-app border border-theme-subtle rounded-xl px-3 py-1.5 text-xs text-theme-secondary focus:ring-2 focus:ring-theme-primary/15 outline-none"
                                            data-testid={`message-input-${thread.threadId}`}
                                        />
                                        <Button
                                            size="xs"
                                            variant="primary"
                                            disabled={isSubmitting || trimmedDraft.length === 0}
                                            onClick={(e) => {
                                                e.stopPropagation();
                                                void handleSend();
                                            }}
                                            aria-label={t("messages.sendBtn", "Nachricht senden")}
                                            title={t("messages.sendBtn", "Nachricht senden")}
                                            data-testid={`message-send-btn-${thread.threadId}`}
                                        >
                                            <Send size={13} />
                                        </Button>
                                    </div>
                                    {trimmedDraft.length >= 400 && (
                                        <div className="flex justify-end">
                                            <span className="text-[10px] text-theme-light">
                                                {trimmedDraft.length} / {MAX_THREAD_MESSAGE_CHARS}
                                            </span>
                                        </div>
                                    )}
                                </div>
                            )}

                            {sendError && <p className="text-[11px] text-rose-600 font-medium">{sendError}</p>}
                        </div>
                    )}
                </>
            )}
        </div>
    );
};

export default MessageThreadCard;
