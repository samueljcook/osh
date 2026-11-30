/**
 * The updates that watcher batches ask for, one field per kind of update. An
 * update of one kind replaces the earlier requests of its kind. A server
 * update also does the work of the client and static updates.
 */
export type DevWork = {
	/**
	 * A Rust source of the server, a Cargo manifest, the Cargo lockfile, or a
	 * file that a `"restart-server"` rule names changed. The update builds and
	 * inspects the server, stops it while it does, and starts it again.
	 */
	readonly serverWork: boolean;
	/**
	 * A client source, or a configuration file of the client project, changed.
	 * The update inspects the client project again and reuses the server's
	 * inspection.
	 */
	readonly clientWork: boolean;
	/**
	 * A file of the public source directory or of the critical CSS changed, or
	 * a `dev.onChange` rule that requests no server restart matched a changed
	 * file. The update captures the static public assets and prepares the critical CSS.
	 */
	readonly staticWork: StaticWork | undefined;
	/**
	 * The Vite configuration, a file that it imports, an env file that Vite
	 * reads, or a file that decides how client modules resolve, such as
	 * `tsconfig.json`, changed. The update restarts Vite, and then prepares the
	 * critical CSS and the document parts with the restarted Vite's plugins.
	 */
	readonly viteRestart: boolean;
};

type StaticWork = {
	/** A matching rule requests `"revalidate-client-data"`. */
	readonly revalidatesClientData: boolean;
	/** A matching rule requests `"hard-browser-reload"`. */
	readonly reloadsBrowser: boolean;
};

export const NO_DEV_WORK: DevWork = {
	serverWork: false,
	clientWork: false,
	staticWork: undefined,
	viteRestart: false,
};

export const SERVER_WORK: DevWork = { ...NO_DEV_WORK, serverWork: true };

/** Static work that asks for neither a revalidation nor a reload. */
export const STATIC_WORK: DevWork = {
	...NO_DEV_WORK,
	staticWork: { revalidatesClientData: false, reloadsBrowser: false },
};

export function testDevWorkRequested(work: DevWork): boolean {
	return (
		work.serverWork ||
		work.clientWork ||
		work.staticWork !== undefined ||
		work.viteRestart
	);
}

/** Merges every requested kind of work. */
export function mergeDevWork({
	left: first,
	right: second,
}: {
	readonly left: DevWork;
	readonly right: DevWork;
}): DevWork {
	return {
		serverWork: first.serverWork || second.serverWork,
		clientWork: first.clientWork || second.clientWork,
		staticWork:
			first.staticWork === undefined && second.staticWork === undefined
				? undefined
				: {
						revalidatesClientData:
							first.staticWork?.revalidatesClientData === true ||
							second.staticWork?.revalidatesClientData === true,
						reloadsBrowser:
							first.staticWork?.reloadsBrowser === true ||
							second.staticWork?.reloadsBrowser === true,
					},
		viteRestart: first.viteRestart || second.viteRestart,
	};
}
