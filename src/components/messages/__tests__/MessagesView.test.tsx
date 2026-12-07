import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { FrontendMessageThread, FrontendPostInboxSummary } from "../../../types";
import { APP_EVENTS, emitAppEvent } from "../../../utils/appEvents";
import { MessagesView } from "../MessagesView";
import { postService } from "../../../services/postService";
import { contactService } from "../../../services/contactService";
import { marketService } from "../../../services/marketService";

const mockNavigate = vi.fn();
const mockGoBack = vi.fn();
let mockHasCachedSession = false;

vi.mock("../../../context/NavigationContext", () => ({
    useNavigation: () => ({
        navigate: mockNavigate,
        goBack: mockGoBack,
    }),
}));

vi.mock("../../../context/SessionContext", () => ({
    useOptionalSession: () => ({
        hasCachedSession: mockHasCachedSession,
        protectAction: vi.fn(async <T,>(cb: (pw?: string | null) => Promise<T>) => cb(null)),
    }),
}));

vi.mock("../../../services/postService", () => ({
    postService: {
        getPostInboxSummary: vi.fn(),
        syncPostChannels: vi.fn().mockResolvedValue({
            uploadedTo: 0,
            polledSyncs: 1,
            importedPayments: 0,
            importedReceipts: 0,
            importedSignatures: 0,
            newSignRequests: 0,
            newWotHandshakes: 0,
            importedWotLists: 0,
            newMessageThreads: 0,
            newThreadMessages: 0,
            prunedBoxes: 0,
            deferredOutboxBoxes: 0,
            errors: [],
        }),
        sendThreadReplyViaPost: vi.fn(),
        markMessageThreadRead: vi.fn().mockResolvedValue(undefined),
        dismissMessageThread: vi.fn().mockResolvedValue(undefined),
        dismissPendingPostItem: vi.fn().mockResolvedValue(undefined),
    },
}));

vi.mock("../../../services/contactService", () => ({
    contactService: {
        getContacts: vi.fn().mockResolvedValue([]),
        saveContact: vi.fn().mockResolvedValue(undefined),
    },
}));

vi.mock("../../../services/marketService", () => ({
    marketService: {
        getMyMarketProfile: vi.fn(),
        getMarketView: vi.fn(),
    },
}));

function makeInbox(threads: FrontendMessageThread[]): FrontendPostInboxSummary {
    return {
        pendingSignRequests: [],
        pendingWotHandshakes: [],
        messageThreads: threads,
        unacknowledgedPayments: [],
        unsupportedMessages: [],
        pendingTolerancePayments: [],
    };
}

