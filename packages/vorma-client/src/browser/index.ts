/**
 * `@vorma/client/browser` provides the browser DOM `NavigationHost`
 * (`createBrowserHost`) backed by `window`, `document`, `history`,
 * `sessionStorage`, managed `<head>` and stylesheet reconciliation, and
 * `globalThis[Symbol.for("@vorma/client/hostHooks")]` runtime hooks.
 * Applications importing this entry must declare `effect` 4.2 or later.
 */

import * as Effect from "effect/Effect";
import * as Result from "effect/Result";
import { onWindowFocus } from "primitives-ts/browser/focus";
import { onDocumentVisibilityChange } from "primitives-ts/browser/visibility";
import {
	applyDocumentAttrsPlan,
	planDocumentAttrs,
} from "../dom/document-attrs.ts";
import { moveFocusAfterScroll } from "../dom/focus.ts";
import { applyHeadPlan, planHead, readDocumentHead } from "../dom/head.ts";
import {
	loadDocument,
	moveHistory,
	readBrowserHistoryEntry,
	recallScroll,
	rememberScroll,
	writeBrowserHistoryEntry,
} from "../dom/history.ts";
import { preloadModules } from "../dom/module-preload.ts";
import { applyScroll, readScrollPosition } from "../dom/scroll.ts";
import type { PageStylesheets } from "../dom/stylesheets.ts";
import {
	applyStylesheetsPlan,
	listStylesheetBundles,
	loadStyledModule,
	planStylesheets,
	prepareStylesheets,
	readDocumentStylesheets,
} from "../dom/stylesheets.ts";
import type {
	HostDocumentPlan,
	HostHistoryEntry,
	HostResidentImmediatePack,
	HostStylesheetSet,
	NavigationHost,
} from "../engine/host.ts";
import { importDynamicModule } from "../engine/modules.ts";
import type { RendererNeutralViewDef } from "../engine/views.ts";
import { DOCUMENT_PROTOCOL, HOST_HOOKS_SYMBOL } from "../protocol/contract.ts";
import { createRandomId } from "../random-id.ts";
import {
	cancelBrowserTraversal,
	checkReturnedToDepartedEntry,
	transitionBrowserHostNavState,
} from "./history-return.ts";
import type {
	BrowserHostNavEvent,
	BrowserHostNavState,
} from "./history-return.ts";

export {
	transitionBrowserHostNavState,
	type BrowserHostNavEvent,
	type BrowserHostNavState,
};

/** Global hooks registered by an active browser `NavigationHost` under `HOST_HOOKS_SYMBOL`. */
export type BrowserHostRuntimeHooks = {
	/** Loads a lazy CSS-bearing view module and coordinates its stylesheet links with Vorma's stylesheet manager. */
	readonly loadStyledModule: typeof loadStyledModule;
	/** Triggers in-place page revalidation from the development live-reload script. */
	readonly onDevRevalidate?: () => void;
	/** Retires stale cached page outputs after the development script swaps plain CSS links. */
	readonly onDevCssLinks?: (
		replacements?: ReadonlyArray<readonly [string, string]>,
	) => void;
};

/** Options accepted by `createBrowserHost`. */
export type BrowserHostOptions = {
	/** Optional explicit mount root element; defaults to `#vorma-root`. */
	readonly rootElement?: HTMLElement;
	/** Optional custom HTTP fetch function; defaults to `globalThis.fetch`. */
	readonly fetchFn?: (request: Request) => Promise<Response>;
	/** Optional custom dynamic module loader; defaults to native `import(url)`. */
	readonly loadModuleFn?: (url: string) => Promise<unknown>;
	/**
	 * Optional resident view resolver consulted before dynamic `import(url)`.
	 * Useful in bundled desktop, mobile, or WebView builds where view modules
	 * are already compiled into the client bundle.
	 */
	readonly resolveResidentView?: (input: {
		readonly pattern: string;
		readonly url: string | null;
	}) => RendererNeutralViewDef | undefined;
	/**
	 * Optional host-supplied resident immediate packs for bundled local routes
	 * (for example in installed Electron or mobile WebView clients). Routes
	 * listed here transition at `t = 0 ms` on cold first visits without waiting
	 * for a server pack payload, while any sibling patterns in `shadowPatterns`
	 * continue falling back to server resolution.
	 */
	readonly residentImmediatePacks?: ReadonlyArray<HostResidentImmediatePack>;
};

