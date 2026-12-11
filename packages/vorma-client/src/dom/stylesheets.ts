import * as Deferred from "effect/Deferred";
import * as Effect from "effect/Effect";
import * as Result from "effect/Result";
import type * as Scope from "effect/Scope";
import {
	DOCUMENT_PROTOCOL,
	STYLESHEET_LINK_SYMBOLS,
} from "../protocol/contract.ts";
import type { PreparationState, StylesheetEvent } from "./stylesheet-state.ts";
import { transitionStylesheet } from "./stylesheet-state.ts";

/*
Managed stylesheets are the stylesheet bundles that Vorma adds to the document
for the pages that client navigation commits. For each bundle that the document
does not have, a preparation inserts a stylesheet link with a media query that
matches no medium, so that the stylesheet loads and the browser parses it
without applying it. In the same task, the preparation inserts a style preload
for the same URL before the stylesheet link. Chromium gives a stylesheet with a
media query that matches no medium a lower request priority than a style
preload, so the preload starts the request at the priority of a style preload,
and the stylesheet link uses the preload's response. The browser makes one
request for the bundle, also when its response is not cacheable. The
preparation waits for the `load` or `error` event of the stylesheet link
itself, which fires after the browser has parsed the stylesheet or has failed
to load it.

At commit, `applyStylesheets` removes each prepared link's media query in the
synchronous commit section, which also changes the DOM for the destination, so
each parsed stylesheet applies in the same task as that DOM change. A
stylesheet that failed to load does not fail the navigation. Its link leaves
the document when the load fails, the commit applies nothing for it, and the
next preparation of that bundle inserts and waits for a new stylesheet.

A preparation returns the page's stylesheets, and the commit applies exactly
those. Two preparations that share a bundle share its stylesheet, so each
commit reads that stylesheet's own state, also after an earlier commit applied
it or after its load failed.

There is no time limit. A stylesheet request that never settles keeps the
preparation, and therefore the navigation, pending until a newer navigation
supersedes it, as a browser's own document navigation waits for its
stylesheets. A new stylesheet link takes the place that the destination's
bundle order gives it among the managed stylesheets that the document has when
the preparation inserts it. Vorma never moves a managed link, because a moved
stylesheet link loads again. The stylesheets of pages that the user left remain
in the document.
*/

const BUNDLE_ATTR = DOCUMENT_PROTOCOL.attrs.cssBundle;
const PRELOAD_ATTR = DOCUMENT_PROTOCOL.attrs.cssPreload;
const UNAPPLIED_MEDIA = DOCUMENT_PROTOCOL.unappliedMedia;

const LAZY_STYLESHEET_SYMBOL = STYLESHEET_LINK_SYMBOLS.lazyStylesheet;
const APPLY_PREPARED_STYLESHEET_SYMBOL =
	STYLESHEET_LINK_SYMBOLS.applyPreparedStylesheet;

/** Reads the pending stylesheet promise attached by `vorma-build`'s lazy stylesheet loader. */
function readLazyStylesheetPromise(
	link: HTMLLinkElement | null,
): Promise<boolean> | undefined {
	if (link === null) {
		return undefined;
	}
	return Reflect.get(link, LAZY_STYLESHEET_SYMBOL) as
		| Promise<boolean>
		| undefined;
}

/** Attaches the apply callback read by `vorma-build`'s lazy stylesheet loader. */
function attachApplyPreparedStylesheet(
	link: HTMLLinkElement,
	applyFn: () => Promise<boolean>,
): void {
	Reflect.set(link, APPLY_PREPARED_STYLESHEET_SYMBOL, applyFn);
}

type StylesheetPreparation = {
	readonly path: string;
	readonly link: HTMLLinkElement;
	/** Completes when the stylesheet loads, fails, or loses its last hold. */
	readonly settled: Deferred.Deferred<void>;
	/** Promise counterpart for non-Effect callers (lazy stylesheet imports). */
	readonly settledPromise: Promise<void>;
	readonly resolveSettledFn: () => void;
	/** Active holds keeping this prepared stylesheet in the document while loading or loaded. */
	holdCount: number;
	state: PreparationState;
};

/** One stylesheet of a page: one that the document has applied, one that a preparation loads, or one requested under a closed scope. */
type PageStylesheet =
	| { readonly kind: "document"; readonly path: string }
	| {
			readonly kind: "dynamic-import";
			readonly path: string;
			readonly link: HTMLLinkElement;
	  }
	| {
			readonly kind: "prepared";
			readonly preparation: StylesheetPreparation;
	  }
	| { readonly kind: "released"; readonly path: string };

