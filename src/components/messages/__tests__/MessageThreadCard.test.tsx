import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { FrontendMessageThread } from "../../../types";
import { MAX_MESSAGES_PER_THREAD, MessageThreadCard } from "../MessageThreadCard";

function makeThread(overrides: Partial<FrontendMessageThread> = {}): FrontendMessageThread {
    return {
        threadId: "thr_1",
        counterpartyDid: "did:key:z6MkAlice",
        counterpartyName: "Alice",
        context: { kind: "direct" },
        messages: [
            {
                msgId: "m1",
                sender: "peer",
                text: "Hallo, hast du morgen Zeit?",
                createdAt: 1_700_000_000,
            },
        ],
        createdAt: 1_700_000_000,
        updatedAt: 1_700_000_000,
        unread: true,
        replySyncs: [{ readUrl: "https://sync.example/r", writeUrl: "https://sync.example/w", dropPub: "pub_alice" }],
        isContact: true,
        ...overrides,
    };
}

describe("MessageThreadCard", () => {
    it("renders message thread without confirm/decline buttons and sends reply cleanly", async () => {
        const onSendReply = vi.fn().mockResolvedValue(undefined);
        const onMarkRead = vi.fn().mockResolvedValue(undefined);

        render(
            <MessageThreadCard
                thread={makeThread()}
                onSendReply={onSendReply}
                onMarkRead={onMarkRead}
            />,
        );

        expect(screen.getByTestId("message-unread-thr_1")).toBeInTheDocument();
        expect(screen.queryByRole("button", { name: /Bestätigen|Confirm|Ablehnen|Decline/i })).not.toBeInTheDocument();

        const input = screen.getByTestId("message-input-thr_1");
        fireEvent.change(input, { target: { value: "Ja, 14 Uhr passt." } });
        fireEvent.click(screen.getByTestId("message-send-btn-thr_1"));

        await waitFor(() => {
            expect(onSendReply).toHaveBeenCalledWith("thr_1", "Ja, 14 Uhr passt.");
        });
        expect(onMarkRead).toHaveBeenCalledWith("thr_1");
    });

    it("locks reply composer when MAX_MESSAGES_PER_THREAD (200) is reached", () => {
        const fullMessages = Array.from({ length: MAX_MESSAGES_PER_THREAD }, (_, i) => ({
            msgId: `m_${i}`,
            sender: (i % 2 === 0 ? "me" : "peer") as "me" | "peer",
            text: `Msg ${i}`,
            createdAt: 1_700_000_000 + i * 60,
        }));

        render(
            <MessageThreadCard
                thread={makeThread({ messages: fullMessages, unread: false })}
                onSendReply={vi.fn()}
            />,
        );

        expect(screen.getByTestId("message-cap-notice-thr_1")).toBeInTheDocument();
        expect(screen.queryByTestId("message-input-thr_1")).not.toBeInTheDocument();
        expect(screen.queryByTestId("message-send-btn-thr_1")).not.toBeInTheDocument();
    });

    it("shows pay button, allows dismissing, and invokes context navigation without legacy confirm state", async () => {
        const onPay = vi.fn();
        const onDismiss = vi.fn().mockResolvedValue(undefined);
        const onOpenContext = vi.fn();
        const thread = makeThread({
            threadId: "thr_ad",
            context: { kind: "ad", adId: "ad_1", adTitle: "Apfelkiste" },
            unread: false,
        });

        render(
            <MessageThreadCard
                thread={thread}
                adStatus="active"
                onPay={onPay}
                onDismiss={onDismiss}
                onOpenContext={onOpenContext}
                onSendReply={vi.fn()}
            />,
        );

        fireEvent.click(screen.getByTestId("message-pay-btn-thr_ad"));
        expect(onPay).toHaveBeenCalledWith("did:key:z6MkAlice");

        fireEvent.click(screen.getByTestId("message-context-link-thr_ad"));
        expect(onOpenContext).toHaveBeenCalledWith(thread);

        fireEvent.click(screen.getByTestId("message-dismiss-btn-thr_ad"));
        await waitFor(() => {
            expect(onDismiss).toHaveBeenCalledTimes(1);
        });
    });

    it("shows missing reply channel notice when both replySyncs and isContact are absent", () => {
        render(
            <MessageThreadCard
                thread={makeThread({ replySyncs: [], isContact: false, unread: false })}
                onSendReply={vi.fn()}
            />,
        );

        expect(screen.queryByTestId("message-input-thr_1")).not.toBeInTheDocument();
        expect(
            screen.getByText(/Kein Rückkanal|No reply channel/i),
        ).toBeInTheDocument();
    });
});
