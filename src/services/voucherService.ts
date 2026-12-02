import { invoke } from "@tauri-apps/api/core";
import { afterWalletMutation } from "../sync/syncBridge";
import {
    VoucherSummary,
    VoucherDetails,
    NewVoucherData,
    Voucher,
    TrustStatus,
    AggregatedBalance,
    CreatorBalanceSummary,
    GuarantorAnchorCheckDto,
    ClaimBundleDto,
    PublicProfile,
} from "../types";

export type SigningRequestConfig = 
    | { type: "Cleartext" }
    | { type: "Password"; value: string }
    | { type: "TargetDid"; value: [string, string] };

export interface DetachedSignatureResponseArgs {
    voucher: unknown;
    role: string;
    statement?: string | null;
    signerDetails?: Partial<PublicProfile> | null;
    config: SigningRequestConfig;
    password?: string | null;
    anchorManifestJson?: string | null;
    anchorDelegationsJson?: string | null;
}

export const voucherService = {
    getSummaries: async () => {
        return await invoke<VoucherSummary[]>("get_voucher_summaries");
    },

    getDetails: async (localId: string) => {
        return await invoke<VoucherDetails>("get_voucher_details", { localId });
    },

    create: async (standardTomlContent: string, data: NewVoucherData, password?: string) => {
        const result = await invoke<VoucherDetails>("create_new_voucher", { standardTomlContent, data, password });
        afterWalletMutation(password);
        return result;
    },

    removeSignature: async (localInstanceId: string, signatureId: string, password?: string) => {
        const result = await invoke<void>("remove_voucher_signature", { localInstanceId, signatureId, password });
        afterWalletMutation(password);
        return result;
    },
    evaluateGuarantorAnchorCheck: async (args: {
        voucher: Voucher;
        standardTomlContent: string;
        manifestJson?: string | null;
        anchorDelegationsJson?: string | null;
    }) => {
        return await invoke<GuarantorAnchorCheckDto>("evaluate_guarantor_anchor_check", {
            voucher: args.voucher,
            standardTomlContent: args.standardTomlContent,
            manifestJson: args.manifestJson ?? null,
            anchorDelegationsJson: args.anchorDelegationsJson ?? null,
        });
    },

    createSigningRequest: async (localInstanceId: string, config: SigningRequestConfig, password?: string) => {
        return await invoke<number[]>("create_signing_request_bundle", { 
            localInstanceId, 
            config,
            password,
        });
    },

    openSigningRequest: async (containerBytes: number[], password?: string) => {
        return await invoke<VoucherDetails>("open_voucher_signing_request", { containerBytes, password });
    },

    createDetachedSignatureResponseBundle: async (args: DetachedSignatureResponseArgs) => {
        return await invoke<number[]>("create_detached_signature_response_bundle", {
            voucher: args.voucher,
            role: args.role,
            signerDetails: args.signerDetails ?? null,
            config: args.config,
            password: args.password,
            anchorManifestJson: args.anchorManifestJson ?? null,
            anchorDelegationsJson: args.anchorDelegationsJson ?? null,
            statement: args.statement ?? null,
        });
    },

    getEndorsementOverview: async () => {
        return await invoke<import("../types/voucher").EndorsementOverview>(
            "get_endorsement_overview",
        );
    },

    processAndAttachSignature: async (containerBytes: number[], containerPassword?: string, walletPassword?: string) => {
        const result = await invoke<string>("process_and_attach_signature", { containerBytes, containerPassword, walletPassword });
        afterWalletMutation(walletPassword);
        return result;
    },

    checkReputation: async (offenderId: string) => {
        return await invoke<TrustStatus>("check_reputation", { offenderId });
    },

    getProofId: async (localId: string) => {
        return await invoke<string | null>("get_proof_id_for_voucher", { localId });
    },

    getTotalBalanceByCurrency: async () => {
        return await invoke<AggregatedBalance[]>("get_total_balance_by_currency");
    },

    getCreatorBalances: async () => {
        return await invoke<CreatorBalanceSummary[]>("get_creator_balances");
    },

    getUserId: async () => {
        return await invoke<string>("get_user_id");
    },

    confirmRestoredVoucherUnspent: async (localInstanceId: string, password?: string | null) => {
        const result = await invoke<string>("confirm_restored_voucher_unspent", {
            localInstanceId,
            password: password ?? null,
        });
        afterWalletMutation(password);
        return result;
    },

    createGuarantorClaimBundle: async (args: {
        localInstanceId: string;
        guarantorId: string;
        amount: string;
        standardToml: string;
        notes?: string | null;
        depositToPost?: boolean;
        password?: string | null;
    }) => {
        const result = await invoke<ClaimBundleDto>("create_guarantor_claim_bundle", {
            localInstanceId: args.localInstanceId,
            guarantorId: args.guarantorId,
            amount: args.amount,
            standardToml: args.standardToml,
            notes: args.notes ?? null,
            depositToPost: args.depositToPost ?? false,
            password: args.password ?? null,
        });
        afterWalletMutation(args.password);
        return result;
    },
};