/** The stylesheets of one page, in the page's bundle order, as a commit applies them. */
export type PageStylesheets = ReadonlyArray<PageStylesheet>;

const preparations = new WeakMap<HTMLLinkElement, StylesheetPreparation>();
const lazyStylesheetLoads = new Map<string, Promise<boolean>>();

/** A commit's bundles that the document cannot apply. */
export type UnpreparedStylesheetsError = {
	readonly kind: "unprepared-stylesheets";
	/** The bundles without an applied stylesheet and without a prepared stylesheet that has loaded or failed to load. */
	readonly bundles: ReadonlyArray<string>;
};

type ManagedLinkIndex = {
	readonly applied: Map<string, HTMLLinkElement>;
	readonly preloaded: Map<string, HTMLLinkElement>;
};

function indexManagedLinks(): ManagedLinkIndex {
	const applied = new Map<string, HTMLLinkElement>();
	const preloaded = new Map<string, HTMLLinkElement>();
	for (const link of document.head.querySelectorAll<HTMLLinkElement>(
		"link",
	)) {
		const bundle = link.getAttribute(BUNDLE_ATTR);
		if (bundle !== null && !applied.has(bundle)) {
			applied.set(bundle, link);
		}
		const preload = link.getAttribute(PRELOAD_ATTR);
		if (preload !== null && !preloaded.has(preload)) {
			preloaded.set(preload, link);
		}
	}
	return { applied, preloaded };
}

function findAppliedLink(path: string): HTMLLinkElement | null {
	for (const link of document.head.querySelectorAll<HTMLLinkElement>(
		"link",
	)) {
		if (link.getAttribute(BUNDLE_ATTR) === path) {
			return link;
		}
	}
	return null;
}

/** Reads the stylesheet bundles that the initial document applied. */
export function readDocumentStylesheets(): PageStylesheets {
	return [...document.head.querySelectorAll<HTMLLinkElement>("link")].flatMap(
		(link): PageStylesheets => {
			const bundle = link.getAttribute(BUNDLE_ATTR);
			return bundle === null ? [] : [{ kind: "document", path: bundle }];
		},
	);
}

/** The bundles of a page's stylesheets, in the page's order. */
export function listStylesheetBundles(
	stylesheets: PageStylesheets,
): ReadonlyArray<string> {
	return stylesheets.map((stylesheet) => {
		return stylesheet.kind === "prepared"
			? stylesheet.preparation.path
			: stylesheet.path;
	});
}

function tryAcquireHold(preparation: StylesheetPreparation): boolean {
	const { state } = preparation;
	if (
		(state.kind !== "loading" && state.kind !== "loaded") ||
		preparation.holdCount <= 0
	) {
		return false;
	}
	preparation.holdCount += 1;
	return true;
}

function releaseStylesheetHold(preparation: StylesheetPreparation): void {
	const { state } = preparation;
	if (state.kind !== "loading" && state.kind !== "loaded") {
		return;
	}
	if (preparation.holdCount <= 0) {
		return;
	}
	preparation.holdCount -= 1;
	if (preparation.holdCount === 0) {
		updateStylesheet(preparation, "release");
	}
}

function acquireAdditionalHold(
	preparation: StylesheetPreparation,
): Effect.Effect<boolean, never, Scope.Scope> {
	return Effect.gen(function* () {
		const holdState = { acquired: false, released: false };
		yield* Effect.acquireRelease(
			Effect.sync(() => {
				holdState.acquired = tryAcquireHold(preparation);
			}),
			() => {
				return Effect.sync(() => {
					holdState.released = true;
					if (holdState.acquired) {
						releaseStylesheetHold(preparation);
					}
				});
			},
		);
		return holdState.acquired && !holdState.released;
	});
}

/**
 * Starts managed stylesheet loads inside the surrounding `Scope` and returns
 * the page stylesheets plus an `Effect` that waits for every load or error
 * without applying destination styles. Closing the `Scope` releases each hold,
 * and releasing the last hold removes any stylesheet that was not applied.
 * `ready` stays pending while a stylesheet request is pending, because the
 * wait has no time limit.
 */
export function prepareStylesheets(
	bundles: ReadonlyArray<string>,
): Effect.Effect<
	{
		readonly stylesheets: PageStylesheets;
		readonly ready: Effect.Effect<void>;
	},
	never,
	Scope.Scope
