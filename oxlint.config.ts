import { baseOxlintConfig } from "@sjcx/repo-tooling/oxlint";
import { defineConfig } from "oxlint";

export default defineConfig({
	...baseOxlintConfig,
	ignorePatterns: [
		...(baseOxlintConfig.ignorePatterns ?? []),
		"examples/**",
		"**/dist-*/**",
		"**/target/**",
		"**/client/vorma.gen.ts",
		"**/client/vorma.gen.ambient.d.ts",
	],
});
