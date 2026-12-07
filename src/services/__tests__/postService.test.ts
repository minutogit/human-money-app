import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { invokeMock } = vi.hoisted(() => ({
    invokeMock: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", () => ({
    invoke: invokeMock,
}));

import { postService } from "../postService";
import { APP_EVENTS } from "../../utils/appEvents";
import { APP_NOTICES_UPDATED_EVENT } from "../../utils/syncEvents";

describe("postService notice & inbox event dispatch", () => {
    beforeEach(() => {
        invokeMock.mockReset();
    });

    afterEach(() => {
        vi.restoreAllMocks();
    });

    it("replyDetachedSignatureViaPost dispatches both POST_INBOX_UPDATED and APP_NOTICES_UPDATED", async () => {
        const expectedResult = {
            depositedTo: 1,
            failedRecipients: 0,
            messageId: "reply-1",
            details: [],
        };
        invokeMock.mockResolvedValue(expectedResult);

        const events: string[] = [];
        const onInbox = () => events.push(APP_EVENTS.POST_INBOX_UPDATED);
        const onNotices = () => events.push(APP_NOTICES_UPDATED_EVENT);
        window.addEventListener(APP_EVENTS.POST_INBOX_UPDATED, onInbox);
        window.addEventListener(APP_NOTICES_UPDATED_EVENT, onNotices);

        try {
            const res = await postService.replyDetachedSignatureViaPost(
                "req-123",
                "did:key:zAlice",
                new Uint8Array([1, 2, 3]),
                "pw",
            );

            expect(res).toEqual(expectedResult);
            expect(invokeMock).toHaveBeenCalledWith("reply_detached_signature_via_post", {
                requestMsgId: "req-123",
                recipientDid: "did:key:zAlice",
                containerBytes: [1, 2, 3],
                password: "pw",
            });
            expect(events).toEqual([
                APP_EVENTS.POST_INBOX_UPDATED,
                APP_NOTICES_UPDATED_EVENT,
            ]);
        } finally {
            window.removeEventListener(APP_EVENTS.POST_INBOX_UPDATED, onInbox);
            window.removeEventListener(APP_NOTICES_UPDATED_EVENT, onNotices);
        }
    });
});