const ELEMENT_IDS = DOCUMENT_PROTOCOL.elementIds;

const browserStylesheetsByHandle = new WeakMap<
	HostStylesheetSet,
	PageStylesheets
>();

function wrapBrowserStylesheets(
	stylesheets: PageStylesheets,
): HostStylesheetSet {
	const handle: HostStylesheetSet = {
		bundles: listStylesheetBundles(stylesheets),
	};
	browserStylesheetsByHandle.set(handle, stylesheets);
	return handle;
}

/**
 * Creates a lazy browser `NavigationHost<HTMLElement>`. Calling this function
 * touches no DOM globals until a client boots against it.
 *
 * `@vorma/client/react` and `@vorma/client/effect-ui` call `createBrowserHost`
 * automatically when `options.host` is omitted. Call this directly when wiring
 * a custom renderer through `@vorma/client/adapter` or when customizing
 * `fetchFn`, `resolveResidentView`, or `residentImmediatePacks` on the web.
 */
export function createBrowserHost(
	options?: BrowserHostOptions,
): NavigationHost<HTMLElement> {
	let navState: BrowserHostNavState = { kind: "idle" };

	return {
		resolveMountTarget: (override) => {
			const element =
				override ??
				options?.rootElement ??
				document.getElementById(ELEMENT_IDS.root);
			if (element === null) {
				return Result.fail({
					msg: "The document has no root element.",
					cause: new Error(
						`The document has no element with the id ${ELEMENT_IDS.root}.`,
					),
				});
			}
			return Result.succeed(element);
		},

		readBootstrapData: () => {
			const dataElement = document.getElementById(ELEMENT_IDS.data);
			if (dataElement === null) {
				return {
					kind: "missing",
					msg: "The document has no bootstrap data.",
					cause: new Error(
						`The document has no element with the id ${ELEMENT_IDS.data}.`,
					),
				};
			}
			return {
				kind: "raw-json",
				text: dataElement.textContent ?? "",
				disposeFn: () => {
					dataElement.remove();
				},
			};
		},

		getCurrentHref: () => window.location.href,

		readHistoryEntry: () => readBrowserHistoryEntry(),

		writeHistoryEntry: ({ href, historyState, historyEntry }) => {
			if (historyEntry.kind === "keep") {
				return Result.succeed(historyEntry.entry);
			}
			if (historyEntry.kind === "write") {
				return writeBrowserHistoryEntry({
					href,
					placement: historyEntry.placement,
					userState: historyState,
					entryKey: createRandomId(),
				});
			}
			const read = readBrowserHistoryEntry();
			if (Result.isFailure(read)) {
				return Result.fail(read.failure);
			}
			const entry = read.success;
			if (historyEntry.kind === "boot") {
				return writeBrowserHistoryEntry({
					href: entry.href,
					placement: "replace-in-new-epoch",
					userState: entry.userState,
					entryKey: entry.entryKey ?? createRandomId(),
				});
			}
			return entry.entryKey === undefined
				? writeBrowserHistoryEntry({
						href: entry.href,
						placement: "replace",
						userState: entry.userState,
						entryKey: createRandomId(),
					})
				: Result.succeed<HostHistoryEntry>(entry);
		},

		moveHistory: (delta) => moveHistory(delta),

		cancelTraversal: (traversal) => {
			return cancelBrowserTraversal({
				traversal,
				getStateFn: () => navState,
				setStateFn: (next) => {
					navState = next;
				},
			});
		},

		leaveDocument: ({ load, pendingNav, unsettledTraversal }) => {
			const previousNavState = navState;
			if (pendingNav !== undefined && unsettledTraversal !== undefined) {
				navState = transitionBrowserHostNavState(navState, {
					kind: "leave-document",
					nav: pendingNav,
					unsettledTraversal,
				});
			}
			const left = loadDocument(load);
			if (Result.isFailure(left)) {
				navState = previousNavState;
			}
			return left;
		},

		reloadDocument: () => {
			return Result.try(() => {
				window.location.reload();
			});
		},

		clearPendingHostState: () => {
			navState = transitionBrowserHostNavState(navState, {
				kind: "clear",
			});
		},

		checkReturningHistory: () => navState.kind === "returning-history",

		getLeavingNav: () =>
			navState.kind === "leaving-document" ? navState.nav : undefined,

		getLeavingTraversal: () => {
			return navState.kind === "leaving-document"
				? navState.unsettledTraversal
				: undefined;
		},

		fetch: (request) => {
			return options?.fetchFn !== undefined
				? options.fetchFn(request)
				: globalThis.fetch(request);
		},

		loadModule: (url) => {
			return options?.loadModuleFn !== undefined
				? options.loadModuleFn(url)
				: importDynamicModule(url);
		},

		...(options?.resolveResidentView === undefined
			? {}
			: { resolveResidentView: options.resolveResidentView }),
		...(options?.residentImmediatePacks === undefined
			? {}
			: { residentImmediatePacks: options.residentImmediatePacks }),

		readInitialHead: () => readDocumentHead(),

		readInitialStylesheets: () => {
			return wrapBrowserStylesheets(readDocumentStylesheets());
		},

		prepareStylesheets: (bundles) => {
			return Effect.map(prepareStylesheets(bundles), (prepared) => {
				return {
					stylesheets: wrapBrowserStylesheets(prepared.stylesheets),
					ready: prepared.ready,
				};
			});
		},

		preloadModules: (urls) => {
			preloadModules(urls);
		},

		planDocumentUpdate: ({
			head,
			previousDocumentAttrs,
			nextDocumentAttrs,
			stylesheets,
		}) => {
			const headPlan = planHead(head);
			if (Result.isFailure(headPlan)) {
				return Result.fail(headPlan.failure);
			}
			const attrsPlan = planDocumentAttrs({
				previous: previousDocumentAttrs,
				next: nextDocumentAttrs,
			});
			if (Result.isFailure(attrsPlan)) {
				return Result.fail(attrsPlan.failure);
			}
			const concreteStylesheets =
				browserStylesheetsByHandle.get(stylesheets) ?? [];
			const stylesheetsPlan = planStylesheets(concreteStylesheets);
			if (Result.isFailure(stylesheetsPlan)) {
				return Result.fail(
					new Error(
						`The document has no prepared stylesheet for ${stylesheetsPlan.failure.bundles.map((bundle) => JSON.stringify(bundle)).join(", ")}.`,
						{ cause: stylesheetsPlan.failure },
					),
				);
			}
			const plan: HostDocumentPlan = {
				applyFn: () => {
					const appliedHead = applyHeadPlan(headPlan.success);
					if (Result.isFailure(appliedHead)) {
						return Result.fail(appliedHead.failure);
					}
					const appliedAttrs = applyDocumentAttrsPlan(
						attrsPlan.success,
					);
					if (Result.isFailure(appliedAttrs)) {
						return Result.fail(appliedAttrs.failure);
					}
					// Apply parsed stylesheets synchronously in the same task as DOM updates.
					applyStylesheetsPlan(stylesheetsPlan.success);
					return Result.succeed(undefined);
				},
			};
			return Result.succeed(plan);
		},

		applyDocumentUpdate: (plan) => plan.applyFn(),

		readScrollPosition: () => readScrollPosition(),

		rememberScroll: (key, position) => {
			rememberScroll(key, position);
		},

		recallScroll: (key) => recallScroll(key),

		applyScrollAndFocus: ({ target, moveFocus }) => {
			const applied = applyScroll(target);
			if (Result.isFailure(applied)) {
				return Result.fail(applied.failure);
			}
			if (moveFocus) {
				const focused = moveFocusAfterScroll(applied.success);
				if (Result.isFailure(focused)) {
					return Result.fail(focused.failure);
				}
			}
			return Result.succeed(undefined);
		},

		attachRuntimeHooks: ({ devMode, onDevRevalidate, onDevCssLinks }) => {
			return Effect.acquireRelease(
				Effect.sync(() => {
					const hadPrevious = Reflect.has(
						globalThis,
						HOST_HOOKS_SYMBOL,
					);
					const previous: unknown = Reflect.get(
						globalThis,
						HOST_HOOKS_SYMBOL,
					);
					const hooks: BrowserHostRuntimeHooks = {
						loadStyledModule,
						...(devMode
							? {
									onDevRevalidate,
									onDevCssLinks,
								}
							: {}),
					};
					Reflect.set(globalThis, HOST_HOOKS_SYMBOL, hooks);
					return { hadPrevious, previous, hooks };
				}),
				({ hadPrevious, previous, hooks }) => {
					return Effect.sync(() => {
						if (
							Reflect.get(globalThis, HOST_HOOKS_SYMBOL) !== hooks
						) {
							return;
						}
						if (hadPrevious) {
							Reflect.set(
								globalThis,
								HOST_HOOKS_SYMBOL,
								previous,
							);
						} else {
							Reflect.deleteProperty(
								globalThis,
								HOST_HOOKS_SYMBOL,
							);
						}
					});
				},
			).pipe(Effect.asVoid);
		},

		attachListeners: ({ handlers, enableFocusRevalidation }) => {
			const coreListeners = Effect.acquireRelease(
				Effect.sync(() => {
					function handleBrowserPopstate(): void {
						if (navState.kind === "returning-history") {
							const returning = navState;
							navState = transitionBrowserHostNavState(navState, {
								kind: "clear",
							});
							const position = readBrowserHistoryEntry();
							if (
								Result.isSuccess(position) &&
								checkReturnedToDepartedEntry({
									departed: returning.departed,
									arrived: position.success,
								})
							) {
								if (returning.phase === "awaiting-popstate") {
									handlers.onTraversalReturnSettled();
								}
								return;
							}
						}
						handlers.onTraversal();
					}
					function handleBrowserPageshow(
						event: PageTransitionEvent,
					): void {
						if (event.persisted) {
							handlers.onPageShowPersisted({
								currentHref: window.location.href,
							});
						}
					}
					function handleBrowserPagehide(): void {
						handlers.onPageHide();
					}
					function handleTouchStart(): void {
						handlers.onPointerModalityChange("touch");
					}
					function handlePointerInput(event: PointerEvent): void {
						if (event.pointerType === "touch") {
							handlers.onPointerModalityChange("touch");
						} else if (
							event.pointerType === "mouse" ||
							event.pointerType === "pen"
						) {
							handlers.onPointerModalityChange("other");
						}
					}
					const previousScrollRestoration = history.scrollRestoration;
					history.scrollRestoration = "manual";
					window.addEventListener("popstate", handleBrowserPopstate);
					window.addEventListener("pageshow", handleBrowserPageshow);
					window.addEventListener("pagehide", handleBrowserPagehide);
					window.addEventListener("touchstart", handleTouchStart, {
						passive: true,
					});
					window.addEventListener("pointerdown", handlePointerInput);
					window.addEventListener("pointermove", handlePointerInput);
					return {
						handleBrowserPopstate,
						handleBrowserPageshow,
						handleBrowserPagehide,
						handleTouchStart,
						handlePointerInput,
						previousScrollRestoration,
					};
				}),
				({
					handleBrowserPopstate,
					handleBrowserPageshow,
					handleBrowserPagehide,
					handleTouchStart,
					handlePointerInput,
					previousScrollRestoration,
				}) => {
					return Effect.sync(() => {
						window.removeEventListener(
							"popstate",
							handleBrowserPopstate,
						);
						window.removeEventListener(
							"pageshow",
							handleBrowserPageshow,
						);
						window.removeEventListener(
							"pagehide",
							handleBrowserPagehide,
						);
						window.removeEventListener(
							"touchstart",
							handleTouchStart,
						);
						window.removeEventListener(
							"pointerdown",
							handlePointerInput,
						);
						window.removeEventListener(
							"pointermove",
							handlePointerInput,
						);
						history.scrollRestoration = previousScrollRestoration;
						handlers.onPointerModalityChange("other");
						navState = { kind: "idle" };
					});
				},
			).pipe(Effect.asVoid);

			if (!enableFocusRevalidation) {
				return coreListeners;
			}
			return Effect.all([
				coreListeners,
				onWindowFocus({
					window,
					onFocusFn: handlers.onFocusRevalidate,
					onErrorFn: handlers.onError,
				}),
				onDocumentVisibilityChange({
					document,
					onVisibilityChangeFn: (visibilityState) => {
						if (visibilityState === "visible") {
							handlers.onFocusRevalidate();
						}
					},
					onErrorFn: handlers.onError,
				}),
			]).pipe(Effect.asVoid);
		},

		attachTouchCancelGuard: (onCancelFn) => {
			window.addEventListener("scroll", onCancelFn, {
				passive: true,
				capture: true,
			});
			window.addEventListener("pointercancel", onCancelFn, {
				passive: true,
			});
			window.addEventListener("touchcancel", onCancelFn, {
				passive: true,
			});
			return () => {
				window.removeEventListener("scroll", onCancelFn, {
					capture: true,
				});
				window.removeEventListener("pointercancel", onCancelFn);
				window.removeEventListener("touchcancel", onCancelFn);
			};
		},
	};
}
