/** Vite registers each candidate before startup. The module server activates it after Vite replaces its server. */
export type UpgradeListeners<L> =
	| { readonly kind: "none" }
	| { readonly kind: "candidate"; readonly candidate: L }
	| { readonly kind: "active"; readonly active: L }
	| {
			readonly kind: "active-and-candidate";
			readonly active: L;
			readonly candidate: L;
	  };

export function registerUpgradeListener<L>(
	current: UpgradeListeners<L>,
	candidate: L,
): UpgradeListeners<L> {
	return current.kind === "active" || current.kind === "active-and-candidate"
		? { kind: "active-and-candidate", active: current.active, candidate }
		: { kind: "candidate", candidate };
}

export function forgetUpgradeListener<L>(
	current: UpgradeListeners<L>,
	listener: L,
): UpgradeListeners<L> {
	switch (current.kind) {
		case "candidate":
			return current.candidate === listener ? { kind: "none" } : current;
		case "active":
			return current.active === listener ? { kind: "none" } : current;
		case "active-and-candidate":
			if (current.active === listener) {
				return { kind: "candidate", candidate: current.candidate };
			}
			return current.candidate === listener
				? { kind: "active", active: current.active }
				: current;
		case "none":
			return current;
	}
}

export function activateUpgradeListener<L>(
	current: UpgradeListeners<L>,
): UpgradeListeners<L> {
	return current.kind === "candidate" ||
		current.kind === "active-and-candidate"
		? { kind: "active", active: current.candidate }
		: current;
}
