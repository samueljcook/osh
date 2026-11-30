import { isAbsolute } from "node:path";
import { transform } from "@solidjs/compiler";
import { build } from "rolldown";
import manifest from "./package.json" with { type: "json" };

const entries = Object.fromEntries(
	Object.values(manifest.exports).map((entry) => {
		const name = entry.import.slice("./dist/".length, -".js".length);
		return [name, `src/${name}.ts`];
	}),
);

await build({
	cwd: import.meta.dirname,
	input: entries,
	platform: "neutral",
	external: (id) => !id.startsWith(".") && !isAbsolute(id),
	transform: { jsx: "react-jsx" },
	plugins: [
		{
			name: "solid-jsx",
			transform: {
				filter: { id: /[\\/]src[\\/]solid[\\/].*\.tsx$/ },
				handler(code, id) {
					const output = transform(code, {
						filename: id,
						generate: "dom",
						hydratable: false,
						dev: false,
					});
					return { code: output.code, map: output.map ?? null };
				},
			},
		},
	],
	output: {
		dir: "dist",
		format: "esm",
		sourcemap: true,
		entryFileNames: "[name].js",
	},
});
