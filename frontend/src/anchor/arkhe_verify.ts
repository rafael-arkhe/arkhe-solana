import idlJson from "./arkhe_verify.json";

export type IdlFieldType =
    | "publicKey"
    | "u64"
    | "u8"
    | "bytes"
    | "string"
    | { array: ["u8", 32] };

export type ArkheVerify = {
    version: "0.1.0";
    name: "arkhe_verify";
    metadata: {
        address: string;
    };
    instructions: Array<{
        name:
            | "initializeCheckpoint"
            | "proposeAuthority"
            | "acceptAuthority"
            | "postMmrRoot"
            | "anchorRecord"
            | "settleRoyalty";
        accounts: Array<{
            name: string;
            isMut: boolean;
            isSigner: boolean;
        }>;
        args: Array<{
            name: string;
            type: IdlFieldType;
        }>;
    }>;
    accounts: Array<{
        name: "MmrRootCheckpoint" | "Work" | "RoyaltyReceipt";
        type: {
            kind: "struct";
            fields: Array<{
                name: string;
                type: IdlFieldType;
            }>;
        };
    }>;
    events: Array<{
        name:
            | "CheckpointInitializedEvent"
            | "AuthorityProposedEvent"
            | "AuthorityAcceptedEvent"
            | "MmrRootPostedEvent"
            | "WorkAnchoredEvent"
            | "RoyaltySettledEvent";
        fields: Array<{
            name: string;
            type: IdlFieldType;
            index: boolean;
        }>;
    }>;
    errors: Array<{
        code: number;
        name: string;
        msg: string;
    }>;
};

export const IDL: ArkheVerify = idlJson as ArkheVerify;

export function formatIdlType(type: IdlFieldType): string {
    if (typeof type === "string") return type;
    return `[${type.array[0]}; ${type.array[1]}]`;
}
