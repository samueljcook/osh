import type { Frame } from "../adapter-api.js";

/*
The renderer-neutral part of every adapter's outlet chain: which error
component renders a failure at a position, and the depth at which the
destination exists in the DOM.

A failure renders at its own position: the position's error component is its
parent's `childErrorComponent`, or the application's `defaultErrorComponent`
when the parent defines none. Selection never looks further up the tree, so
everything that succeeded above the failure stays visible, and every view can
have error components specific to it. An error component that itself throws
falls back to the default component at the same position; only a throwing
default component reaches the position above.
*/

/**
 * A position's error components: the component that renders a failure at the
 * position, and the default component that renders a failure of that
 * component, which is undefined when the position's component is the default
 * component itself.
 */
export function selectErrorComponents<ErrorComponent>(input: {
	readonly frame: Frame;
	readonly defaultErrorComponent: ErrorComponent;
	readonly positionIndex: number;
}): {
	readonly positionErrorComponent: ErrorComponent;
	readonly fallbackErrorComponent: ErrorComponent | undefined;
} {
	const parent = input.frame.entries[input.positionIndex - 1];
	const childErrorComponent = parent?.view?.childErrorComponent as
		| ErrorComponent
		| undefined;
	return childErrorComponent === undefined ||
		childErrorComponent === input.defaultErrorComponent
		? {
				positionErrorComponent: input.defaultErrorComponent,
				fallbackErrorComponent: undefined,
			}
		: {
				positionErrorComponent: childErrorComponent,
				fallbackErrorComponent: input.defaultErrorComponent,
			};
}

/**
 * The depth at which the destination exists in the DOM once it has rendered:
 * the failing position, or the last entry.
 */
export function getDestinationDepth(frame: Frame): number {
	return Math.max(0, frame.error?.positionIndex ?? frame.entries.length - 1);
}
