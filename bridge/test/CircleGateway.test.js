const { expect } = require("chai");
const { ethers } = require("hardhat");

describe("Circle CCTP ArkheRoyaltyGateway", function () {
    const SOLANA_DOMAIN = 5;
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

        const cctpMessage = ethers.AbiCoder.defaultAbiCoder().encode(
            ["address", "uint256"],
            [creator.address, amount],
        );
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

        const cctpMessage = ethers.AbiCoder.defaultAbiCoder().encode(
            ["address", "uint256"],
            [creator.address, 1_000_000n],
        );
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
        const cctpMessage = ethers.AbiCoder.defaultAbiCoder().encode(
            ["address", "uint256"],
            [creator.address, 1_000_000n],
        );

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
