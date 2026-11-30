/** Vite adopts the last configured candidate when it closes the previous server for a restart. */
export type ViteServerState<Server> =
	| {
			readonly kind: "starting";
			readonly initialServer: Server;
	  }
	| {
			readonly kind: "plugin-restarting";
			readonly candidates: ReadonlyArray<Server>;
	  }
	| {
			readonly kind: "vorma-restart-creating";
			readonly candidates: ReadonlyArray<Server>;
			readonly replacedServer: boolean;
	  }
	| { readonly kind: "creating" }
	| { readonly kind: "vorma-restart-replacing" }
	| { readonly kind: "active" }
	| { readonly kind: "closing" }
	| { readonly kind: "closed" };

export function configureViteServer<Server>(
	state: ViteServerState<Server>,
	candidate: Server,
): ViteServerState<Server> {
	switch (state.kind) {
		case "creating":
			return { kind: "starting", initialServer: candidate };
		case "starting":
			return {
				kind: "plugin-restarting",
				candidates: [state.initialServer, candidate],
			};
		case "active":
			return { kind: "plugin-restarting", candidates: [candidate] };
		case "vorma-restart-replacing":
			return {
				kind: "vorma-restart-creating",
				candidates: [candidate],
				replacedServer: true,
			};
		case "plugin-restarting":
		case "vorma-restart-creating":
			return { ...state, candidates: [...state.candidates, candidate] };
		case "closing":
		case "closed":
			return state;
	}
}

/** Transfers ownership of the initial server from startup tracking to the acquired resource. */
export function completeViteStartup<Server>(
	state: ViteServerState<Server>,
): ViteServerState<Server> {
	return state.kind === "starting" ? { kind: "active" } : state;
}

export function beginViteRestart<Server>(
	state: ViteServerState<Server>,
): ViteServerState<Server> | undefined {
	if (state.kind !== "active" && state.kind !== "plugin-restarting") {
		return undefined;
	}
	return {
		kind: "vorma-restart-creating",
		candidates: state.kind === "active" ? [] : state.candidates,
		replacedServer: false,
	};
}

export function replaceViteServer<Server>(state: ViteServerState<Server>) {
	if (
		state.kind !== "vorma-restart-creating" &&
		state.kind !== "plugin-restarting"
	) {
		return undefined;
	}
	const next =
		state.kind === "plugin-restarting"
			? ({ kind: "active" } as const)
			: ({ kind: "vorma-restart-replacing" } as const);
	return { state: next, abandoned: state.candidates.slice(0, -1) };
}

export function getViteCandidates<Server>(
	state: ViteServerState<Server>,
): ReadonlyArray<Server> {
	if (state.kind === "starting") {
		return [state.initialServer];
	}
	return "candidates" in state ? state.candidates : [];
}

export function getViteRestartOutcome<Server>(state: ViteServerState<Server>) {
	if (state.kind === "vorma-restart-replacing") {
		return "completed";
	}
	if (state.kind === "vorma-restart-creating" && state.replacedServer) {
		return "last-pass-failed";
	}
	return "failed";
}
