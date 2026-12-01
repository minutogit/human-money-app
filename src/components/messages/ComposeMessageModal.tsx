// src/components/messages/ComposeMessageModal.tsx
import React, { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { MessageSquare, AlertCircle } from "lucide-react";
import {
    FrontendMessageThread,
    FrontendSyncDescriptor,
    ThreadContext,
} from "../../types";
import { useOptionalSession } from "../../context/SessionContext";
import { protectCommandOptions } from "../../services/commandPolicy";
import { postService } from "../../services/postService";
import { translateError } from "../../utils/errorHelper";
import { Button } from "../ui/Button";
import { ModalShell } from "../ui/ModalShell";

export const MAX_COMPOSE_MESSAGE_CHARS = 500;

export interface ComposeMessageModalProps {
    isOpen: boolean;
    onClose: () => void;
    recipientDid: string;
    recipientName: string;
    recipientSyncs: FrontendSyncDescriptor[];
    context: ThreadContext;
    hasReachableSync: boolean;
    onAddContactClick?: () => void;
    onSent?: (thread: FrontendMessageThread) => void;
}

export const ComposeMessageModal: React.FC<ComposeMessageModalProps> = ({
    isOpen,
    onClose,
    recipientDid,
    recipientName,
    recipientSyncs,
    context,
    hasReachableSync,
    onAddContactClick,
    onSent,
}) => {
    const { t } = useTranslation();
    const session = useOptionalSession();
    const [text, setText] = useState("");
    const [isSending, setIsSending] = useState(false);
    const [feedback, setFeedback] = useState<{ type: "success" | "error"; message: string } | null>(
        null
    );

    const mountedRef = useRef(true);
    const closeTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
    const seqRef = useRef(0);

    useEffect(() => {
        mountedRef.current = true;
        return () => {
            mountedRef.current = false;
            if (closeTimerRef.current) clearTimeout(closeTimerRef.current);
        };
    }, []);

    useEffect(() => {
        if (isOpen) {
            setText("");
            setFeedback(null);
            setIsSending(false);
        }
    }, [isOpen, recipientDid, context]);

    const trimmedLength = text.trim().length;
    const isOverLimit = trimmedLength > MAX_COMPOSE_MESSAGE_CHARS;

    const contextSummary =
        context.kind === "ad"
            ? t("messages.contextAdLabel", "Inserat: {{title}}", { title: context.adTitle })
            : context.kind === "skill"
            ? t("messages.contextSkillLabel", "Fähigkeit: {{title}}", {
                  title: context.skillTitle,
              })
            : t("messages.contextDirectLabel", "Direktnachricht");

    const handleSubmit = async (e: React.FormEvent) => {
        e.preventDefault();
        const trimmed = text.trim();
        if (!hasReachableSync || !trimmed || trimmed.length > MAX_COMPOSE_MESSAGE_CHARS || isSending) return;

        const seq = ++seqRef.current;
        setIsSending(true);
        setFeedback(null);

        try {
            const runSend = (pwd?: string) =>
                postService.startMessageThreadViaPost(
                    recipientDid,
                    context,
                    trimmed,
                    recipientSyncs,
                    pwd
                );

            const sentThread = session
                ? await session.protectAction(
                      async (pwd) => runSend(pwd || undefined),
                      protectCommandOptions("start_message_thread_via_post")
                  )
                : await runSend();

            if (!mountedRef.current || seq !== seqRef.current) return;
            setFeedback({
                type: "success",
                message: t(
                    "messages.sentSuccess",
                    "Nachricht gesendet – wird beim nächsten Abgleich zugestellt."
                ),
            });
            if (sentThread) {
                onSent?.(sentThread);
            }
            if (closeTimerRef.current) clearTimeout(closeTimerRef.current);
            closeTimerRef.current = setTimeout(() => {
                if (mountedRef.current) {
                    onClose();
                }
            }, 1200);
        } catch (err) {
            if (!mountedRef.current || seq !== seqRef.current) return;
            setFeedback({
                type: "error",
                message: translateError(err, t),
            });
        } finally {
            if (mountedRef.current && seq === seqRef.current) {
                setIsSending(false);
            }
        }
    };

    return (
        <ModalShell
            isOpen={isOpen}
            onClose={onClose}
            maxWidth="md"
            title={
                <div className="flex items-center gap-2.5">
                    <div className="w-9 h-9 rounded-xl bg-theme-primary/10 text-theme-primary flex items-center justify-center">
                        <MessageSquare size={18} />
                    </div>
                    <div className="min-w-0">
                        <h2 className="text-base font-bold text-theme-secondary">
                            {t("messages.composeTitle", "Nachricht schreiben")}
                        </h2>
                        <p className="text-xs text-theme-light truncate">
                            {t("messages.composeTo", "An: {{name}}", { name: recipientName })}
                        </p>
                    </div>
                </div>
            }
        >
            <form onSubmit={handleSubmit} className="space-y-4 pt-2" data-testid="compose-message-form">
                {!hasReachableSync && (
                    <div
                        data-testid="compose-no-sync-warning"
                        className="p-3 rounded-xl bg-amber-50 border border-amber-200 text-xs text-amber-900 space-y-2"
                    >
                        <div className="flex items-start gap-2">
                            <AlertCircle size={14} className="text-amber-600 shrink-0 mt-0.5" />
                            <p>
                                {t(
                                    "messages.noReachableSyncHint",
                                    "Für diese Person ist aktuell kein Sync-Dienst hinterlegt. Speichere sie als Kontakt und ergänze bei Bedarf einen Sync-Dienst."
                                )}
                            </p>
                        </div>
                        {onAddContactClick && (
                            <Button
                                type="button"
                                size="xs"
                                variant="secondary"
                                onClick={() => {
                                    onClose();
                                    onAddContactClick();
                                }}
                            >
                                {t("marketplace.addToContacts", "Ins Adressbuch")}
                            </Button>
                        )}
                    </div>
                )}

                {feedback && (
                    <div
                        data-testid="compose-message-feedback"
                        className={`p-3 rounded-xl text-xs border ${
                            feedback.type === "success"
                                ? "bg-emerald-50 text-emerald-800 border-emerald-200"
                                : "bg-rose-50 text-rose-800 border-rose-200"
                        }`}
                    >
                        {feedback.message}
                    </div>
                )}

                <div className="p-3 rounded-xl bg-bg-app border border-theme-subtle text-xs text-theme-secondary space-y-1">
                    <span className="text-[10px] uppercase font-bold text-theme-light tracking-wider block">
                        {t("messages.regardingLabel", "Betrifft")}
                    </span>
                    <p className="font-semibold" data-testid="compose-context-label">
                        {contextSummary}
                    </p>
                </div>

                <div className="space-y-1.5">
                    <div className="flex items-center justify-between">
                        <label
                            htmlFor="compose-message-textarea"
                            className="text-[11px] font-bold text-theme-secondary"
                        >
                            {t("messages.composeLabel", "Nachricht (max. 500 Zeichen)")}
                        </label>
                        {trimmedLength >= 400 && (
                            <span
                                className={`text-[10px] font-semibold ${
                                    isOverLimit ? "text-rose-600" : "text-theme-light"
                                }`}
                            >
                                {trimmedLength} / {MAX_COMPOSE_MESSAGE_CHARS}
                            </span>
                        )}
                    </div>
                    <textarea
                        id="compose-message-textarea"
                        data-testid="compose-message-input"
                        value={text}
                        onChange={(e) => setText(e.target.value)}
                        placeholder={t(
                            "messages.composePlaceholder",
                            "Kurze Nachricht schreiben…"
                        )}
                        className="w-full bg-white border border-theme-subtle rounded-2xl p-3 text-xs font-medium text-theme-secondary focus:ring-2 focus:ring-theme-primary/10 outline-none min-h-[110px] resize-y"
                        maxLength={MAX_COMPOSE_MESSAGE_CHARS}
                        required
                    />
                    <p className="text-[11px] text-theme-light">
                        {t(
                            "messages.asyncDeliveryHint",
                            "Asynchrone Zustellung beim nächsten Abgleich – kein Echtzeit-Chat."
                        )}
                    </p>
                </div>

                <div className="flex flex-wrap items-center justify-end gap-2 pt-2 border-t border-theme-subtle/50">
                    <Button
                        variant="secondary"
                        size="sm"
                        type="button"
                        onClick={onClose}
                        disabled={isSending}
                    >
                        {t("common.cancel", "Abbrechen")}
                    </Button>
                    <Button
                        variant="primary"
                        size="sm"
                        type="submit"
                        data-testid="compose-message-submit"
                        disabled={isSending || !hasReachableSync || trimmedLength === 0 || isOverLimit}
                    >
                        {isSending
                            ? t("messages.sending", "Wird gesendet...")
                            : t("messages.sendBtn", "Nachricht senden")}
                    </Button>
                </div>
            </form>
        </ModalShell>
    );
};

export default ComposeMessageModal;
