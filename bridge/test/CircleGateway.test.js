const { expect } = require("chai");
const { ethers } = require("hardhat");

describe("Circle CCTP ArkheRoyaltyGateway", function () {
    const SOLANA_DOMAIN = 5;
    const EVM_DOMAIN = 0;
    const WORK_ID = ethers.keccak256(ethers.toUtf8Bytes("arkhe:work:001"));
    const PROVENANCE_HASH = ethers.keccak256(
        ethers.toUtf8Bytes("arkhe:provenance:blake3:001"),
    );
    const SPLITS_HASH = ethers.keccak256(
        ethers.toUtf8Bytes("arkhe:splits:001"),
    );
    const ARKHE_CCTP_HOOK_TAG = ethers.keccak256(
        ethers.toUtf8Bytes("ARKHE_CCTP_HOOK_V1"),
    );
    const MINT_RECIPIENT = ethers.zeroPadValue(
        "0x1111111111111111111111111111111111111111",
        32,
    );
    const DEST_CALLER = ethers.zeroPadValue(
        "0x2222222222222222222222222222222222222222",
        32,
    );
    const TRUSTED_REMOTE_GATEWAY = ethers.zeroPadValue(
        "0x7777777777777777777777777777777777777777",
        32,
    );
    const ATTESTATION = ethers.toUtf8Bytes("circle-iris-valid-attestation-v1");
    const ATTESTATION_HASH = ethers.keccak256(ATTESTATION);
    const ARKHE_HOOK_TAG = ethers.keccak256(
        ethers.toUtf8Bytes("ARKHE_CCTP_PROVENANCE_HOOK_V2"),
    );

    function encodeCctpV2Message({
        sourceDomain,
        destinationDomain = 0,
        sourceNonce,
        recipientAddress,
        amount,
        workId,
        provenanceHash,
        splitsHash = ethers.ZeroHash,
        clientNonce = ethers.ZeroHash,
        hookTag = ARKHE_HOOK_TAG,
    }) {
        const abiCoder = ethers.AbiCoder.defaultAbiCoder();
        const hookData = abiCoder.encode(
            ["bytes32", "bytes32", "bytes32", "bytes32", "bytes32"],
            [hookTag, workId, provenanceHash, splitsHash, clientNonce],
        );

        const header = ethers.solidityPacked(
            [
                "uint32", // version = 1 (CCTP V2)
                "uint32", // sourceDomain
                "uint32", // destinationDomain
                "bytes32", // nonce
                "bytes32", // sender
                "bytes32", // recipient
                "bytes32", // destinationCaller
                "uint32", // minFinalityThreshold
                "uint32", // finalityThresholdExecuted
            ],
            [
                1,
                sourceDomain,
                destinationDomain,
                ethers.zeroPadValue(ethers.toBeHex(sourceNonce), 32),
                ethers.ZeroHash,
                ethers.ZeroHash,
                ethers.ZeroHash,
                0,
                0,
            ],
        );

        const burnBodyHeader = ethers.solidityPacked(
            [
                "uint32", // burn message version = 1
                "bytes32", // burnToken
                "bytes32", // mintRecipient
                "uint256", // amount
                "bytes32", // messageSender
                "uint256", // maxFee
                "uint256", // feeExecuted
                "uint256", // expirationBlock
            ],
            [
                1,
                ethers.ZeroHash,
                ethers.zeroPadValue(recipientAddress, 32),
                amount,
                ethers.ZeroHash,
                0n,
                0n,
                0n,
            ],
        );

        return ethers.concat([header, burnBodyHeader, hookData]);
    }

    function buildCctpV2Message({
        sourceDomain = SOLANA_DOMAIN,
        destinationDomain = EVM_DOMAIN,
        nonce = 1n,
        mintRecipientAddress,
        amount,
        messageSender = TRUSTED_REMOTE_GATEWAY,
        workId = WORK_ID,
        provenanceHash = PROVENANCE_HASH,
        splitsHash = SPLITS_HASH,
        hookTag = ARKHE_CCTP_HOOK_TAG,
    }) {
        const hookData = ethers.AbiCoder.defaultAbiCoder().encode(
            ["bytes32", "bytes32", "bytes32", "bytes32"],
            [hookTag, workId, provenanceHash, splitsHash],
        );
        const burnBody = ethers.solidityPacked(
            [
                "uint32", // burn version = 1
                "bytes32", // burnToken
                "bytes32", // mintRecipient
                "uint256", // amount
                "bytes32", // messageSender (remote gateway)
                "uint256", // maxFee
                "uint256", // feeExecuted
                "uint256", // expirationBlock
                "bytes", // hookData
            ],
            [
                1,
                ethers.ZeroHash,
                ethers.zeroPadValue(mintRecipientAddress, 32),
                amount,
                messageSender,
                0n,
                0n,
                0n,
                hookData,
            ],
        );
        return ethers.solidityPacked(
            [
                "uint32", // message version = 1
                "uint32", // sourceDomain
                "uint32", // destinationDomain
                "bytes32", // nonce
                "bytes32", // sender (TokenMessenger)
                "bytes32", // recipient
                "bytes32", // destinationCaller
                "uint32", // minFinalityThreshold
                "uint32", // finalityThresholdExecuted
                "bytes", // messageBody
            ],
            [
                1,
                sourceDomain,
                destinationDomain,
                ethers.toBeHex(nonce, 32),
                ethers.ZeroHash,
                ethers.ZeroHash,
                ethers.ZeroHash,
                2000,
                2000,
                burnBody,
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
        await gateway
            .connect(admin)
            .setTrustedRemoteGateway(SOLANA_DOMAIN, TRUSTED_REMOTE_GATEWAY);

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

    it("burns USDC via CCTP V2 hook, binds work ID & splits, and mints on completion", async function () {
        const { licensee, relayer, creator, usdc, tokenMessenger, gateway } =
            await deployFixture();

        const splits = [
            { recipient: MINT_RECIPIENT, bps: 8500 },
            { recipient: DEST_CALLER, bps: 1500 },
        ];
        const expectedSplitsHash = ethers.keccak256(
            ethers.AbiCoder.defaultAbiCoder().encode(
                ["tuple(bytes32 recipient, uint16 bps)[]"],
                [splits],
            ),
        );
        const expectedHookData = await gateway.encodeHookData(
            WORK_ID,
            PROVENANCE_HASH,
            expectedSplitsHash,
        );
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
                expectedSplitsHash,
            )
            .and.to.emit(tokenMessenger, "BurnDepositedWithHook")
            .withArgs(
                1n,
                amount,
                SOLANA_DOMAIN,
                MINT_RECIPIENT,
                DEST_CALLER,
                0n,
                2000,
                expectedHookData,
            );

        expect(await tokenMessenger.totalBurned()).to.equal(amount);
        expect(await tokenMessenger.lastHookData()).to.equal(expectedHookData);
        expect(await usdc.balanceOf(licensee.address)).to.equal(7_500_000n);

        const cctpMessage = buildCctpV2Message({
            sourceDomain: SOLANA_DOMAIN,
            nonce: 1n,
            mintRecipientAddress: creator.address,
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

    it("reverts completeRoyaltySettlement when calldata disagrees with cctpMessage or sender is untrusted", async function () {
        const { relayer, creator, gateway } = await deployFixture();
        const amount = 1_500_000n;
        const sourceTxHash = ethers.keccak256(
            ethers.toUtf8Bytes("tx-mismatch"),
        );
        const validMsg = buildCctpV2Message({
            sourceDomain: SOLANA_DOMAIN,
            nonce: 7n,
            mintRecipientAddress: creator.address,
            amount,
        });

        // Mismatched workId
        const wrongWorkId = ethers.keccak256(ethers.toUtf8Bytes("wrong-work"));
        await expect(
            gateway
                .connect(relayer)
                .completeRoyaltySettlement(
                    validMsg,
                    ATTESTATION,
                    wrongWorkId,
                    PROVENANCE_HASH,
                    SOLANA_DOMAIN,
                    7n,
                    sourceTxHash,
                ),
        ).to.be.revertedWithCustomError(gateway, "CctpProvenanceMismatch");

        // Mismatched provenanceHash
        const wrongProv = ethers.keccak256(
            ethers.toUtf8Bytes("wrong-provenance"),
        );
        await expect(
            gateway
                .connect(relayer)
                .completeRoyaltySettlement(
                    validMsg,
                    ATTESTATION,
                    WORK_ID,
                    wrongProv,
                    SOLANA_DOMAIN,
                    7n,
                    sourceTxHash,
                ),
        ).to.be.revertedWithCustomError(gateway, "CctpProvenanceMismatch");

        // Mismatched sourceDomain
        await expect(
            gateway.connect(relayer).completeRoyaltySettlement(
                validMsg,
                ATTESTATION,
                WORK_ID,
                PROVENANCE_HASH,
                6, // Base instead of Solana
                7n,
                sourceTxHash,
            ),
        ).to.be.revertedWithCustomError(gateway, "CctpSourceDomainMismatch");

        // Mismatched sourceNonce
        await expect(
            gateway
                .connect(relayer)
                .completeRoyaltySettlement(
                    validMsg,
                    ATTESTATION,
                    WORK_ID,
                    PROVENANCE_HASH,
                    SOLANA_DOMAIN,
                    99n,
                    sourceTxHash,
                ),
        ).to.be.revertedWithCustomError(gateway, "CctpNonceMismatch");

        // Untrusted remote gateway sender
        const untrustedMsg = buildCctpV2Message({
            sourceDomain: SOLANA_DOMAIN,
            nonce: 8n,
            mintRecipientAddress: creator.address,
            amount,
            messageSender: ethers.zeroPadValue(
                "0x9999999999999999999999999999999999999999",
                32,
            ),
        });
        await expect(
            gateway
                .connect(relayer)
                .completeRoyaltySettlement(
                    untrustedMsg,
                    ATTESTATION,
                    WORK_ID,
                    PROVENANCE_HASH,
                    SOLANA_DOMAIN,
                    8n,
                    sourceTxHash,
                ),
        ).to.be.revertedWithCustomError(gateway, "UntrustedRemoteGateway");

        // Truncated / malformed message
        await expect(
            gateway
                .connect(relayer)
                .completeRoyaltySettlement(
                    "0x1234",
                    ATTESTATION,
                    WORK_ID,
                    PROVENANCE_HASH,
                    SOLANA_DOMAIN,
                    7n,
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

        const cctpMessage = buildCctpV2Message({
            sourceDomain: SOLANA_DOMAIN,
            nonce: 1n,
            mintRecipientAddress: creator.address,
            amount: 1_000_000n,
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
        const cctpMessage = buildCctpV2Message({
            sourceDomain: SOLANA_DOMAIN,
            nonce: 1n,
            mintRecipientAddress: creator.address,
            amount: 1_000_000n,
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
