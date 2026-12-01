import { baseOxfmtConfig } from "@sjcx/repo-tooling/oxfmt";
import { defineConfig } from "oxfmt";

export default defineConfig({
	...baseOxfmtConfig,
	ignorePatterns: [
		...(baseOxfmtConfig.ignorePatterns ?? []),
		"**/dist-*/**",
		"**/target/**",
		"**/client/vorma.gen.ts",
		"**/client/vorma.gen.ambient.d.ts",
	],
});
