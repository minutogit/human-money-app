// src/types/voucher.ts

import { PublicProfile, CreatorData, Address } from './profile';
import { VoucherTrustDto } from './wot';
export type { VoucherTrustDto } from './wot';

export type VoucherStatus = 
    | "active" 
    | "archived" 
    | "incomplete"
    | "quarantined"
    | "endorsed"
    | "expired"
    | "pending_reconciliation"
    | { [key: string]: unknown };

export interface ValidationFailureReason {
    BusinessRule?: { message: string };
    AdditionalSignatureCountLow?: { required: number; current: number };
    RequiredSignatureMissing?: { roleDescription: string };
}

export interface VoucherSummary {
    localInstanceId: string;
    status: VoucherStatus;
    validUntil: string;
    creatorId: string;
    description: string;
    currentAmount: string;
    unit: string;
    rawStandardName: string;
    voucherStandardUuid: string;
    transactionCount: number;
    signaturesCount: number;
    hasCollateral: boolean;
    creatorFirstName?: string;
    creatorLastName?: string;
    creatorGeo?: string[];
    isTestVoucher: boolean;
    displayCurrency: string;
    displayStandardName: string;
    allowPartialTransfers: boolean;
    hasLayer2Anchor?: boolean;
    trust?: VoucherTrustDto;
}

export interface VoucherStandardInfo {
    id: string;
    displayName: string;
    content: string;
}

export interface VoucherStandardData {
    name: string;
    uuid: string;
    standardDefinitionHash: string;
}

export interface DynamicRule {
    expression: string;
    message: string;
}


export interface ImmutableIdentity {
    uuid: string;
    name: string;
    issuerId: string;
}

export type PrivacyMode = "public" | "stealth" | "flexible";

export type ContainerConfig = 
    | { type: "Cleartext" }
    | { type: "Password"; value: string }
    | { type: "TargetDid"; value: [string, PrivacyMode] }
    | { type: "TargetDids"; value: [string[], PrivacyMode] };

export interface ImmutableBlueprint {
    unit: string;
    abbreviation?: string;
    collateralType?: string;
}

export interface ImmutableFeatures {
    allowPartialTransfers: boolean;
    balancesAreSummable: boolean;
    testOnly: boolean;
    amountDecimalPlaces: number;
    privacyMode: PrivacyMode;
    allowedTTypes: string[];
}

export interface ImmutableIssuance {
    validityDurationRange: string[];
    issuanceMinimumValidityDuration: string;
    additionalSignaturesRange: number[];
    allowedSignatureRoles: string[];
    roundUpValidityTo?: string;
}

export interface ImmutableZone {
    identity: ImmutableIdentity;
    blueprint: ImmutableBlueprint;
    features: ImmutableFeatures;
    issuance: ImmutableIssuance;
    customRules: Record<string, DynamicRule>;
}

export interface MutableMetadata {
    issuerName: string;
    homepageUrl?: string;
    documentationUrl?: string;
    keywords: string[];
}

export interface MutableAppConfig {
    defaultValidityDuration?: string;
}

export interface LocalizedStandardText {
    description: string;
    footnote?: string;
    collateralDescription?: string;
    unitSingular?: string;
    unitPlural?: string;
    ruleMessages: Record<string, string>;
}

export interface MutableZone {
    revision: number;
    metadata: MutableMetadata;
    appConfig: MutableAppConfig;
    i18n: Record<string, LocalizedStandardText>;
}

export interface SignatureBlock {
    signature: string;
}

export interface VoucherStandardDefinition {
    immutable: ImmutableZone;
    mutable: MutableZone;
    signature?: SignatureBlock;
}

export interface NominalValueData {
    unit: string;
    amount: string;
    abbreviation?: string;
    description?: string;
}

export interface CollateralData {
    unit: string;
    amount: string;
    abbreviation?: string;
    description?: string;
    collateralType?: string;
    redeemCondition?: string;
}

export interface AssetClassSummary {
    standardUuid: string;
    isTestVoucher: boolean;
    displayStandardName: string;
    displayCurrency: string;
}

export interface VoucherSignature {
    voucherId: string;
    signatureId: string;
    signerId: string;
    signature: string;
    signatureTime: string;
    role: string;
    statement?: string | null;
    details?: PublicProfile;
}

export interface ExpectedL2Committee {
    lockPubs: string[];
    threshold: number;
    source: string;
}

export interface NewVoucherData {
    validityDuration: string | null;
    nonRedeemableTestVoucher: boolean;
    nominalValue: {
        amount: string;
        unit: string;
    };
    collateral: CollateralData;
    creator: Omit<CreatorData, 'address'> & { address?: Address };
    layer2Anchor?: string | null;
    allowOfflineOnly?: boolean;
    expectedCommittee?: ExpectedL2Committee | null;
    forceReprobe?: boolean;
    explicitOfflineOnly?: boolean;
    requiredSignatures?: Record<string, number>;
    cosignerDids?: string[];
}

