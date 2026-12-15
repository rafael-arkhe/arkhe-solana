const fs = require("fs");
const path = require("path");

const exportsList = [
    {
        artifact: path.join(
            __dirname,
            "../artifacts/circle-gateway/contracts/ArkheRoyaltyGateway.sol/ArkheRoyaltyGateway.json",
        ),
        out: path.join(
            __dirname,
            "../circle-gateway/abi/ArkheRoyaltyGateway.abi",
        ),
    },
    {
        artifact: path.join(
            __dirname,
            "../artifacts/wormhole-ntt/contracts/ArkheRoyaltyGateway.sol/ArkheRoyaltyGateway.json",
        ),
        out: path.join(
            __dirname,
            "../wormhole-ntt/abi/ArkheRoyaltyGateway.abi",
        ),
    },
];

for (const entry of exportsList) {
    const artifact = JSON.parse(fs.readFileSync(entry.artifact, "utf8"));
    fs.mkdirSync(path.dirname(entry.out), { recursive: true });
    fs.writeFileSync(
        entry.out,
        JSON.stringify(artifact.abi, null, 2) + "\n",
        "utf8",
    );
    console.log(
        `Exported ${artifact.abi.length} ABI entries -> ${path.relative(process.cwd(), entry.out)}`,
    );
}
