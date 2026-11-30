import { invoke } from "@tauri-apps/api/core";
import { VoucherStandardInfo, VoucherStandardDefinition, SignatureImpact, ContainerConfig, PublicProfile } from "../types";
import { APP_EVENTS, emitAppEvent } from "../utils/appEvents";

export interface EvaluateSignatureSuitabilityArgs {
    voucher: unknown;
    role: string;
    standardTomlContent: string;
    signerDetails?: Partial<PublicProfile> | null;
}

export const standardsService = {
    getStandards: async () => {
        return await invoke<VoucherStandardInfo[]>("get_voucher_standards");
    },

    parseStandard: async (tomlContent: string) => {
        return await invoke<VoucherStandardDefinition>("parse_standard_toml", { tomlContent });
    },

    evaluateSignatureSuitability: async (args: EvaluateSignatureSuitabilityArgs) => {
        return await invoke<SignatureImpact>("evaluate_signature_suitability", {
            voucher: args.voucher,
            role: args.role,
            standardTomlContent: args.standardTomlContent,
            signerDetails: args.signerDetails ?? null,
        });
    },

    exportStandard: async (
        standardId: string,
        config: ContainerConfig,
        walletPassword?: string | null,
    ) => {
        return await invoke<number[]>("export_voucher_standard", {
            standardId,
            config,
            walletPassword: walletPassword ?? null,
        });
    },

    inspectStandardFile: async (containerBytes: number[], password?: string | null) => {
        return await invoke<VoucherStandardDefinition>("inspect_voucher_standard_file", { containerBytes, password });
    },

    importStandard: async (
        containerBytes: number[],
        password?: string | null,
        walletPassword?: string | null
    ) => {
        const res = await invoke<string>("import_voucher_standard", {
            containerBytes,
            password,
            walletPassword: walletPassword ?? null,
        });
        emitAppEvent(APP_EVENTS.STANDARDS_UPDATED);
        return res;
    },

    deleteStandard: async (standardId: string, walletPassword?: string | null) => {
        await invoke<void>("delete_voucher_standard", {
            standardId,
            walletPassword: walletPassword ?? null,
        });
        emitAppEvent(APP_EVENTS.STANDARDS_UPDATED);
    }
};


