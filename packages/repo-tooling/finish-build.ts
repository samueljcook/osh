import { copyFile } from "node:fs/promises";

await Promise.all(
	["tsconfig.base.json", "tsconfig.package.json"].map((name) => {
		return copyFile(
			new URL(`src/${name}`, import.meta.url),
			new URL(`dist/${name}`, import.meta.url),
		);
	}),
);
