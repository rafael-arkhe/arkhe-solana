const { expect } = require("chai");
const { ethers } = require("hardhat");
const { deployWormholeNttPaused } = require("../scripts/deploy-wormhole-ntt");

describe("Wormhole NTT ArkheRoyaltyGateway", function () {
    const SOLANA_CHAIN_ID = 1;
    const WORK_ID = ethers.keccak256(ethers.toUtf8Bytes("arkhe:work:ntt-001"));
    const PROVENANCE_HASH = ethers.keccak256(
        ethers.toUtf8Bytes("arkhe:provenance:ntt-001"),
    );
    const SOLANA_RECIPIENT = ethers.zeroPadValue(
        "0x3333333333333333333333333333333333333333",
        32,
    );
    const TRUSTED_EMITTER = ethers.zeroPadValue(
        "0x4444444444444444444444444444444444444444",
        32,
    );

    async function deployFixture() {
        const [admin, sender, relayer, unauthorized, creator] =
            await ethers.getSigners();

        const MockERC20 = await ethers.getContractFactory("MockERC20");
        const token = await MockERC20.deploy("Arkhe Royalty Token", "ARKHE", 9);

        const MockNttManager =
            await ethers.getContractFactory("MockNttManager");
        const nttManager = await MockNttManager.deploy(
            await token.getAddress(),
            50_000_000_000n,
        );

        const MockWormholeCore =
            await ethers.getContractFactory("MockWormholeCore");
        const wormhole = await MockWormholeCore.deploy();

        const Gateway = await ethers.getContractFactory(
            "wormhole-ntt/contracts/ArkheRoyaltyGateway.sol:ArkheRoyaltyGateway",
        );
        const gateway = await Gateway.deploy(
            admin.address,
            await token.getAddress(),
            await nttManager.getAddress(),
            await wormhole.getAddress(),
            0, // LOCKING
        );

        const RELAYER_ROLE = await gateway.RELAYER_ROLE();
        await gateway.connect(admin).grantRole(RELAYER_ROLE, relayer.address);
        await gateway
            .connect(admin)
            .setTrustedEmitter(SOLANA_CHAIN_ID, TRUSTED_EMITTER);

        await token.mint(sender.address, 20_000_000_000n);
        await token
            .connect(sender)
            .approve(await gateway.getAddress(), 20_000_000_000n);

        return {
            admin,
            sender,
            relayer,
            unauthorized,
            creator,
            token,
            nttManager,
            wormhole,
            gateway,
        };
    }

    it("bridges royalty tokens via Wormhole NTT with provenance binding", async function () {
        const { sender, nttManager, gateway } = await deployFixture();
        const clientNonce = ethers.keccak256(ethers.toUtf8Bytes("ntt-nonce-1"));
        const amount = 5_000_000_000n;

        await expect(
            gateway
                .connect(sender)
                .bridgeRoyaltyTokens(
                    WORK_ID,
                    PROVENANCE_HASH,
                    amount,
                    SOLANA_CHAIN_ID,
                    SOLANA_RECIPIENT,
                    false,
                    clientNonce,
                ),
        ).to.emit(gateway, "RoyaltyTokensBridged");

        expect(await nttManager.getCurrentOutboundCapacity()).to.equal(
            45_000_000_000n,
        );
    });

    it("verifies guardian VAA, enforces replay protection, and rejects untrusted emitters or tampered provenance", async function () {
        const { relayer, unauthorized, creator, wormhole, gateway } =
            await deployFixture();

        const payload = ethers.AbiCoder.defaultAbiCoder().encode(
            ["bytes32", "bytes32", "uint256", "address"],
            [WORK_ID, PROVENANCE_HASH, 1_000_000_000n, creator.address],
        );
        const encodedVm = await wormhole.encodeMockVm(
            SOLANA_CHAIN_ID,
            TRUSTED_EMITTER,
            7n,
            payload,
            true,
        );

        // Unauthorized caller rejected
        await expect(
            gateway
                .connect(unauthorized)
                .verifyAndCompleteSettlement(
                    encodedVm,
                    WORK_ID,
                    PROVENANCE_HASH,
                ),
        ).to.be.reverted;

        // Provenance mismatch rejected
        const wrongProv = ethers.keccak256(ethers.toUtf8Bytes("tampered"));
        await expect(
            gateway
                .connect(relayer)
                .verifyAndCompleteSettlement(encodedVm, WORK_ID, wrongProv),
        ).to.be.revertedWithCustomError(gateway, "ProvenanceBindingMismatch");

        // Valid VAA succeeds
        await expect(
            gateway
                .connect(relayer)
                .verifyAndCompleteSettlement(
                    encodedVm,
                    WORK_ID,
                    PROVENANCE_HASH,
                ),
        ).to.emit(gateway, "WormholeRoyaltySettled");

        // Replay rejected
        await expect(
            gateway
                .connect(relayer)
                .verifyAndCompleteSettlement(
                    encodedVm,
                    WORK_ID,
                    PROVENANCE_HASH,
                ),
        ).to.be.revertedWithCustomError(gateway, "VaaAlreadyConsumed");

        // Untrusted emitter rejected
        const untrustedVm = await wormhole.encodeMockVm(
            SOLANA_CHAIN_ID,
            ethers.zeroPadValue(
                "0x9999999999999999999999999999999999999999",
                32,
            ),
            8n,
            payload,
            true,
        );
        await expect(
            gateway
                .connect(relayer)
                .verifyAndCompleteSettlement(
                    untrustedVm,
                    WORK_ID,
                    PROVENANCE_HASH,
                ),
        ).to.be.revertedWithCustomError(gateway, "UntrustedEmitter");

        // Invalid guardian quorum rejected
        const invalidQuorumVm = await wormhole.encodeMockVm(
            SOLANA_CHAIN_ID,
            TRUSTED_EMITTER,
            9n,
            payload,
            false,
        );
        await expect(
            gateway
                .connect(relayer)
                .verifyAndCompleteSettlement(
                    invalidQuorumVm,
                    WORK_ID,
                    PROVENANCE_HASH,
                ),
        ).to.be.revertedWithCustomError(gateway, "InvalidVaa");
    });

    it("deploys paused via deployWormholeNttPaused and reverts settlement until Phase 2", async function () {
        const { admin, sender, relayer, creator, token, nttManager, wormhole } =
            await deployFixture();

        const pausedGateway = await deployWormholeNttPaused({
            ethers,
            adminSigner: admin,
            tokenAddress: await token.getAddress(),
            nttManagerAddress: await nttManager.getAddress(),
            wormholeCoreAddress: await wormhole.getAddress(),
            initialMode: 0,
        });

        expect(await pausedGateway.paused()).to.equal(true);

        const RELAYER_ROLE = await pausedGateway.RELAYER_ROLE();
        await pausedGateway
            .connect(admin)
            .grantRole(RELAYER_ROLE, relayer.address);
        await pausedGateway
            .connect(admin)
            .setTrustedEmitter(SOLANA_CHAIN_ID, TRUSTED_EMITTER);

        const payload = ethers.AbiCoder.defaultAbiCoder().encode(
            ["bytes32", "bytes32", "uint256", "address"],
            [WORK_ID, PROVENANCE_HASH, 1_000_000_000n, creator.address],
        );
        const encodedVm = await wormhole.encodeMockVm(
            SOLANA_CHAIN_ID,
            TRUSTED_EMITTER,
            10n,
            payload,
            true,
        );

        await expect(
            pausedGateway
                .connect(relayer)
                .verifyAndCompleteSettlement(
                    encodedVm,
                    WORK_ID,
                    PROVENANCE_HASH,
                ),
        ).to.be.revertedWithCustomError(pausedGateway, "EnforcedPause");

        await token
            .connect(sender)
            .approve(await pausedGateway.getAddress(), 1_000_000_000n);
        await expect(
            pausedGateway
                .connect(sender)
                .bridgeRoyaltyTokens(
                    WORK_ID,
                    PROVENANCE_HASH,
                    1_000_000_000n,
                    SOLANA_CHAIN_ID,
                    SOLANA_RECIPIENT,
                    false,
                    ethers.keccak256(ethers.toUtf8Bytes("paused-ntt-nonce")),
                ),
        ).to.be.revertedWithCustomError(pausedGateway, "EnforcedPause");
    });
});
