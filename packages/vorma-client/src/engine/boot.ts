import * as Cause from "effect/Cause";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Result from "effect/Result";
import * as Scope from "effect/Scope";
import { getErrorMsg } from "primitives-ts/error-msgs";
import { readDocumentHead } from "../dom/head.ts";
import type { BrowserHistoryEntry } from "../dom/history.ts";
import {
	loadDocument,
	readBrowserHistoryEntry,
	recallScroll,
	rememberScroll,
} from "../dom/history.ts";
import type { ScrollTarget } from "../dom/scroll.ts";
import { readScrollPosition } from "../dom/scroll.ts";
import { readDocumentStylesheets } from "../dom/stylesheets.ts";
import {
	DEV_CONTROLS_PROTOCOL,
	DOCUMENT_PROTOCOL,
} from "../protocol/contract.ts";
import { readBootstrapPayload } from "../protocol/wire.ts";
import { recordBootMetadata, settleBoot } from "./boot-metadata.ts";
import { commitFrame } from "./commit.ts";
import type { ClientCtx } from "./ctx.ts";
import { computeDestinationKey } from "./destination-key.ts";
import { ClientBootError } from "./errors.ts";
import { reportFailure } from "./events.ts";
import { attachPointerModalityTracking } from "./link-intent.ts";
import { handlePageshow, handlePopstate } from "./nav.ts";
import { toBootPageError } from "./page-error.ts";
import { retirePreparationsAndOutputs } from "./prefetch.ts";
import type { PreparationOutcome, PreparedPage } from "./prepare.ts";
import { prepareBootPage, startPreparation } from "./prepare.ts";
import { mountRenderer } from "./renderer-ownership.ts";
import { retainCommittedFrameOutputs } from "./retained-outputs.ts";
import {
	attachRevalidationTriggers,
	checkRevalidationOptions,
	registerRevalidationDemand,
} from "./revalidation.ts";
import { closeScope, MAX_TIMER_MILLIS } from "./runtime.ts";
import { getCoreState } from "./state.ts";
import { readDestination, resolveHttpRedirectUrl } from "./targets.ts";
import { startWorkIndicator } from "./work-indicator.ts";

/*
Boot reads the document that the server rendered, prepares its page from the
bootstrap payload, commits it as the first page, mounts the renderer, and
attaches the browser listeners. The document has an empty root element and no
component HTML, so the client renders every view's component itself and never hydrates.
*/

const ELEMENT_IDS = DOCUMENT_PROTOCOL.elementIds;
const MAX_BOOT_TRAVERSAL_RETRIES = 5;

function checkBootstrapDestinationMatches(input: {
	readonly bootstrapDestinationKey: string | undefined;
	readonly url: URL;
}): Effect.Effect<boolean> {
	if (input.bootstrapDestinationKey === undefined) {
		return Effect.succeed(true);
	}
	return computeDestinationKey(readDestination(input.url)).pipe(
		Effect.map((computed) => {
			return (
				computed !== undefined &&
				computed === input.bootstrapDestinationKey
			);
		}),
	);
}

/** The first page's scroll: the entry's remembered position, else its hash. */
function selectFirstScroll(
	key: string | undefined,
	url: URL,
): ScrollTarget | undefined {
	const remembered = key === undefined ? undefined : recallScroll(key);
	if (remembered !== undefined) {
		return remembered;
	}
	return url.hash === ""
		? undefined
		: { hash: url.hash, scrollToTopIfMissing: false };
}

type BootHooks = {
	/** Closes everything but the mounted root; a failed boot keeps its screen. */
	readonly teardownFn: (input: { readonly unmount: boolean }) => void;
};

