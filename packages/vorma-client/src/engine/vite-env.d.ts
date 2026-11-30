/** Vite supplies the application mode and replaces it during browser builds. */
declare global {
	interface ImportMetaEnv {
		readonly MODE: string;
	}

	interface ImportMeta {
		readonly env: ImportMetaEnv;
	}
}

export {};