> {
	return Effect.gen(function* () {
		const scope = yield* Effect.scope;
		const order = [...new Set(bundles)];
		const linkIndex = indexManagedLinks();
		const stylesheets: Array<PageStylesheet> = [];
		const waits: Array<Effect.Effect<void>> = [];
		for (const [index, path] of order.entries()) {
			if (linkIndex.applied.has(path)) {
				stylesheets.push({ kind: "document", path });
				continue;
			}
			if (scope.state._tag === "Closed") {
				stylesheets.push({ kind: "released", path });
				continue;
			}
			const loading = linkIndex.preloaded.get(path) ?? null;
			if (loading !== null) {
				const lazyStylesheet =
					lazyStylesheetLoads.get(path) ??
					readLazyStylesheetPromise(loading);
				if (lazyStylesheet !== undefined) {
					stylesheets.push({
						kind: "dynamic-import",
						path,
						link: loading,
					});
					waits.push(
						Effect.tryPromise(() => lazyStylesheet).pipe(
							Effect.ignore,
						),
					);
					continue;
				}
			}
			const preparation = yield* acquireStylesheet({
				order,
				index,
				path,
				linkIndex,
			});
			stylesheets.push({ kind: "prepared", preparation });
			waits.push(Deferred.await(preparation.settled));
		}
		return {
			stylesheets,
			ready:
				waits.length === 0
					? Effect.void
					: waits.length === 1
						? waits[0]!
						: Effect.forEach(waits, (wait) => wait, {
								concurrency: "unbounded",
								discard: true,
							}),
		};
	});
}

/**
 * The place for a new stylesheet of the bundle at `index` of the destination's
 * order: after the nearest earlier bundle that the document has, else before
 * the nearest later one, else at the end of the head. Prefetch order must not
 * determine the cascade order of newly applied bundles, so the destination's
 * order relative to the managed stylesheets that the document already has,
 * applied or prepared, decides the place.
 */
function findInsertionPoint(input: {
	readonly order: ReadonlyArray<string>;
	readonly index: number;
	readonly linkIndex: ManagedLinkIndex;
}): { readonly parent: Node; readonly before: Node | null } {
	function findIndexedLink(bundle: string): HTMLLinkElement | undefined {
		const applied = input.linkIndex.applied.get(bundle);
		if (applied?.parentNode != null) {
			return applied;
		}
		const preloaded = input.linkIndex.preloaded.get(bundle);
		if (preloaded?.parentNode != null) {
			return preloaded;
		}
		return undefined;
	}
	for (let cursor = input.index - 1; cursor >= 0; cursor -= 1) {
		const link = findIndexedLink(input.order[cursor]!);
		if (link?.parentNode != null) {
			return { parent: link.parentNode, before: link.nextSibling };
		}
	}
	for (
		let cursor = input.index + 1;
		cursor < input.order.length;
		cursor += 1
	) {
		const link = findIndexedLink(input.order[cursor]!);
		if (link?.parentNode != null) {
			return { parent: link.parentNode, before: link };
		}
	}
	return { parent: document.head, before: null };
}

/**
 * Acquires a scoped hold on the preparation that loads `path`. If the
 * surrounding `Scope` is already closed, `Effect.acquireRelease` executes the
 * release finalizer immediately and removes the newly inserted links.
 */