export interface TransactionHistoryEntry {
    tId: string;
    tType: string;
    tTime: string;
    senderId?: string | null;
    recipientId: string;
    amount: string;
}

export interface Voucher {
    voucherStandard: VoucherStandardData;
    voucherId: string;
    voucherNonce: string;
    creationDate: string;
    validUntil?: string;
    nonRedeemableTestVoucher: boolean;
    nominalValue: NominalValueData;
    collateral?: CollateralData;
    creator: PublicProfile;
    signatures: VoucherSignature[];
    transactions: TransactionHistoryEntry[];
    layer2Anchor?: string | null;
    requiredSignatures?: Record<string, number>;
}

export interface VoucherDetails {
    localInstanceId: string;
    status: VoucherStatus;
    currentAmount?: string;
    voucher: Voucher;
    displayCurrency: string;
    displayStandardName: string;
    isTestVoucher: boolean;
    trust?: VoucherTrustDto;
    reducedGuarantorProtection?: boolean;
    isExpired?: boolean;
    expiredDays?: number;
    pastL2Retention?: boolean;
    canCourtesyRedeem?: boolean;
    manifestRevision?: number | null;
    anchorManifestJson?: string;
    anchorDelegationsJson?: string;
}

export interface CreatorCurrencyBalance {
    standardUuid: string;
    unit: string;
    abbreviation?: string | null;
    isTestVoucher: boolean;
    activeAmount: string;
    expiredAmount: string;
    activeCount: number;
    expiredCount: number;
}

export interface CreatorBalanceSummary {
    creatorDid: string;
    balances: CreatorCurrencyBalance[];
}

export interface SignatureImpact {
    isAllowedRole: boolean;
    maxSignaturesReached?: boolean;
    alreadySigned?: boolean;
    fatalConflicts: string[];
    resolvedRules: string[];
    gentleHints: string[];
}

export type L2VerdictState = 'final' | 'provisional' | 'yellow' | 'conflict' | 'offline' | 'offline_only' | 'unverified';

export interface L2QuorumInfo {
    status: L2VerdictState;
    shardId?: number;
    signerCount?: number;
    activeNodesCount?: number;
    details?: string;
}

export interface VoucherL2StatusDto {
    status: "offline_only" | "no_servers" | "offline" | "inconclusive" | "unspent" | "spent" | "conflict";
    archived: boolean;
    successorTId?: string;
    reducedGuarantorProtection?: boolean;
    manifestRevision?: number | null;
}

export type EndorsementStatus = "active" | "draft" | "expiredOrSettled";
export type EndorsementDirection = "given" | "received";
export type RoleCategory = "liability" | "authorization" | "verification" | "custody" | "custom";

export interface EndorsementVoucherEntry {
    localInstanceId: string;
    voucherId: string;
    direction: EndorsementDirection;
    status: EndorsementStatus;
    role: string;
    nominalAmount: string;
    validUntil: string;
    signatureTime?: string | null;
    statement?: string | null;
    counterpartyDid: string;
    counterpartyName?: string | null;
    isFullyRedeemed: boolean;
    isQuarantined?: boolean;
}

export interface EndorsementCounterpartySummary {
    counterpartyKeyHex: string;
    counterpartyDid: string;
    counterpartyName?: string | null;
    givenActiveAmount: string;
    givenActiveCount: number;
    receivedActiveAmount: string;
    receivedActiveCount: number;
    netActiveBalance: string;
    givenAllAmount: string;
    givenAllCount: number;
    receivedAllAmount: string;
    receivedAllCount: number;
    netAllBalance: string;
    draftCount: number;
    earliestActiveValidUntil?: string | null;
    latestActiveValidUntil?: string | null;
    entries: EndorsementVoucherEntry[];
}

export interface EndorsementGroup {
    standardUuid: string;
    displayStandardName: string;
    displayCurrency: string;
    isTestVoucher: boolean;
    role: string;
    roleCategory: RoleCategory;
    carriesLiability: boolean;
    givenActiveTotal: string;
    givenActiveCount: number;
    receivedActiveTotal: string;
    receivedActiveCount: number;
    givenAllTotal: string;
    givenAllCount: number;
    receivedAllTotal: string;
    receivedAllCount: number;
    draftCount: number;
    counterparties: EndorsementCounterpartySummary[];
    allEntries: EndorsementVoucherEntry[];
}

export interface EndorsementOverview {
    groups: EndorsementGroup[];
    ownIncompleteDraftsCount: number;
}