describe("MessagesView", () => {
    const adThread: FrontendMessageThread = {
        threadId: "thr_ad_1",
        counterpartyDid: "did:key:z6MkAlice",
        counterpartyName: "Alice",
        context: { kind: "ad", adId: "ad_42", adTitle: "Fahrrad" },
        messages: [{ msgId: "m1", sender: "peer", text: "Noch da?", createdAt: 2000 }],
        createdAt: 2000,
        updatedAt: 2000,
        unread: true,
        replySyncs: [{ readUrl: "https://sync.example/r", writeUrl: "https://sync.example/w", dropPub: "pub_alice" }],
        isContact: false,
    };

    const directThread: FrontendMessageThread = {
        threadId: "thr_direct_1",
        counterpartyDid: "did:key:z6MkBob",
        counterpartyName: "Bob",
        context: { kind: "direct" },
        messages: [{ msgId: "m2", sender: "me", text: "Hi Bob", createdAt: 1000 }],
        createdAt: 1000,
        updatedAt: 1000,
        unread: false,
        replySyncs: [{ readUrl: "https://sync.example/r", writeUrl: "https://sync.example/w", dropPub: "pub_bob" }],
        isContact: true,
    };

    beforeEach(() => {
        vi.clearAllMocks();
        mockHasCachedSession = false;
        vi.mocked(postService.getPostInboxSummary).mockResolvedValue(
            makeInbox([adThread, directThread]),
        );
        vi.mocked(contactService.getContacts).mockResolvedValue([]);
        vi.mocked(marketService.getMyMarketProfile).mockResolvedValue({
            profile: {
                id: "did:key:z6MkMe",
                firstName: "Me",
                lastName: "",
            },
            visibility: {
                name: "everyone",
                organization: "contacts",
                community: "everyone",
                city: "everyone",
                url: "contacts",
                picture: "contacts",
                street: "nobody",
                email: "nobody",
                phone: "nobody",
                coordinates: "contacts",
                gender: "nobody",
            },
            skills: [],
            ads: [],
            maxHops: 2,
            allowInquiries: true,
            published: true,
            qrIsPartial: false,
        });
        vi.mocked(marketService.getMarketView).mockResolvedValue({
            people: [],
            board: [],
            now: 1000,
            storedCardCount: 0,
        });
    });

    it("renders async banner and switches between All, Marketplace, and Contacts category filters", async () => {
        render(<MessagesView />);

        expect(await screen.findByTestId("messages-async-banner")).toBeInTheDocument();
        expect(screen.getByTestId("message-thread-thr_ad_1")).toBeInTheDocument();
        expect(screen.getByTestId("message-thread-thr_direct_1")).toBeInTheDocument();

        fireEvent.click(screen.getByTestId("messages-filter-marketplace"));
        expect(screen.getByTestId("message-thread-thr_ad_1")).toBeInTheDocument();
        expect(screen.queryByTestId("message-thread-thr_direct_1")).not.toBeInTheDocument();

        fireEvent.click(screen.getByTestId("messages-filter-contacts"));
        expect(screen.queryByTestId("message-thread-thr_ad_1")).not.toBeInTheDocument();
        expect(screen.getByTestId("message-thread-thr_direct_1")).toBeInTheDocument();
    });

    it("supports ad-specific filtering via initialFilterAdId and clearing the ad filter", async () => {
        render(<MessagesView initialFilterAdId="ad_42" />);

        expect(await screen.findByTestId("messages-ad-filter-chip")).toBeInTheDocument();
        expect(screen.getByTestId("message-thread-thr_ad_1")).toBeInTheDocument();
        expect(screen.queryByTestId("message-thread-thr_direct_1")).not.toBeInTheDocument();

        fireEvent.click(screen.getByRole("button", { name: /Filter aufheben|Clear filter/i }));
        expect(screen.queryByTestId("messages-ad-filter-chip")).not.toBeInTheDocument();
        expect(screen.getByTestId("message-thread-thr_direct_1")).toBeInTheDocument();
    });

    it("triggers sync, sends reply, and navigates on pay button", async () => {
        vi.mocked(postService.sendThreadReplyViaPost).mockResolvedValue({
            ...directThread,
            messages: [
                ...directThread.messages,
                { msgId: "m3", sender: "me", text: "Alles klar!", createdAt: 3000 },
            ],
        });

        render(<MessagesView />);
        expect(await screen.findByTestId("message-thread-thr_direct_1")).toBeInTheDocument();

        // Topmost unread thread (thr_ad_1) starts expanded while read thr_direct_1 starts collapsed
        expect(screen.getByTestId("message-input-thr_ad_1")).toBeInTheDocument();
        expect(screen.queryByTestId("message-input-thr_direct_1")).not.toBeInTheDocument();
        expect(screen.getByTestId("message-thread-preview-thr_direct_1")).toBeInTheDocument();

        fireEvent.click(screen.getByTestId("message-thread-toggle-thr_direct_1"));
        fireEvent.change(screen.getByTestId("message-input-thr_direct_1"), {
            target: { value: "Alles klar!" },
        });
        fireEvent.click(screen.getByTestId("message-send-btn-thr_direct_1"));

        await waitFor(() => {
            expect(postService.sendThreadReplyViaPost).toHaveBeenCalledWith(
                "thr_direct_1",
                "Alles klar!",
                undefined,
            );
        });

        fireEvent.click(screen.getByTestId("message-pay-btn-thr_ad_1"));
        expect(mockNavigate).toHaveBeenCalledWith({
            view: "send_vouchers",
            initialRecipientId: "did:key:z6MkAlice",
        });

        fireEvent.click(screen.getByTestId("messages-sync-btn"));
        await waitFor(() => {
            expect(postService.syncPostChannels).toHaveBeenCalledTimes(1);
        });
    });

    it("renders pendingPaymentRequests with geo/WoT badges, routes pay click to send_vouchers, and dismisses cleanly", async () => {
        const inboxWithPayReq = makeInbox([]);
        inboxWithPayReq.pendingPaymentRequests = [
            {
                msgId: "req-msg-1",
                requestId: "req-1",
                senderDid: "did:key:z6MkRequester",
                senderName: "Clara",
                standardUuid: "minuto-v1",
                standardName: "Minuto",
                unit: "Min",
                amount: "25",
                note: "Bread",
                isTest: false,
                geo: ["51.11:10.93:5", "52.52:13.4:20"],
                ephemeralWotList: "signed.sd.jwt~disc",
                createdAt: 3000,
            },
        ];
        vi.mocked(postService.getPostInboxSummary).mockResolvedValue(inboxWithPayReq);

        render(<MessagesView />);

        const row = await screen.findByTestId("pending-payment-request-req-msg-1");
        expect(row).toHaveTextContent("Clara");
        expect(row).toHaveTextContent("25 Min");
        expect(row).toHaveTextContent(/Mit Regionshinweis|With region hint/i);
        expect(row).toHaveTextContent(/Mit Vertrauensnachweis|With trust endorsement/i);

        fireEvent.click(screen.getByTestId("pay-request-req-msg-1"));
        expect(mockNavigate).toHaveBeenCalledWith(
            expect.objectContaining({
                view: "send_vouchers",
                initialRecipientId: "did:key:z6MkRequester",
                initialNote: "Bread",
                initialRecipientGeo: ["51.11:10.93:5", "52.52:13.4:20"],
                initialEphemeralWotList: "signed.sd.jwt~disc",
                initialPaymentUri: expect.stringContaining("geo=51.11%3A10.93%3A5%2C52.52%3A13.4%3A20"),
            }),
        );

        fireEvent.click(screen.getByTestId("dismiss-request-req-msg-1"));
        await waitFor(() => {
            expect(postService.dismissPendingPostItem).toHaveBeenCalledWith(
                "payment_request",
                "req-msg-1",
                undefined,
            );
        });
    });

    it("auto-expands initialThreadId deep-link and collapses all threads when none are unread", async () => {
        const readAdThread: FrontendMessageThread = { ...adThread, unread: false };

        // Deep-link to read directThread even when unread adThread exists
        const { unmount } = render(<MessagesView initialThreadId="thr_direct_1" />);
        await screen.findByTestId("message-thread-thr_direct_1");
        expect(screen.getByTestId("message-input-thr_direct_1")).toBeInTheDocument();
        expect(screen.queryByTestId("message-input-thr_ad_1")).not.toBeInTheDocument();
        unmount();

        // When all threads are read without a deep-link, every thread starts collapsed
        vi.mocked(postService.getPostInboxSummary).mockResolvedValue(
            makeInbox([readAdThread, directThread]),
        );
        render(<MessagesView />);
        await screen.findByTestId("message-thread-thr_direct_1");

        expect(screen.queryByTestId("message-input-thr_ad_1")).not.toBeInTheDocument();
        expect(screen.queryByTestId("message-input-thr_direct_1")).not.toBeInTheDocument();
        expect(screen.getByTestId("message-thread-preview-thr_ad_1")).toBeInTheDocument();
        expect(screen.getByTestId("message-thread-preview-thr_direct_1")).toBeInTheDocument();

        // Clicking collapsed card expands it; clicking ContactBadge Add button must not expand/mark read
        vi.mocked(postService.markMessageThreadRead).mockClear();
        fireEvent.click(
            within(screen.getByTestId("message-thread-thr_ad_1")).getByTitle(
                /Als Kontakt hinzufügen|Add as contact/i,
            ),
        );
        expect(screen.queryByTestId("message-input-thr_ad_1")).not.toBeInTheDocument();
        expect(postService.markMessageThreadRead).not.toHaveBeenCalled();

        fireEvent.click(screen.getByTestId("message-thread-thr_ad_1"));
        expect(screen.getByTestId("message-input-thr_ad_1")).toBeInTheDocument();
    });

    it("clears initial loading state when POST_INBOX_UPDATED supersedes the initial fetch in flight", async () => {
        let resolveFirst!: (val: FrontendPostInboxSummary) => void;
        let calls = 0;
        vi.mocked(postService.getPostInboxSummary).mockImplementation(() => {
            calls += 1;
            if (calls === 1) {
                return new Promise<FrontendPostInboxSummary>((resolve) => {
                    resolveFirst = resolve;
                });
            }
            return Promise.resolve(makeInbox([adThread]));
        });

        render(<MessagesView />);

        act(() => {
            emitAppEvent(APP_EVENTS.POST_INBOX_UPDATED);
        });

        await waitFor(() => {
            expect(calls).toBeGreaterThanOrEqual(2);
        });

        await act(async () => {
            resolveFirst(makeInbox([adThread]));
        });

        expect(await screen.findByTestId("message-thread-thr_ad_1")).toBeInTheDocument();
    });

    it("auto-marks expanded unread thread as read only when hasCachedSession is true", async () => {
        mockHasCachedSession = false;
        vi.mocked(postService.getPostInboxSummary).mockResolvedValue(makeInbox([adThread]));

        const { unmount } = render(<MessagesView initialThreadId="thr_ad_1" />);
        await screen.findByTestId("message-input-thr_ad_1");
        expect(postService.markMessageThreadRead).not.toHaveBeenCalled();
        unmount();

        mockHasCachedSession = true;
        render(<MessagesView initialThreadId="thr_ad_1" />);
        await waitFor(() => {
            expect(postService.markMessageThreadRead).toHaveBeenCalledTimes(1);
            expect(postService.markMessageThreadRead).toHaveBeenCalledWith("thr_ad_1", undefined);
        });
        mockHasCachedSession = false;
    });
});
