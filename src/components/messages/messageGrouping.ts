// src/components/messages/messageGrouping.ts
import type { FrontendThreadMessage } from "../../types";

export type BubblePosition = "single" | "first" | "middle" | "last";

export interface GroupedThreadMessage {
    message: FrontendThreadMessage;
    position: BubblePosition;
    showTimestamp: boolean;
    isGroupStart: boolean;
    isGroupEnd: boolean;
}

export const MESSAGE_GROUP_GAP_SECS = 300; // 5 minutes

function startsNewGroup(
    prev: FrontendThreadMessage | undefined,
    curr: FrontendThreadMessage | undefined
): boolean {
    if (!prev || !curr) return true;
    if (prev.sender !== curr.sender) return true;
    return curr.createdAt - prev.createdAt > MESSAGE_GROUP_GAP_SECS;
}

/**
 * Groups consecutive messages from the same sender when they arrive within 5 minutes
 * of each other so UI bubbles can stack compactly while showing timestamps cleanly at
 * each group boundary or time jump.
 */
export function groupThreadMessages(
    messages: FrontendThreadMessage[]
): GroupedThreadMessage[] {
    if (messages.length === 0) return [];

    return messages.map((message, index) => {
        const prev = index > 0 ? messages[index - 1] : undefined;
        const next = index < messages.length - 1 ? messages[index + 1] : undefined;

        const isGroupStart = startsNewGroup(prev, message);
        const isGroupEnd = !next || startsNewGroup(message, next);

        let position: BubblePosition;
        if (isGroupStart && isGroupEnd) {
            position = "single";
        } else if (isGroupStart) {
            position = "first";
        } else if (isGroupEnd) {
            position = "last";
        } else {
            position = "middle";
        }

        return {
            message,
            position,
            showTimestamp: isGroupEnd,
            isGroupStart,
            isGroupEnd,
        };
    });
}
