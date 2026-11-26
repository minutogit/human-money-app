import { describe, expect, it } from "vitest";
import type { FrontendThreadMessage } from "../../../types";
import { groupThreadMessages, MESSAGE_GROUP_GAP_SECS } from "../messageGrouping";

function makeMessage(
    msgId: string,
    sender: "me" | "peer",
    createdAt: number
): FrontendThreadMessage {
    return {
        msgId,
        sender,
        text: `Message ${msgId}`,
        createdAt,
    };
}

describe("groupThreadMessages", () => {
    it("returns empty array for empty input", () => {
        expect(groupThreadMessages([])).toEqual([]);
    });

    it("marks a single isolated message as 'single' with timestamp visible", () => {
        const result = groupThreadMessages([makeMessage("m1", "me", 1000)]);

        expect(result).toHaveLength(1);
        expect(result[0].position).toBe("single");
        expect(result[0].isGroupStart).toBe(true);
        expect(result[0].isGroupEnd).toBe(true);
        expect(result[0].showTimestamp).toBe(true);
    });

    it("clusters consecutive same-sender messages at or below the 5-minute gap boundary", () => {
        const result = groupThreadMessages([
            makeMessage("m1", "peer", 1000),
            makeMessage("m2", "peer", 1120),
            makeMessage("m3", "peer", 1120 + MESSAGE_GROUP_GAP_SECS),
        ]);

        expect(result.map((item) => item.position)).toEqual(["first", "middle", "last"]);
        expect(result.map((item) => item.showTimestamp)).toEqual([false, false, true]);
    });

    it("splits same-sender run when elapsed time strictly exceeds MESSAGE_GROUP_GAP_SECS", () => {
        const result = groupThreadMessages([
            makeMessage("m1", "me", 1000),
            makeMessage("m2", "me", 1000 + MESSAGE_GROUP_GAP_SECS + 1),
        ]);

        expect(result.map((item) => item.position)).toEqual(["single", "single"]);
        expect(result.map((item) => item.showTimestamp)).toEqual([true, true]);
    });

    it("splits immediately whenever the sender alternates regardless of timestamp delta", () => {
        const result = groupThreadMessages([
            makeMessage("m1", "me", 1000),
            makeMessage("m2", "peer", 1005),
            makeMessage("m3", "peer", 1010),
            makeMessage("m4", "me", 1015),
        ]);

        expect(result.map((item) => item.position)).toEqual([
            "single",
            "first",
            "last",
            "single",
        ]);
        expect(result.map((item) => item.showTimestamp)).toEqual([true, false, true, true]);
    });
});
