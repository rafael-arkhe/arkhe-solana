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

    async function deployFixture(initialMode = 0, fundCustody = true) {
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
            initialMode,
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

        // Fund gateway custody for LOCKING mode inbound settlements
        if (fundCustody) {
            await token.mint(await gateway.getAddress(), 10_000_000_000n);
        }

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
        const { sender, nttManager, gateway } = await deployFixture(0);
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

    it("verifies guardian VAA, delivers tokens in LOCKING mode, enforces replay protection, and rejects untrusted emitters or tampered provenance", async function () {
        const { relayer, unauthorized, creator, token, wormhole, gateway } =
            await deployFixture(0, false);
        const amount = 1_000_000_000n;

        const payload = ethers.AbiCoder.defaultAbiCoder().encode(
            ["bytes32", "bytes32", "uint256", "address"],
            [WORK_ID, PROVENANCE_HASH, amount, creator.address],
        );
        const encodedVm = await wormhole.encodeMockVm(
            SOLANA_CHAIN_ID,
            TRUSTED_EMITTER,
            7n,
            payload,
            true,
        );

        // Without gateway liquidity in LOCKING mode, settlement must revert instead of recording a phantom receipt
        await expect(
            gateway
                .connect(relayer)
                .verifyAndCompleteSettlement(
                    encodedVm,
                    WORK_ID,
                    PROVENANCE_HASH,
                ),
        ).to.be.revertedWithCustomError(gateway, "InsufficientGatewayBalance");
        expect(await token.balanceOf(creator.address)).to.equal(0n);

        // Fund gateway liquidity for LOCKING mode release
        await token.mint(await gateway.getAddress(), amount * 2n);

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

        // Valid VAA succeeds and increases recipient token balance by exact amount
        const balanceBefore = await token.balanceOf(creator.address);
        await expect(
            gateway
                .connect(relayer)
                .verifyAndCompleteSettlement(
                    encodedVm,
                    WORK_ID,
                    PROVENANCE_HASH,
                ),
        ).to.emit(gateway, "WormholeRoyaltySettled");
        expect(await token.balanceOf(creator.address)).to.equal(
            balanceBefore + amount,
        );

        expect(await token.balanceOf(creator.address)).to.equal(amount);
        expect(await token.balanceOf(await gateway.getAddress())).to.equal(
            amount,
        );

        // Replay rejected and balance unchanged
        await expect(
            gateway
                .connect(relayer)
                .verifyAndCompleteSettlement(
                    encodedVm,
                    WORK_ID,
                    PROVENANCE_HASH,
                ),
        ).to.be.revertedWithCustomError(gateway, "VaaAlreadyConsumed");
        expect(await token.balanceOf(creator.address)).to.equal(amount);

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

    it("reverts in LOCKING mode when gateway custody balance is insufficient", async function () {
        const { relayer, creator, wormhole, gateway } = await deployFixture();
        const excessiveAmount = 50_000_000_000n;
        const payload = ethers.AbiCoder.defaultAbiCoder().encode(
            ["bytes32", "bytes32", "uint256", "address"],
            [WORK_ID, PROVENANCE_HASH, excessiveAmount, creator.address],
        );
        const encodedVm = await wormhole.encodeMockVm(
            SOLANA_CHAIN_ID,
            TRUSTED_EMITTER,
            20n,
            payload,
            true,
        );

        await expect(
            gateway
                .connect(relayer)
                .verifyAndCompleteSettlement(
                    encodedVm,
                    WORK_ID,
                    PROVENANCE_HASH,
                ),
        ).to.be.revertedWithCustomError(gateway, "InsufficientGatewayBalance");
    });

    it("mints via nttManager in BURNING mode and reverts if token delivery fails or short-delivers", async function () {
        const {
            admin,
            relayer,
            creator,
            token,
            nttManager,
            wormhole,
            gateway,
        } = await deployFixture();
        await gateway.connect(admin).setNttMode(1); // BURNING

        const amount = 2_500_000_000n;
        const payload = ethers.AbiCoder.defaultAbiCoder().encode(
            ["bytes32", "bytes32", "uint256", "address"],
            [WORK_ID, PROVENANCE_HASH, amount, creator.address],
        );

        // Reverts when nttManager inbound transfer fails
        await nttManager.setFailInboundDelivery(true);
        const failVm = await wormhole.encodeMockVm(
            SOLANA_CHAIN_ID,
            TRUSTED_EMITTER,
            30n,
            payload,
            true,
        );
        await expect(
            gateway
                .connect(relayer)
                .verifyAndCompleteSettlement(failVm, WORK_ID, PROVENANCE_HASH),
        ).to.be.revertedWith("MockNttManager: inbound delivery failed");
        await nttManager.setFailInboundDelivery(false);

        // Reverts with TokenDeliveryFailed when nttManager short-delivers
        await nttManager.setInboundShortfall(1n);
        const shortVm = await wormhole.encodeMockVm(
            SOLANA_CHAIN_ID,
            TRUSTED_EMITTER,
            31n,
            payload,
            true,
        );
        await expect(
            gateway
                .connect(relayer)
                .verifyAndCompleteSettlement(shortVm, WORK_ID, PROVENANCE_HASH),
        ).to.be.revertedWithCustomError(gateway, "TokenDeliveryFailed");
        await nttManager.setInboundShortfall(0n);

        // Succeeds and increases creator balance by exact amount
        const balanceBefore = await token.balanceOf(creator.address);
        const okVm = await wormhole.encodeMockVm(
            SOLANA_CHAIN_ID,
            TRUSTED_EMITTER,
            32n,
            payload,
            true,
        );
        await expect(
            gateway
                .connect(relayer)
                .verifyAndCompleteSettlement(okVm, WORK_ID, PROVENANCE_HASH),
        ).to.emit(gateway, "WormholeRoyaltySettled");
        expect(await token.balanceOf(creator.address)).to.equal(
            balanceBefore + amount,
        );
    });
});
