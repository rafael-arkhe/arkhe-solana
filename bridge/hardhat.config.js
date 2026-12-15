const path = require("path");
const { subtask } = require("hardhat/config");
const {
    TASK_COMPILE_SOLIDITY_GET_SOURCE_PATHS,
} = require("hardhat/builtin-tasks/task-names");
require("@nomicfoundation/hardhat-ethers");
require("@nomicfoundation/hardhat-chai-matchers");

subtask(TASK_COMPILE_SOLIDITY_GET_SOURCE_PATHS).setAction(
    async (_, { config }) => {
        const root = config.paths.root;
        return [
            path.join(root, "circle-gateway/contracts/ArkheRoyaltyGateway.sol"),
            path.join(root, "wormhole-ntt/contracts/ArkheRoyaltyGateway.sol"),
            path.join(root, "mocks/BridgeMocks.sol"),
        ];
    },
);

/** @type import('hardhat/config').HardhatUserConfig */
module.exports = {
    solidity: {
        version: "0.8.28",
        settings: {
            optimizer: {
                enabled: true,
                runs: 200,
            },
            evmVersion: "cancun",
        },
    },
    paths: {
        sources: "./contracts-unused",
        tests: "./test",
        cache: "./cache",
        artifacts: "./artifacts",
    },
};
