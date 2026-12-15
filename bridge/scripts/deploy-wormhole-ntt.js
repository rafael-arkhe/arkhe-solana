const hre = require("hardhat");

/**
 * Deploys the Wormhole NTT ArkheRoyaltyGateway and immediately invokes `pause()`
 * so inbound/outbound Wormhole NTT settlement remains blocked on-chain until
 * the Phase 2 NTT token-delivery audit completes.
 */
async function deployWormholeNttPaused({
    ethers = hre.ethers,
    adminSigner,
    adminAddress,
    tokenAddress,
    nttManagerAddress,
    wormholeCoreAddress,
    initialMode = 0,
}) {
    const admin = adminAddress || (await adminSigner.getAddress());
    const Gateway = await ethers.getContractFactory(
        "wormhole-ntt/contracts/ArkheRoyaltyGateway.sol:ArkheRoyaltyGateway",
        adminSigner,
    );
    const gateway = await Gateway.deploy(
        admin,
        tokenAddress,
        nttManagerAddress,
        wormholeCoreAddress,
        initialMode,
    );
    await gateway.waitForDeployment();

    const pauseTx = await gateway.connect(adminSigner).pause();
    await pauseTx.wait();

    const isPaused = await gateway.paused();
    if (!isPaused) {
        throw new Error(
            "Wormhole NTT gateway failed to enter paused state after deployment",
        );
    }

    return gateway;
}

async function main() {
    const [deployer] = await hre.ethers.getSigners();
    const tokenAddress = process.env.WORMHOLE_ROYALTY_TOKEN;
    const nttManagerAddress = process.env.WORMHOLE_NTT_MANAGER;
    const wormholeCoreAddress = process.env.WORMHOLE_CORE_BRIDGE;
    const initialMode = Number(process.env.WORMHOLE_NTT_MODE || "0");

    if (!tokenAddress || !nttManagerAddress || !wormholeCoreAddress) {
        throw new Error(
            "Missing required env vars: WORMHOLE_ROYALTY_TOKEN, WORMHOLE_NTT_MANAGER, WORMHOLE_CORE_BRIDGE",
        );
    }

    const gateway = await deployWormholeNttPaused({
        adminSigner: deployer,
        tokenAddress,
        nttManagerAddress,
        wormholeCoreAddress,
        initialMode,
    });

    console.log(
        `Deployed Wormhole NTT ArkheRoyaltyGateway at ${await gateway.getAddress()} (paused=${await gateway.paused()})`,
    );
}

if (require.main === module) {
    main().catch((err) => {
        console.error(err);
        process.exit(1);
    });
}

module.exports = { deployWormholeNttPaused };
