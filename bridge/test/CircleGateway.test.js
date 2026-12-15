const { expect } = require("chai");
const { ethers } = require("hardhat");

describe("Circle CCTP ArkheRoyaltyGateway", function () {
    const SOLANA_DOMAIN = 5;
    const ETHEREUM_DOMAIN = 0;
    const WORK_ID = ethers.keccak256(ethers.toUtf8Bytes("arkhe:work:001"));
    const PROVENANCE_HASH = ethers.keccak256(
        ethers.toUtf8Bytes("arkhe:provenance:blake3:001"),
    );
    const MINT_RECIPIENT = ethers.zeroPadValue(
        "0x1111111111111111111111111111111111111111",
        32,
    );
    const DEST_CALLER = ethers.zeroPadValue(
        "0x2222222222222222222222222222222222222222",
        32,
    );
    const ATTESTATION = ethers.toUtf8Bytes("circle-iris-valid-attestation-v1");
    const ATTESTATION_HASH = ethers.keccak256(ATTESTATION);
    const ARKHE_CCTP_HOOK_TAG = ethers.keccak256(
        ethers.toUtf8Bytes("ARKHE_CCTP_HOOK_V2"),
    );

    function encodeCctpV2Message({
        version = 1,
        sourceDomain = SOLANA_DOMAIN,
        destinationDomain = ETHEREUM_DOMAIN,
        nonce = 1n,
        sender = MINT_RECIPIENT,
        recipient = DEST_CALLER,
        destinationCaller = ethers.ZeroHash,
        minFinalityThreshold = 0,
        finalityThresholdExecuted = 0,
        burnVersion = 1,
        burnToken = ethers.ZeroHash,
        mintRecipient,
        amount,
        messageSender = MINT_RECIPIENT,
        maxFee = 0n,
        feeExecuted = 0n,
        expirationBlock = 0n,
        hookTag = ARKHE_CCTP_HOOK_TAG,
        workId = WORK_ID,
        provenanceHash = PROVENANCE_HASH,
        splitsHash = ethers.keccak256(ethers.toUtf8Bytes("splits-001")),
    }) {
        const hookData = ethers.AbiCoder.defaultAbiCoder().encode(
            ["bytes32", "bytes32", "bytes32", "bytes32"],
            [hookTag, workId, provenanceHash, splitsHash],
        );
        const mintRecipientBytes32 =
            mintRecipient.length === 66
                ? mintRecipient
                : ethers.zeroPadValue(mintRecipient, 32);

        return ethers.solidityPacked(
            [
                "uint32",
                "uint32",
                "uint32",
                "bytes32",
                "bytes32",
                "bytes32",
                "bytes32",
                "uint32",
                "uint32",
                "uint32",
                "bytes32",
                "bytes32",
                "uint256",
                "bytes32",
                "uint256",
                "uint256",
                "uint256",
                "bytes",
            ],
            [
                version,
                sourceDomain,
                destinationDomain,
                ethers.zeroPadValue(ethers.toBeHex(nonce), 32),
                sender,
                recipient,
                destinationCaller,
                minFinalityThreshold,
                finalityThresholdExecuted,
                burnVersion,
                burnToken,
                mintRecipientBytes32,
                amount,
                messageSender,
                maxFee,
                feeExecuted,
                expirationBlock,
                hookData,
            ],
        );
    }

    async function deployFixture() {
        const [admin, licensee, relayer, unauthorized, creator] =
            await ethers.getSigners();

        const MockERC20 = await ethers.getContractFactory("MockERC20");
        const usdc = await MockERC20.deploy("USD Coin", "USDC", 6);

        const MockTokenMessenger =
            await ethers.getContractFactory("MockTokenMessenger");
        const tokenMessenger = await MockTokenMessenger.deploy();

        const MockMessageTransmitter = await ethers.getContractFactory(
            "MockMessageTransmitter",
        );
        const messageTransmitter = await MockMessageTransmitter.deploy(
            await usdc.getAddress(),
            ATTESTATION_HASH,
        );

        const Gateway = await ethers.getContractFactory(
            "circle-gateway/contracts/ArkheRoyaltyGateway.sol:ArkheRoyaltyGateway",
        );
        const gateway = await Gateway.deploy(
            admin.address,
            await usdc.getAddress(),
            await tokenMessenger.getAddress(),
            await messageTransmitter.getAddress(),
        );

        const RELAYER_ROLE = await gateway.RELAYER_ROLE();
        await gateway.connect(admin).grantRole(RELAYER_ROLE, relayer.address);

        await usdc.mint(licensee.address, 10_000_000n);
        await usdc
            .connect(licensee)
            .approve(await gateway.getAddress(), 10_000_000n);

        return {
            admin,
            licensee,
            relayer,
            unauthorized,
            creator,
            usdc,
            tokenMessenger,
            messageTransmitter,
            gateway,
        };
    }

    it("burns USDC via CCTP, binds work ID & splits, and mints on completion", async function () {
        const { licensee, relayer, creator, usdc, tokenMessenger, gateway } =
            await deployFixture();

        const splits = [
            { recipient: MINT_RECIPIENT, bps: 8500 },
            { recipient: DEST_CALLER, bps: 1500 },
        ];
        const clientNonce = ethers.keccak256(ethers.toUtf8Bytes("nonce-001"));
        const amount = 2_500_000n;

        await expect(
            gateway
                .connect(licensee)
                .settleRoyaltyViaCCTP(
                    WORK_ID,
                    PROVENANCE_HASH,
                    amount,
                    SOLANA_DOMAIN,
                    MINT_RECIPIENT,
                    DEST_CALLER,
                    splits,
                    clientNonce,
                ),
        )
            .to.emit(gateway, "RoyaltySettledViaCCTP")
            .withArgs(
                await gateway.computeSettlementId(
                    (await ethers.provider.getNetwork()).chainId,
                    licensee.address,
                    WORK_ID,
                    PROVENANCE_HASH,
                    amount,
                    SOLANA_DOMAIN,
                    MINT_RECIPIENT,
                    clientNonce,
                ),
                WORK_ID,
                PROVENANCE_HASH,
                licensee.address,
                amount,
                SOLANA_DOMAIN,
                MINT_RECIPIENT,
                DEST_CALLER,
                1n,
                ethers.keccak256(
                    ethers.AbiCoder.defaultAbiCoder().encode(
                        ["tuple(bytes32 recipient, uint16 bps)[]"],
                        [splits],
                    ),
                ),
            );

        expect(await tokenMessenger.totalBurned()).to.equal(amount);
        expect(await usdc.balanceOf(licensee.address)).to.equal(7_500_000n);

        const expectedSplitsHash = ethers.keccak256(
            ethers.AbiCoder.defaultAbiCoder().encode(
                ["tuple(bytes32 recipient, uint16 bps)[]"],
                [splits],
            ),
        );
        const expectedHookData = await gateway.encodeCctpHookData(
            WORK_ID,
            PROVENANCE_HASH,
            expectedSplitsHash,
        );
        expect(await tokenMessenger.lastHookData()).to.equal(expectedHookData);

        const cctpMessage = encodeCctpV2Message({
            sourceDomain: SOLANA_DOMAIN,
            nonce: 1n,
            mintRecipient: creator.address,
            amount,
            workId: WORK_ID,
            provenanceHash: PROVENANCE_HASH,
            splitsHash: expectedSplitsHash,
        });
        const sourceTxHash = ethers.keccak256(ethers.toUtf8Bytes("evm-tx-001"));

        await expect(
            gateway
                .connect(relayer)
                .completeRoyaltySettlement(
                    cctpMessage,
                    ATTESTATION,
                    WORK_ID,
                    PROVENANCE_HASH,
                    SOLANA_DOMAIN,
                    1n,
                    sourceTxHash,
                ),
        ).to.emit(gateway, "RoyaltySettlementCompleted");

        expect(await usdc.balanceOf(creator.address)).to.equal(amount);
    });

    it("rejects tampered calldata metadata and malformed CCTP V2 messages on completion", async function () {
        const { relayer, creator, gateway } = await deployFixture();
        const amount = 1_500_000n;
        const sourceTxHash = ethers.keccak256(
            ethers.toUtf8Bytes("evm-tx-tamper"),
        );

        const validMessage = encodeCctpV2Message({
            sourceDomain: SOLANA_DOMAIN,
            nonce: 42n,
            mintRecipient: creator.address,
            amount,
            workId: WORK_ID,
            provenanceHash: PROVENANCE_HASH,
        });

        // Tampered workId in calldata must revert
        const tamperedWorkId = ethers.keccak256(
            ethers.toUtf8Bytes("arkhe:work:tampered"),
        );
        await expect(
            gateway
                .connect(relayer)
                .completeRoyaltySettlement(
                    validMessage,
                    ATTESTATION,
                    tamperedWorkId,
                    PROVENANCE_HASH,
                    SOLANA_DOMAIN,
                    42n,
                    sourceTxHash,
                ),
        ).to.be.revertedWithCustomError(gateway, "ProvenanceMetadataMismatch");

        // Tampered provenanceHash in calldata must revert
        const tamperedProv = ethers.keccak256(
            ethers.toUtf8Bytes("arkhe:provenance:tampered"),
        );
        await expect(
            gateway
                .connect(relayer)
                .completeRoyaltySettlement(
                    validMessage,
                    ATTESTATION,
                    WORK_ID,
                    tamperedProv,
                    SOLANA_DOMAIN,
                    42n,
                    sourceTxHash,
                ),
        ).to.be.revertedWithCustomError(gateway, "ProvenanceMetadataMismatch");

        // Tampered sourceDomain in calldata must revert
        await expect(
            gateway
                .connect(relayer)
                .completeRoyaltySettlement(
                    validMessage,
                    ATTESTATION,
                    WORK_ID,
                    PROVENANCE_HASH,
                    ETHEREUM_DOMAIN,
                    42n,
                    sourceTxHash,
                ),
        ).to.be.revertedWithCustomError(gateway, "SourceDomainMismatch");

        // Tampered sourceNonce in calldata must revert
        await expect(
            gateway
                .connect(relayer)
                .completeRoyaltySettlement(
                    validMessage,
                    ATTESTATION,
                    WORK_ID,
                    PROVENANCE_HASH,
                    SOLANA_DOMAIN,
                    99n,
                    sourceTxHash,
                ),
        ).to.be.revertedWithCustomError(gateway, "SourceNonceMismatch");

        // Invalid hook tag in cctpMessage must revert
        const badHookTagMessage = encodeCctpV2Message({
            sourceDomain: SOLANA_DOMAIN,
            nonce: 42n,
            mintRecipient: creator.address,
            amount,
            hookTag: ethers.keccak256(ethers.toUtf8Bytes("WRONG_HOOK_TAG")),
        });
        await expect(
            gateway
                .connect(relayer)
                .completeRoyaltySettlement(
                    badHookTagMessage,
                    ATTESTATION,
                    WORK_ID,
                    PROVENANCE_HASH,
                    SOLANA_DOMAIN,
                    42n,
                    sourceTxHash,
                ),
        ).to.be.revertedWithCustomError(gateway, "InvalidCctpHookData");

        // Truncated / malformed message must revert
        const truncatedMessage = ethers.AbiCoder.defaultAbiCoder().encode(
            ["address", "uint256"],
            [creator.address, amount],
        );
        await expect(
            gateway
                .connect(relayer)
                .completeRoyaltySettlement(
                    truncatedMessage,
                    ATTESTATION,
                    WORK_ID,
                    PROVENANCE_HASH,
                    SOLANA_DOMAIN,
                    42n,
                    sourceTxHash,
                ),
        ).to.be.revertedWithCustomError(gateway, "InvalidCctpMessage");
    });

    it("enforces replay protection for duplicate client nonces and inbound receipts", async function () {
        const { licensee, relayer, creator, gateway } = await deployFixture();
        const splits = [{ recipient: MINT_RECIPIENT, bps: 10000 }];
        const clientNonce = ethers.keccak256(
            ethers.toUtf8Bytes("nonce-replay"),
        );

        await gateway
            .connect(licensee)
            .settleRoyaltyViaCCTP(
                WORK_ID,
                PROVENANCE_HASH,
                1_000_000n,
                SOLANA_DOMAIN,
                MINT_RECIPIENT,
                ethers.ZeroHash,
                splits,
                clientNonce,
            );

        await expect(
            gateway
                .connect(licensee)
                .settleRoyaltyViaCCTP(
                    WORK_ID,
                    PROVENANCE_HASH,
                    1_000_000n,
                    SOLANA_DOMAIN,
                    MINT_RECIPIENT,
                    ethers.ZeroHash,
                    splits,
                    clientNonce,
                ),
        ).to.be.revertedWithCustomError(gateway, "DuplicateClientNonce");

        const cctpMessage = encodeCctpV2Message({
            sourceDomain: SOLANA_DOMAIN,
            nonce: 1n,
            mintRecipient: creator.address,
            amount: 1_000_000n,
            workId: WORK_ID,
            provenanceHash: PROVENANCE_HASH,
        });
        const sourceTxHash = ethers.keccak256(ethers.toUtf8Bytes("tx-replay"));

        await gateway
            .connect(relayer)
            .completeRoyaltySettlement(
                cctpMessage,
                ATTESTATION,
                WORK_ID,
                PROVENANCE_HASH,
                SOLANA_DOMAIN,
                1n,
                sourceTxHash,
            );

        await expect(
            gateway
                .connect(relayer)
                .completeRoyaltySettlement(
                    cctpMessage,
                    ATTESTATION,
                    WORK_ID,
                    PROVENANCE_HASH,
                    SOLANA_DOMAIN,
                    1n,
                    sourceTxHash,
                ),
        ).to.be.revertedWithCustomError(gateway, "ReceiptAlreadyProcessed");
    });

    it("rejects unauthorized callers, invalid splits, disallowed domains, and paused state", async function () {
        const { admin, licensee, unauthorized, creator, gateway } =
            await deployFixture();
        const cctpMessage = encodeCctpV2Message({
            sourceDomain: SOLANA_DOMAIN,
            nonce: 1n,
            mintRecipient: creator.address,
            amount: 1_000_000n,
            workId: WORK_ID,
            provenanceHash: PROVENANCE_HASH,
        });

        await expect(
            gateway
                .connect(unauthorized)
                .completeRoyaltySettlement(
                    cctpMessage,
                    ATTESTATION,
                    WORK_ID,
                    PROVENANCE_HASH,
                    SOLANA_DOMAIN,
                    1n,
                    ethers.keccak256(ethers.toUtf8Bytes("tx-unauth")),
                ),
        ).to.be.reverted;

        await expect(
            gateway
                .connect(licensee)
                .settleRoyaltyViaCCTP(
                    WORK_ID,
                    PROVENANCE_HASH,
                    1_000_000n,
                    SOLANA_DOMAIN,
                    MINT_RECIPIENT,
                    ethers.ZeroHash,
                    [{ recipient: MINT_RECIPIENT, bps: 9000 }],
                    ethers.keccak256(ethers.toUtf8Bytes("bad-bps")),
                ),
        ).to.be.revertedWithCustomError(gateway, "InvalidSplitBps");

        await expect(
            gateway
                .connect(licensee)
                .settleRoyaltyViaCCTP(
                    WORK_ID,
                    PROVENANCE_HASH,
                    1_000_000n,
                    99,
                    MINT_RECIPIENT,
                    ethers.ZeroHash,
                    [{ recipient: MINT_RECIPIENT, bps: 10000 }],
                    ethers.keccak256(ethers.toUtf8Bytes("bad-domain")),
                ),
        ).to.be.revertedWithCustomError(gateway, "DestinationDomainNotAllowed");

        await gateway.connect(admin).pause();
        await expect(
            gateway
                .connect(licensee)
                .settleRoyaltyViaCCTP(
                    WORK_ID,
                    PROVENANCE_HASH,
                    1_000_000n,
                    SOLANA_DOMAIN,
                    MINT_RECIPIENT,
                    ethers.ZeroHash,
                    [{ recipient: MINT_RECIPIENT, bps: 10000 }],
                    ethers.keccak256(ethers.toUtf8Bytes("paused")),
                ),
        ).to.be.reverted;
    });
});