function acquireStylesheet(input: {
	readonly order: ReadonlyArray<string>;
	readonly index: number;
	readonly path: string;
	readonly linkIndex: ManagedLinkIndex;
}): Effect.Effect<StylesheetPreparation, never, Scope.Scope> {
	return Effect.gen(function* () {
		const { path, linkIndex } = input;
		const existing = linkIndex.preloaded.get(path);
		const previous =
			existing === undefined ? undefined : preparations.get(existing);
		const previousState = previous?.state;
		if (
			previous !== undefined &&
			(previousState?.kind === "loading" ||
				previousState?.kind === "loaded")
		) {
			const held = yield* acquireAdditionalHold(previous);
			if (held) {
				return previous;
			}
		}
		return yield* Effect.acquireRelease(
			Effect.sync(() => {
				existing?.remove();
				linkIndex.preloaded.delete(path);
				const place = findInsertionPoint(input);
				const priorityPreload = document.createElement("link");
				priorityPreload.rel = "preload";
				priorityPreload.as = "style";
				priorityPreload.href = path;
				const link = document.createElement("link");
				link.rel = "stylesheet";
				link.media = UNAPPLIED_MEDIA;
				link.href = path;
				link.setAttribute(PRELOAD_ATTR, path);
				const settled = Deferred.makeUnsafe<void>();
				const settledResolvers = Promise.withResolvers<void>();
				function handleLoad(): void {
					updateStylesheet(preparation, "load");
				}
				function handleError(): void {
					updateStylesheet(preparation, "error");
				}
				function removeListeners(): void {
					link.removeEventListener("load", handleLoad);
					link.removeEventListener("error", handleError);
				}
				const preparation: StylesheetPreparation = {
					path,
					link,
					settled,
					settledPromise: settledResolvers.promise,
					resolveSettledFn: settledResolvers.resolve,
					holdCount: 1,
					state: {
						kind: "loading",
						priorityPreload,
						removeListenersFn: removeListeners,
					},
				};
				attachApplyPreparedStylesheet(link, async () => {
					const state = preparation.state;
					if (state.kind !== "loading" && state.kind !== "loaded") {
						return state.kind === "applied";
					}
					if (!tryAcquireHold(preparation)) {
						return false;
					}
					try {
						await preparation.settledPromise;
						updateStylesheet(preparation, "apply");
						return preparation.state.kind === "applied";
					} finally {
						releaseStylesheetHold(preparation);
					}
				});
				preparations.set(link, preparation);
				link.addEventListener("load", handleLoad);
				link.addEventListener("error", handleError);
				// The preload starts the request before the stylesheet link asks for the
				// same URL, so the stylesheet link uses the preload's response.
				place.parent.insertBefore(priorityPreload, place.before);
				const inserted = Result.try(() => {
					place.parent.insertBefore(link, place.before);
				});
				if (Result.isFailure(inserted)) {
					removeListeners();
					priorityPreload.remove();
					preparations.delete(link);
					throw inserted.failure;
				}
				linkIndex.preloaded.set(path, link);
				return preparation;
			}),
			(preparation) => {
				return Effect.sync(() => {
					releaseStylesheetHold(preparation);
				});
			},
		);
	});
}

function updateStylesheet(
	preparation: StylesheetPreparation,
	event: StylesheetEvent,
): void {
	const previous = preparation.state;
	const next = transitionStylesheet(previous, event);
	if (next === previous) {
		return;
	}
	preparation.state = next;
	if (previous.kind === "loading") {
		previous.removeListenersFn();
		previous.priorityPreload.remove();
	}
	if (next.kind === "removed" || next.kind === "failed") {
		preparation.link.remove();
	} else if (next.kind === "applied") {
		preparation.link.removeAttribute(PRELOAD_ATTR);
		preparation.link.setAttribute(BUNDLE_ATTR, preparation.path);
		preparation.link.removeAttribute("media");
	}
	if (previous.kind === "loading") {
		Deferred.doneUnsafe(preparation.settled, Effect.void);
		preparation.resolveSettledFn();
	}
}

/** Whether the commit can use the page's stylesheet: applied, loaded, or failed to load. */
function checkSettledStylesheet(stylesheet: PageStylesheet): boolean {
	if (stylesheet.kind === "released") {
		return false;
	}
	if (stylesheet.kind === "dynamic-import") {
		return (
			stylesheet.link.hasAttribute(BUNDLE_ATTR) ||
			!document.head.contains(stylesheet.link)
		);
	}
	if (stylesheet.kind === "document") {
		return findAppliedLink(stylesheet.path) !== null;
	}
	const { state } = stylesheet.preparation;
	return (
		state.kind === "failed" ||
		((state.kind === "loaded" || state.kind === "applied") &&
			document.head.contains(stylesheet.preparation.link))
	);
}

/** Pre-validated stylesheet activation plan that has not yet mutated `<link>` elements. */
export type StylesheetsPlan = {
	readonly stylesheets: PageStylesheets;
};

/**
 * Checks that every stylesheet of a page is applied, loaded, or failed to load
 * without modifying any `<link>` elements in the document.
 */
export function planStylesheets(
	stylesheets: PageStylesheets,
): Result.Result<StylesheetsPlan, UnpreparedStylesheetsError> {
	const unprepared = stylesheets.flatMap((stylesheet) => {
		if (checkSettledStylesheet(stylesheet)) {
			return [];
		}
		return [
			stylesheet.kind === "prepared"
				? stylesheet.preparation.path
				: stylesheet.path,
		];
	});
	if (unprepared.length > 0) {
		return Result.fail({
			kind: "unprepared-stylesheets",
			bundles: unprepared,
		});
	}
	return Result.succeed({ stylesheets });
}

