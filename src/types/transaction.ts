// src/types/transaction.ts

import { TransactionHistoryEntry, L2QuorumInfo } from './voucher';
import { VoucherTrustDto } from './wot';

export interface AggregatedBalance {
    standardName: string;
    standardUuid: string;
    unit: string;
    totalAmount: string;
    displayCurrency: string;
    displayStandardName: string;
    isTestVoucher: boolean;
    receivedAmount?: string;
    ownAvailableAmount?: string;
    ownCirculatingAmount?: string;
    netBalance?: string;
}

export interface InvolvedVoucherInfo {
    localInstanceId: string;
    voucherId: string;
    standardName: string;
    amount: string;
    unit: string;
    isTestVoucher: boolean;
    displayCurrency: string;
    displayStandardName: string;
    counterpartyId?: string;
    counterpartyName?: string;
}

export interface SourceTransfer {
    localInstanceId: string;
    amountToSend: string;
}

export interface TransactionRecord {
    id: string;
    direction: 'sent' | 'received';
    recipientId?: string;
    senderId?: string;
    timestamp: string;
    summableAmounts: Record<string, string>;
    countableItems: Record<string, number>;
    involvedVouchers: string[];

    // Optionale Felder für detaillierte Records
    bundleData?: number[];
    bundleId?: string;
    notes?: string;
    senderProfileName?: string;
    acknowledgedAt?: number | null;
    involvedSourcesDetails?: InvolvedVoucherInfo[];
}

export interface TransferSummary {
    summableAmounts: Record<string, string>;
    countableItems: Record<string, number>;
}

export interface CheckoutReleaseVerdict {
    outcome: string; // 'Confirmed' | 'Found' | 'Provisional' | 'SyncRequired:...' | 'Quarantined:...'
    canReleaseGoodsAutomatically: boolean;
    requiresMerchantApproval: boolean;
    isGoodsReleaseAuthorized: boolean;
    merchantWarning?: string;
    reducedGuarantorProtection?: boolean;
    manifestRevision?: number | null;
}

export interface PurchaseCompletion {
    purchaseId: string;
    newlyCommitted: boolean;
    isReplay?: boolean;
    verdict: CheckoutReleaseVerdict;
    receivePayload?: ReceiveSuccessPayload;
}

export interface IntentDispatchObservation {
    localInstanceId: string;
    status: string;
    httpStatus?: number | null;
}

export type ReceiveCommitMode = 'onlineVerify' | 'forceTrustOffline';

export interface PendingReceiveCommit {
    bundleData: number[];
    standardDefinitionsToml: Record<string, string>;
    bundlePassword?: string;
    forceAcceptToleranceBundle?: boolean;
}

export interface ToleranceReceiveConfirmation {
    type: 'Soft' | 'Critical';
    message: string;
    pendingCommit: PendingReceiveCommit;
}

export interface ReceiveSuccessPayload {
    senderId: string;
    senderProfileName?: string;
    notes?: string;
    transferSummary: TransferSummary;
    involvedVouchers: string[];
    involvedVouchersDetails?: InvolvedVoucherInfo[];
    isSignatureAttached?: boolean;
    voucherId?: string;
    verifiableConflicts?: Record<string, TransactionFingerprint[]>;
    conflictSummaries?: ProofOfDoubleSpendSummary[];
    unrelatedOpenConflictsCount?: number;
    l2Quorum?: L2QuorumInfo;
    receiveKind?: 'transfer' | 'claim' | 'redeem';
    checkoutVerdict?: CheckoutReleaseVerdict;
    purchaseId?: string;
    newlyCommitted?: boolean;
    isReplay?: boolean;
    wotImportedLists?: number;
    hasExpiredRedeem?: boolean;
    maxExpiredDays?: number;
    anyPastL2Retention?: boolean;
}

export interface TransactionFingerprint {
    dsTag: string;
    tId: string;
    encryptedTimestamp: string; // u128 serialized as string
    layer2Signature: string;
    senderEphemeralPub: string;
    deletableAt: string;
    commitmentC: string;
    trapP: string;
    sigmaC: string;
    sigmaZX: string;
    sigmaZH: string;
    layer2VoucherId: string;
    privacyGuardHash: string;
    createdAtMs: number;
    nonRedeemableTestVoucher: boolean;
}

export type ConflictRole = "victim" | "witness";
export type TrustStatus = "clean" | { knownOffender: string } | { resolved: string };

export interface ProofOfDoubleSpendSummary {
    proofId: string;
    offenderId: string;
    forkPointPrevHash: string;
    reportTimestamp: string;
    localOverride: boolean;
    endorsementCount: number;
    conflictRole: ConflictRole;
    affectedVoucherName?: string;
    displayAffectedVoucherName?: string;
    voucherStandardUuid?: string;
    localNote?: string;
    isTestVoucher: boolean;
    isCryptographicallyAttributed?: boolean;
}

export interface ProofOfDoubleSpend {
    proofId: string;
    offenderId: string;
    forkPointPrevHash: string;
    conflictingTransactions: TransactionHistoryEntry[];
    deletableAt: string;
    reporterId: string;
    reportTimestamp: string;
    reporterSignature: string;
    resolutions?: ResolutionEndorsement[];
    affectedVoucherName?: string;
    displayAffectedVoucherName?: string;
    voucherStandardUuid?: string;
    nonRedeemableTestVoucher: boolean;
    isCryptographicallyAttributed?: boolean;
}

export interface ResolutionEndorsement {
    endorsementId: string;
    proofId: string;
    endorserId: string;
    resolutionTimestamp: string;
    notes?: string;
    endorserSignature: string;
    endorserName?: string | null;
    isOwnIdentity?: boolean;
    wotTrust?: VoucherTrustDto;
}

export interface FullProofDetails {
    proof: ProofOfDoubleSpend;
    localOverride: boolean;
    conflictRole: ConflictRole;
    localNote?: string;
    canEndorse?: boolean;
    hasOwnEndorsement?: boolean;
}

export interface ProofImportResult {
    proofId: string;
    alreadyKnown: boolean;
    addedEndorsements: number;
}

export type WalletEventType =
    | "voucherCreated"
    | "transferSent"
    | "transferReceived"
    | "voucherQuarantined"
    | "voucherActivated"
    | "voucherVoided"
    | "voucherExpired"
    | { unknown: string };

export interface EventBffData {
    displayCurrency: string;
    amount: string;
    isTestVoucher: boolean;
    counterpartyId?: string;
    counterpartyName?: string;
}

export interface WalletEvent {
    eventId: string;
    localInstanceId: string;
    voucherId: string;
    timestamp: string; // ISO 8601
    eventType: WalletEventType;
    bffData: EventBffData;
}
