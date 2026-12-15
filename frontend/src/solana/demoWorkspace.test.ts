import { describe, expect, it } from "vitest";
import { PublicKey } from "@solana/web3.js";
import {
    DEMO_AUTHORITY_ADDRESS,
    DEMO_WORKSPACE_STORAGE_KEY,
    appendDemoRoyaltyActivity,
    appendDemoWork,
    buildUrlWithWorkspaceMode,
    createInitialDemoState,
    parseExplicitWorkspaceModeFromSearch,
    parseWorkspaceModeFromSearch,
    resolveWorkspaceMode,
    toDemoMmrCheckpoint,
    toWorkspaceWorkRecords,
} from "./demoWorkspace";

describe("demoWorkspace isolated offline state", () => {
    it("uses a dedicated localStorage key and valid base58 demo authority", () => {
        expect(DEMO_WORKSPACE_STORAGE_KEY).toBe(
            "arkhe-solana-demo-workspace-v1",
        );
        const pubkey = new PublicKey(DEMO_AUTHORITY_ADDRESS);
        expect(pubkey.toBase58()).toBe(DEMO_AUTHORITY_ADDRESS);
    });

    it("seeds initial demo works, activities, and MMR checkpoint", () => {
        const state = createInitialDemoState(1_700_000_000_000);
        expect(state.works.length).toBe(2);
        expect(state.activities.length).toBe(3);

        const works = toWorkspaceWorkRecords(state.works);
        expect(works[0].title).toBe("Sinfonia Criptográfica #014");
        expect(works[0].isDemo).toBe(true);
        expect(works[0].recordHash.length).toBe(32);

        const checkpoint = toDemoMmrCheckpoint(state);
        expect(checkpoint.root.length).toBe(32);
        expect(checkpoint.leafCount).toBe(40_192n);
    });

    it("appends new local demo works and royalty settlements without mutating previous state", () => {
        const initial = createInitialDemoState(1_700_000_000_000);
        const hash = "ab".repeat(32);

        const {
            nextState: afterWork,
            signature: workSig,
            slot: workSlot,
        } = appendDemoWork(
            initial,
            {
                recordHashHex: hash,
                metadataUri: "ipfs://bafybeidemo123",
                title: "Obra de Teste Local",
            },
            1_700_000_100_000,
        );

        expect(initial.works.length).toBe(2);
        expect(afterWork.works.length).toBe(3);
        expect(afterWork.works[0].signature).toBe(workSig);
        expect(afterWork.works[0].title).toBe("Obra de Teste Local");
        expect(afterWork.checkpointSlot).toBe(workSlot);
        expect(afterWork.activities[0].instruction).toBe("anchorMemo");
        expect(afterWork.activities[0].isDemo).toBe(true);

        const { nextState: afterRoyalty, signature: royaltySig } =
            appendDemoRoyaltyActivity(
                afterWork,
                {
                    summary: "Liquidação local de 0.15 SOL",
                    recordHashHex: hash,
                },
                1_700_000_200_000,
            );

        expect(afterRoyalty.activities.length).toBe(
            afterWork.activities.length + 1,
        );
        expect(afterRoyalty.activities[0].instruction).toBe("settleRoyalty");
        expect(afterRoyalty.activities[0].signature).toBe(royaltySig);
    });

    it("parses workspace mode from URL search query with live as default", () => {
        expect(parseWorkspaceModeFromSearch("")).toBe("live");
        expect(parseWorkspaceModeFromSearch("?sig=abc")).toBe("live");
        expect(parseWorkspaceModeFromSearch("?mode=live")).toBe("live");
        expect(parseWorkspaceModeFromSearch("?mode=invalid")).toBe("live");
        expect(parseWorkspaceModeFromSearch("?mode=demo")).toBe("demo");
        expect(parseWorkspaceModeFromSearch("?sig=abc&mode=demo")).toBe("demo");
    });

    it("builds URLs adding or clearing ?mode=demo while preserving path, other params, and hash", () => {
        expect(
            buildUrlWithWorkspaceMode("http://localhost:5173/creator", "demo"),
        ).toBe("/creator?mode=demo");
        expect(
            buildUrlWithWorkspaceMode(
                "http://localhost:5173/wormgraph?sig=123#top",
                "demo",
            ),
        ).toBe("/wormgraph?sig=123&mode=demo#top");
        expect(
            buildUrlWithWorkspaceMode(
                "http://localhost:5173/creator?mode=demo",
                "live",
            ),
        ).toBe("/creator");
        expect(
            buildUrlWithWorkspaceMode(
                "http://localhost:5173/wormgraph?sig=123&mode=demo#top",
                "live",
            ),
        ).toBe("/wormgraph?sig=123#top");
    });

    it("distinguishes explicit ?mode=demo|live from bare routes and falls back cleanly when sessionStorage is unavailable", () => {
        expect(parseExplicitWorkspaceModeFromSearch("")).toBeNull();
        expect(parseExplicitWorkspaceModeFromSearch("?sig=abc")).toBeNull();
        expect(
            parseExplicitWorkspaceModeFromSearch("?mode=invalid"),
        ).toBeNull();
        expect(parseExplicitWorkspaceModeFromSearch("?mode=demo")).toBe("demo");
        expect(parseExplicitWorkspaceModeFromSearch("?mode=live")).toBe("live");

        // In Node environment (no window.sessionStorage), resolveWorkspaceMode degrades safely to URL params
        expect(resolveWorkspaceMode("")).toBe("live");
        expect(resolveWorkspaceMode("?mode=demo")).toBe("demo");
        expect(resolveWorkspaceMode("?mode=live")).toBe("live");
    });
});
