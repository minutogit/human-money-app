import type { AppState } from "../../types";

export const INTERNAL_VIEWS = [
    "logged_in",
    "wallet",
    "marketplace",
    "messages",
    "transaction_history",
    "address_book",
    "conflict_list",
    "settings",
    "create_voucher",
    "send_vouchers",
    "receive_bundle",
    "voucher_details",
    "conflict_details",
    "receive_success",
    "transfer_success",
    "sign_request",
    "support",
    "bug_report",
    "help_center",
];

export const VIEW_TITLE_KEYS: Record<string, string> = {
    logged_in: "dashboard.title",
    wallet: "wallet.title",
    marketplace: "marketplace.title",
    messages: "sidebar.messages",
    transaction_history: "history.transactionHistory",
    address_book: "contacts.addressBook",
    conflict_list: "conflict.fraudReports",
    conflict_details: "conflict.fraudReports",
    settings: "settings.title",
    create_voucher: "voucher.create",
    send_vouchers: "transfer.title",
    receive_bundle: "transfer.receive",
    voucher_details: "wallet.title",
    receive_success: "transfer.receiveSuccess.transferComplete",
    transfer_success: "transfer.success.title",
    sign_request: "voucher.signRequest.title",
    support: "common.supportMenu",
    bug_report: "common.bugReportTitle",
    help_center: "helpCenter.menuTitle",
};

export function resolveHeaderTitleKey(appState: AppState): string {
    if (appState.view === "receive_success") {
        const p = appState.payload;
        const isVictim = p.conflictSummaries
            ? p.conflictSummaries.some((c) => c.conflictRole === "victim" && !c.localOverride)
            : Boolean(p.verifiableConflicts && Object.keys(p.verifiableConflicts).length > 0);
        const isQuarantined =
            isVictim || Boolean(p.checkoutVerdict?.outcome?.startsWith("Quarantined"));
        if (isQuarantined) return "transfer.receiveSuccess.securityWarning";
        if (p.isReplay) return "transfer.checkout.replayTitle";
        if (p.newlyCommitted === false) return "transfer.checkout.pendingTrustTitle";
        if (p.receiveKind === "claim") return "transfer.receiveSuccess.claimComplete";
        if (p.receiveKind === "redeem") return "transfer.receiveSuccess.redeemComplete";
        return "transfer.receiveSuccess.transferComplete";
    }
    return VIEW_TITLE_KEYS[appState.view] ?? "common.appName";
}