export function bootClient(
	ctx: ClientCtx,
	hooks: BootHooks,
): Effect.Effect<void, ClientBootError> {
	return Effect.gen(function* () {
		const root =
			ctx.options.rootElement ??
			document.getElementById(ELEMENT_IDS.root);
		const dataElement = document.getElementById(ELEMENT_IDS.data);
		const url = new URL(window.location.href);

		function readCurrentEntry(): BrowserHistoryEntry | undefined {
			const current = readBrowserHistoryEntry();
			if (Result.isFailure(current)) {
				reportFailure(ctx, "boot", current.failure);
				return undefined;
			}
			return current.success;
		}

		const entry = readCurrentEntry();

		function failBoot(
			cause: unknown,
			msg: string,
		): Effect.Effect<never, ClientBootError> {
			settleBoot(ctx, false);
			if (getCoreState(ctx).lifecycle === "disposed") {
				return Effect.fail(
					new ClientBootError({
						msg: "The client was disposed during boot.",
						cause,
					}),
				);
			}
			reportFailure(ctx, "boot", cause);
			const failedUrl = new URL(window.location.href);
			const failedEntry = readCurrentEntry() ?? entry;
			const prepared: PreparedPage = {
				kind: "prepared",
				destination: readDestination(failedUrl),
				entries: [],
				error: {
					positionIndex: 0,
					pattern: undefined,
					error: toBootPageError(cause),
				},
				head: [],
				documentAttrs: { html: {}, head: {}, body: {} },
				stylesheets: [],
				readSequence: ++ctx.lastSequence,
				generation: ctx.generation,
				preparedAt: ctx.runtime.currentTimeMillis(),
				historyState: failedEntry?.userState,
				records: [],
				serverFailure: undefined,
			};
			// The failed boot's page state is the document's URL, any existing
			// history entry metadata, no matches, and the failure as the page error.
			commitFrame(ctx, {
				prepared,
				href: failedUrl.href,
				historyState: failedEntry?.userState,
				reason: "boot",
				documentUpdate: "skip",
				historyEntry: {
					kind: "keep",
					entry: {
						href: failedUrl.href,
						userState: failedEntry?.userState,
						entryKey: failedEntry?.entryKey,
						position: failedEntry?.position,
						navigationIndex: failedEntry?.navigationIndex,
					},
				},
				scrollIntent: undefined,
				stateFields: { lifecycle: "boot-failed" },
			});
			if (root !== null) {
				const mounted = mountRenderer(ctx, root);
				if (Result.isFailure(mounted)) {
					console.error(
						"Vorma could not show the boot failure.",
						mounted.failure,
					);
				}
			}
			hooks.teardownFn({ unmount: false });
			return Effect.fail(new ClientBootError({ msg, cause }));
		}

		if (root === null) {
			return yield* failBoot(
				new Error(
					`The document has no element with the id ${ELEMENT_IDS.root}.`,
				),
				"The document has no root element.",
			);
		}
		if (dataElement === null) {
			return yield* failBoot(
				new Error(
					`The document has no element with the id ${ELEMENT_IDS.data}.`,
				),
				"The document has no bootstrap data.",
			);
		}
		const parsed = Result.try(
			() => JSON.parse(dataElement.textContent ?? "") as unknown,
		);
		if (Result.isFailure(parsed)) {
			return yield* failBoot(
				parsed.failure,
				"The bootstrap data is not JSON.",
			);
		}
		const payload = readBootstrapPayload(parsed.success);
		if (Result.isFailure(payload)) {
			return yield* failBoot(
				payload.failure,
				"The bootstrap data is not Vorma's.",
			);
		}
		recordBootMetadata(ctx, {
			clientBuildId: payload.success.clientBuildId,
			devMode: payload.success.devMode,
		});
		if (payload.success.devMode) {
			yield* Scope.provide(attachDevModeListeners(ctx), ctx.scope);
		}
		const head = readDocumentHead();
		if (Result.isFailure(head)) {
			return yield* failBoot(head.failure, head.failure.msg);
		}
		const initialStylesheets = readDocumentStylesheets();
		const bootstrapDestinationKey = payload.success.destinationKey;

		let prepared: PreparedPage | undefined;
		let preparedScope: Scope.Closeable | undefined;
		let documentUpdate: "skip" | "apply" = "skip";
		let committedUrl = url;
		let committedEntry = entry;

		for (
			let attempt = 0;
			attempt <= MAX_BOOT_TRAVERSAL_RETRIES;
			attempt += 1
		) {
			const targetUrl = new URL(window.location.href);
			const targetEntry = readCurrentEntry();
			const canUseBootstrapPayload =
				attempt === 0 &&
				(yield* checkBootstrapDestinationMatches({
					bootstrapDestinationKey,
					url: targetUrl,
				}));
			let candidateScope: Scope.Closeable;
			let outcome: PreparationOutcome;
			let candidateDocumentUpdate: "skip" | "apply";

			if (canUseBootstrapPayload) {
				candidateScope = Scope.forkUnsafe(ctx.scope, "sequential");
				candidateDocumentUpdate = "skip";
				outcome = yield* prepareBootPage(ctx, {
					records: payload.success.routes,
					serverFailure: payload.success.failure,
					url: targetUrl,
					historyState: targetEntry?.userState,
					head: head.success,
					documentAttrs: payload.success.documentAttrs,
					stylesheets: initialStylesheets,
					scope: candidateScope,
				});
			} else {
				const preparation = startPreparation(ctx, {
					url: targetUrl,
					requestKind: "nav",
					historyState: targetEntry?.userState,
					mayPrestartLoaders: false,
				});
				candidateScope = preparation.scope;
				candidateDocumentUpdate = "apply";
				outcome = yield* preparation.outcome;
			}

			if (getCoreState(ctx).lifecycle === "disposed") {
				closeScope(candidateScope);
				settleBoot(ctx, false);
				return yield* Effect.fail(
					new ClientBootError({
						msg: "The client was disposed during boot.",
						cause: new Error(
							"The client was disposed during boot.",
						),
					}),
				);
			}
			if (outcome.kind === "redirect") {
				closeScope(candidateScope);
				settleBoot(ctx, false);
				const redirected = resolveHttpRedirectUrl({
					location: outcome.location,
					baseUrl: outcome.baseUrl,
				});
				const loaded = Result.isSuccess(redirected)
					? loadDocument({
							kind: "replace",
							href: redirected.success.href,
						})
					: loadDocument({ kind: "reload" });
				hooks.teardownFn({ unmount: false });
				return yield* Effect.fail(
					new ClientBootError({
						msg: "The page redirected during boot.",
						cause: Result.isFailure(loaded)
							? loaded.failure
							: new Error("The page redirected during boot."),
					}),
				);
			}
			if (outcome.kind === "build-skew" || outcome.kind === "document") {
				closeScope(candidateScope);
				settleBoot(ctx, false);
				const loaded = loadDocument({ kind: "reload" });
				hooks.teardownFn({ unmount: false });
				return yield* Effect.fail(
					new ClientBootError({
						msg: "The document reloaded during boot.",
						cause: Result.isFailure(loaded)
							? loaded.failure
							: new Error("The document reloaded during boot."),
					}),
				);
			}
			if (outcome.kind !== "prepared") {
				closeScope(candidateScope);
				const cause =
					outcome.kind === "failure" ? outcome.cause : outcome;
				return yield* failBoot(
					cause,
					getErrorMsg(cause) ??
						"The first page could not be prepared.",
				);
			}
			// A same-document history traversal during async boot preparation changes
			// window.location.href before popstate listeners attach. Re-prepare the
			// arrived destination instead of committing stale route data under it.
			const latestUrl = new URL(window.location.href);
			if (readDestination(latestUrl) !== readDestination(targetUrl)) {
				closeScope(candidateScope);
				continue;
			}
			prepared = outcome;
			preparedScope = candidateScope;
			documentUpdate = candidateDocumentUpdate;
			committedUrl = latestUrl;
			committedEntry = readCurrentEntry();
			break;
		}

		if (prepared === undefined || preparedScope === undefined) {
			settleBoot(ctx, false);
			const loaded = loadDocument({ kind: "reload" });
			hooks.teardownFn({ unmount: false });
			return yield* Effect.fail(
				new ClientBootError({
					msg: "The browser URL changed repeatedly during boot.",
					cause: Result.isFailure(loaded)
						? loaded.failure
						: new Error(
								"The browser URL changed repeatedly during boot.",
							),
				}),
			);
		}

		const revalidationOptions = checkRevalidationOptions(ctx);
		if (Result.isFailure(revalidationOptions)) {
			closeScope(preparedScope);
			return yield* failBoot(
				revalidationOptions.failure,
				revalidationOptions.failure.message,
			);
		}
		const indicator = yield* Effect.exit(
			Scope.provide(startWorkIndicator(ctx), ctx.scope),
		);
		if (Exit.isFailure(indicator)) {
			closeScope(preparedScope);
			const configError = Cause.findError(indicator.cause);
			if (configError._tag === "Success") {
				return yield* failBoot(
					configError.success,
					`The work indicator's ${configError.success.delay} delay must be between 0 and ${MAX_TIMER_MILLIS.toLocaleString("en-US")} milliseconds.`,
				);
			}
			const cause = Cause.squash(indicator.cause);
			return yield* failBoot(
				cause,
				getErrorMsg(cause) ?? "The work indicator could not start.",
			);
		}
		const committed = commitFrame(ctx, {
			prepared,
			href: committedUrl.href,
			historyState: committedEntry?.userState,
			reason: "boot",
			documentUpdate,
			previousDocumentAttrs: payload.success.documentAttrs,
			historyEntry: { kind: "boot" },
			scrollIntent: selectFirstScroll(
				committedEntry?.entryKey,
				committedUrl,
			),
			stateFields: { lifecycle: "ready" },
		});
		if (Result.isFailure(committed)) {
			closeScope(preparedScope);
			return yield* failBoot(
				committed.failure.cause,
				"The first page could not be committed.",
			);
		}
		const mounted = mountRenderer(ctx, root);
		if (Result.isFailure(mounted)) {
			closeScope(preparedScope);
			return yield* failBoot(
				mounted.failure,
				"The renderer could not mount the application.",
			);
		}
		retainCommittedFrameOutputs(ctx, {
			frame: committed.success,
			prepared,
			generation: prepared.generation,
		});
		closeScope(preparedScope);
		yield* Scope.provide(attachBrowserListeners(ctx), ctx.scope);
		ctx.runtime.forkInScope(
			ctx.scope,
			Effect.tryPromise({
				try: () => import("./learned-matching.ts"),
				catch: (cause) => cause,
			}).pipe(
				Effect.match({
					onSuccess: (matching) => {
						ctx.loaders.installMatching(matching);
					},
					onFailure: (cause) => {
						reportFailure(ctx, "pattern-matching", cause);
					},
				}),
			),
		);
		dataElement.remove();
		settleBoot(ctx, true);
	});
}

