/** `vorma-build` defines `import.meta.env.MODE` and replaces it during browser builds. */
declare global {
	interface ImportMetaEnv {
		readonly MODE: string;
	}

	interface ImportMeta {
		readonly env: ImportMetaEnv;
	}
}

export {};
