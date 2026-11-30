import type { ResourceScope } from "primitives-ts/resource-scopes";
import type { SharedResource } from "primitives-ts/shared-resources";

export type PreparationState =
	| {
			readonly kind: "loading";
			/** The stylesheet that the preparations hold. */
			readonly sharedStylesheet: SharedResource;
			/** The style preload that gives the stylesheet's request its priority. */
			readonly priorityPreload: HTMLLinkElement;
			/** Holds the stylesheet link's `load` and `error` listeners. */
			readonly listeners: ResourceScope;
			readonly resolve: () => void;
	  }
	/** The stylesheet loaded, and it does not apply. */
	| { readonly kind: "loaded"; readonly sharedStylesheet: SharedResource }
	/** The stylesheet failed to load, and its link left the document. */
	| { readonly kind: "failed" }
	| { readonly kind: "applied" }
	/** The last hold was released before a commit applied the stylesheet. */
	| { readonly kind: "removed" };

export type StylesheetEvent = "load" | "error" | "release" | "apply";

export function transitionStylesheet(
	state: PreparationState,
	event: StylesheetEvent,
): PreparationState {
	switch (event) {
		case "load":
			return state.kind === "loading"
				? { kind: "loaded", sharedStylesheet: state.sharedStylesheet }
				: state;
		case "error":
			return state.kind === "loading" ? { kind: "failed" } : state;
		case "release":
			return state.kind === "loading" || state.kind === "loaded"
				? { kind: "removed" }
				: state;
		case "apply":
			return state.kind === "loaded" ? { kind: "applied" } : state;
	}
}
