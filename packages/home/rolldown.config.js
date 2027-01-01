// Makes what the hub runs the rules with, and the types that they are checked with. Both are in the repository, so that
// nobody needs Node to build the hub.

import { defineConfig } from "rolldown";
import { dts } from "rolldown-plugin-dts";

const crates = "../../crates";

export default defineConfig([
  {
    input: { home: "src/index.ts", inside: "src/inside.ts" },
    output: { dir: `${crates}/hub-automations/src/made`, chunkFileNames: "shared.js", format: "es" },
  },
  {
    input: { home: "src/index.ts" },
    plugins: [dts({ dtsOnly: true })],
    output: { dir: `${crates}/hub-typescript/src/made`, format: "es" },
  },
]);