function attachDevModeListeners(
	ctx: ClientCtx,
): Effect.Effect<void, never, Scope.Scope> {
	return Effect.acquireRelease(
		Effect.sync(() => {
			function revalidate(): void {
				registerRevalidationDemand(ctx, {
					immediate: false,
					skipWorkIndicator: true,
					waiter: undefined,
				});
			}
			function retireOnCssLinks(): void {
				if (getCoreState(ctx).lifecycle === "ready") {
					retirePreparationsAndOutputs(ctx);
				}
			}
			window.addEventListener(
				DEV_CONTROLS_PROTOCOL.revalidateEvent,
				revalidate,
			);
			window.addEventListener(
				DEV_CONTROLS_PROTOCOL.cssLinksEvent,
				retireOnCssLinks,
			);
			return { revalidate, retireOnCssLinks };
		}),
		({ revalidate, retireOnCssLinks }) => {
			return Effect.sync(() => {
				window.removeEventListener(
					DEV_CONTROLS_PROTOCOL.revalidateEvent,
					revalidate,
				);
				window.removeEventListener(
					DEV_CONTROLS_PROTOCOL.cssLinksEvent,
					retireOnCssLinks,
				);
			});
		},
	).pipe(Effect.asVoid);
}

/** Attaches the listeners that a booted client owns; the application's scope removes them. */
function attachBrowserListeners(
	ctx: ClientCtx,
): Effect.Effect<void, never, Scope.Scope> {
	const coreListeners = Effect.acquireRelease(
		Effect.sync(() => {
			function rememberCommittedScroll(): void {
				const frame = getCoreState(ctx).frame;
				if (frame?.entryKey !== undefined) {
					rememberScroll(frame.entryKey, readScrollPosition());
				}
			}
			function handleBrowserPopstate(): void {
				handlePopstate(ctx);
			}
			function handleBrowserPageshow(event: PageTransitionEvent): void {
				handlePageshow(ctx, event);
			}
			const previousScrollRestoration = history.scrollRestoration;
			history.scrollRestoration = "manual";
			window.addEventListener("popstate", handleBrowserPopstate);
			window.addEventListener("pageshow", handleBrowserPageshow);
			window.addEventListener("pagehide", rememberCommittedScroll);
			return {
				handleBrowserPopstate,
				handleBrowserPageshow,
				rememberCommittedScroll,
				previousScrollRestoration,
			};
		}),
		({
			handleBrowserPopstate,
			handleBrowserPageshow,
			rememberCommittedScroll,
			previousScrollRestoration,
		}) => {
			return Effect.sync(() => {
				window.removeEventListener("popstate", handleBrowserPopstate);
				window.removeEventListener("pageshow", handleBrowserPageshow);
				window.removeEventListener("pagehide", rememberCommittedScroll);
				history.scrollRestoration = previousScrollRestoration;
			});
		},
	).pipe(Effect.asVoid);

	return Effect.all([
		coreListeners,
		attachPointerModalityTracking(ctx),
		attachRevalidationTriggers(ctx),
	]).pipe(Effect.asVoid);
}
