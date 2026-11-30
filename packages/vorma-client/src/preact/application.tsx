/** @jsxImportSource preact */

import { options, type ComponentType, type JSX } from "preact";
import { callWithResult } from "primitives-ts/results";
import { createClientCore } from "../engine/adapter-api.js";
import type {
	CoreOptions,
	ViewDeclaredErrorOf,
	PageError,
	ViewPattern,
	VormaClient,
} from "../engine/index.js";
import { AdapterProvider, type ErrorComponent } from "./context.js";
import type { DefaultLinkProps } from "./link.js";
import { ViewOutlet } from "./outlet.js";

export type VormaClientOptions = CoreOptions & {
	/**
	 * Vorma calls it once, after the first page commits. It mounts `RootOutlet`
	 * with the renderer and returns a function that unmounts it, which Vorma
	 * calls when the client is disposed.
	 */
	readonly renderFn: (args: {
		readonly RootOutlet: ComponentType;
		readonly rootElement: HTMLElement;
	}) => () => void;
	/**
	 * Renders a failure at a position when the position's parent view has no
	 * `childErrorComponent`, and renders a failed boot.
	 */
	readonly defaultErrorComponent: ComponentType<{
		readonly error: PageError<ViewDeclaredErrorOf<ViewPattern>>;
	}>;
	/** Props that every `Link` starts from; a prop on the link wins. */
	readonly defaultLinkProps?: DefaultLinkProps;
};

/**
 * Runs `apply` and renders every component that `apply` marked for rendering
 * before returning. Preact schedules renders through the public
 * `options.debounceRendering` hook, so the binding queues every scheduled
 * callback while `apply` runs, restores the application's own hook, and drains
 * the queue in FIFO order. A failure of `apply` reaches the caller as a throw,
 * as the engine's renderer binding expects from a renderer's flush.
 */
export function flushPreactRender(apply: () => void): void {
	const scheduledQueue: Array<() => void> = [];
	// Preact declares the hook as a method; the binding keeps the application's
	// own function only to put it back unchanged.
	// oxlint-disable-next-line typescript/unbound-method
	const applicationDebounce = options.debounceRendering;
	options.debounceRendering = (render) => {
		scheduledQueue.push(render);
	};
	const applied = callWithResult(apply);
	if (applicationDebounce === undefined) {
		delete options.debounceRendering;
	} else {
		options.debounceRendering = applicationDebounce;
	}
	while (scheduledQueue.length > 0) {
		const render = scheduledQueue.shift();
		if (render !== undefined) {
			render();
		}
	}
	if (applied.kind === "error") {
		throw applied.error;
	}
}

/**
 * Applications must declare Preact 11 and compile JSX with Preact as its
 * import source. The adapter uses only Preact itself and `preact/hooks`, so
 * it leaves `preact/compat` and its React compatibility behavior out of the
 * application. Use `useLayoutEffect` when cleanup must finish before Vorma
 * releases a departing view's loader resources.
 *
 * Creates the document's Vorma client. Creating it starts nothing and touches
 * no document; `boot()` starts it. A document has one client: while a client
 * that has not been disposed exists, a client that this function creates is
 * not the document's client, its `boot()` fails, and the Vorma functions keep
 * acting on the first client.
 */
export function createVormaClient(options: VormaClientOptions): VormaClient {
	const {
		renderFn,
		defaultErrorComponent,
		defaultLinkProps,
		...coreOptions
	} = options;
	const ctx = {
		defaultErrorComponent: defaultErrorComponent as ErrorComponent,
		defaultLinkProps,
	};
	function RootOutlet(): JSX.Element {
		return (
			<AdapterProvider value={ctx}>
				<ViewOutlet positionIndex={0} />
			</AdapterProvider>
		);
	}
	return createClientCore({
		options: coreOptions,
		renderer: {
			mountRoot: (rootElement) => renderFn({ RootOutlet, rootElement }),
			flushSync: flushPreactRender,
		},
	});
}
