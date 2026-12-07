import type * as Deferred from "effect/Deferred";

export type StylesheetHold = {
	count: number;
};

export type PreparationState =
	| {
			readonly kind: "loading";
			/** Active scope holds keeping this prepared stylesheet in the document. */
			readonly hold: StylesheetHold;
			/** The style preload that gives the stylesheet's request its priority. */
			readonly priorityPreload: HTMLLinkElement;
			/** Removes the stylesheet link's `load` and `error` listeners. */
			readonly removeListenersFn: () => void;
			/** Completes when the stylesheet loads, fails, or loses its last hold. */
			readonly settled: Deferred.Deferred<void>;
	  }
	/** The stylesheet loaded, and it does not apply. */
	| {
			readonly kind: "loaded";
			readonly hold: StylesheetHold;
	  }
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
				? { kind: "loaded", hold: state.hold }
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