/** Activates every prepared stylesheet in a previously validated plan. */
export function applyStylesheetsPlan(plan: StylesheetsPlan): void {
	for (const stylesheet of plan.stylesheets) {
		if (stylesheet.kind === "prepared") {
			updateStylesheet(stylesheet.preparation, "apply");
		}
	}
}

/**
 * Applies a page's prepared stylesheets in the commit's synchronous section,
 * so that each stylesheet, which the browser has already parsed, applies in
 * the same task as the destination's DOM change. Each stylesheet keeps the
 * place where its preparation inserted it, and a stylesheet that failed to
 * load applies nothing. A stylesheet that is still loading, or one that left
 * the document before the commit, is an error, which names those bundles, and
 * then nothing changes.
 */
export function applyStylesheets(
	stylesheets: PageStylesheets,
): Result.Result<void, UnpreparedStylesheetsError> {
	const planned = planStylesheets(stylesheets);
	if (Result.isFailure(planned)) {
		return Result.fail(planned.failure);
	}
	applyStylesheetsPlan(planned.success);
	return Result.succeed(undefined);
}

/**
 * Loads a dynamic JavaScript module together with its stylesheet bundles
 * through the active `NavigationHost` hook (`globalThis[HOST_HOOKS_SYMBOL]`).
 * Waits for every stylesheet to load or fail before invoking `importModuleFn`,
 * without failing the module import on a stylesheet error.
 */
export function loadStyledModule<Module>(
	moduleUrl: string,
	paths: ReadonlyArray<string>,
	importModuleFn: () => Promise<Module>,
): Promise<Module> {
	let preload: HTMLLinkElement | undefined;
	if (moduleUrl !== "") {
		preload = document.createElement("link");
		preload.rel = "modulepreload";
		preload.href = moduleUrl;
		document.head.append(preload);
	}

	const order = [...new Set(paths)];
	const linkIndex = indexManagedLinks();
	const ready: Array<Promise<boolean>> = [];

	for (const [index, path] of order.entries()) {
		if (linkIndex.applied.has(path)) {
			continue;
		}
		const activeLazy = lazyStylesheetLoads.get(path);
		if (activeLazy !== undefined) {
			ready.push(activeLazy);
			continue;
		}
		const existingPreloaded = linkIndex.preloaded.get(path);
		if (existingPreloaded !== undefined) {
			const fallbackLazy = readLazyStylesheetPromise(existingPreloaded);
			if (fallbackLazy !== undefined) {
				ready.push(fallbackLazy);
				continue;
			}
			const existingPrep = preparations.get(existingPreloaded);
			if (existingPrep !== undefined) {
				ready.push(
					(async () => {
						const state = existingPrep.state;
						if (
							state.kind !== "loading" &&
							state.kind !== "loaded"
						) {
							return state.kind === "applied";
						}
						if (!tryAcquireHold(existingPrep)) {
							return false;
						}
						try {
							await existingPrep.settledPromise;
							updateStylesheet(existingPrep, "apply");
							return existingPrep.state.kind === "applied";
						} finally {
							releaseStylesheetHold(existingPrep);
						}
					})(),
				);
				continue;
			}
		}

		const place = findInsertionPoint({ order, index, linkIndex });
		const link = document.createElement("link");
		link.rel = "stylesheet";
		link.href = path;
		link.setAttribute(PRELOAD_ATTR, path);
		const loaded = new Promise<boolean>((resolve) => {
			link.addEventListener(
				"load",
				() => {
					lazyStylesheetLoads.delete(path);
					link.removeAttribute(PRELOAD_ATTR);
					link.setAttribute(BUNDLE_ATTR, path);
					resolve(true);
				},
				{ once: true },
			);
			link.addEventListener(
				"error",
				() => {
					lazyStylesheetLoads.delete(path);
					link.remove();
					resolve(false);
				},
				{ once: true },
			);
		});
		lazyStylesheetLoads.set(path, loaded);
		place.parent.insertBefore(link, place.before);
		linkIndex.preloaded.set(path, link);
		ready.push(loaded);
	}

	return Promise.allSettled(ready)
		.then(importModuleFn)
		.finally(() => {
			preload?.remove();
		});
}
