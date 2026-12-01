import { getErrorMsg } from "primitives-ts/error-msgs";
import { resolveRedirectUrl } from "primitives-ts/http/redirects";
import { callWithResult, callWithResultAsync } from "primitives-ts/results";
import { readDocumentHead } from "../dom/head.js";
import {
	loadDocument,
	readBrowserHistoryEntry,
	recallScroll,
	rememberScroll,
	type BrowserHistoryEntry,
} from "../dom/history.js";
import { readScrollPosition, type ScrollTarget } from "../dom/scroll.js";
import { readDocumentStylesheets } from "../dom/stylesheets.js";
import { DOCUMENT_PROTOCOL } from "../protocol/constants.js";
import type { BootResult } from "../protocol/results.js";
import { readBootstrapPayload } from "../protocol/wire.js";
import { computeBlake3Key } from "./blake3-key.js";
import { recordBootMetadata } from "./boot-metadata.js";
import { commitFrame } from "./commit.js";
import type { ClientCtx } from "./ctx.js";
import { reportFailure } from "./events.js";
import { attachPointerModalityTracking } from "./link-intent.js";
import { handlePopstate } from "./nav.js";
import { toBootPageError } from "./page-error.js";
import {
	prepareBootPage,
	startPreparation,
	type PreparedPage,
} from "./prepare.js";
import { mountRenderer } from "./renderer-ownership.js";
import { retainOutputs } from "./retained-outputs.js";
import {
	attachRevalidationTriggers,
	checkRevalidationOptions,
} from "./revalidation.js";
import { readDestination } from "./targets.js";
import type {} from "./vite-env.d.ts";
import { startWorkIndicator } from "./work-indicator.js";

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
}): boolean {
	if (input.bootstrapDestinationKey === undefined) {
		return true;
	}
	return (
		computeBlake3Key(readDestination(input.url)) ===
		input.bootstrapDestinationKey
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

export async function bootClient(
	ctx: ClientCtx,
	hooks: BootHooks,
): Promise<BootResult> {
	const root = document.getElementById(ELEMENT_IDS.root);
	const dataElement = document.getElementById(ELEMENT_IDS.data);
	const url = new URL(window.location.href);
	const position = readBrowserHistoryEntry();
	if (position.kind === "error") {
		reportFailure(ctx, "boot", position.error);
	}
	const entry = position.kind === "ok" ? position.value : undefined;

	async function failBoot(cause: unknown, msg: string): Promise<BootResult> {
		if (ctx.state.getValue().lifecycle === "disposed") {
			return {
				kind: "failure",
				msg: "The client was disposed during boot.",
				cause,
			};
		}
		reportFailure(ctx, "boot", cause);
		const prepared: PreparedPage = {
			kind: "prepared",
			destination: `${url.pathname}${url.search}`,
			entries: [],
			error: {
				positionIndex: 0,
				pattern: undefined,
				error: toBootPageError(cause),
			},
			head: { title: undefined, meta: [], rest: [] },
			documentAttrs: { html: {}, head: {}, body: {} },
			stylesheets: [],
			readSequence: ++ctx.lastSequence,
			generation: ctx.generation,
			preparedAt: ctx.runtime.currentTimeMillis(),
			historyState: undefined,
			records: [],
			serverFailure: undefined,
		};
		// The failed boot's page state is the document's URL, no matches, and the
		// failure as the page error.
		commitFrame(ctx, {
			prepared,
			href: url.href,
			historyState: undefined,
			reason: "boot",
			documentUpdate: "skip",
			historyEntry: {
				kind: "keep",
				entry: {
					href: url.href,
					userState: undefined,
					entryKey: undefined,
					position: undefined,
					navigationIndex: undefined,
				},
			},
			scrollIntent: undefined,
			stateFields: { lifecycle: "boot-failed" },
		});
		if (root !== null) {
			const mounted = mountRenderer(ctx, root);
			if (mounted.kind === "error") {
				console.error(
					"Vorma could not show the boot failure.",
					mounted.error,
				);
			}
		}
		hooks.teardownFn({ unmount: false });
		return { kind: "failure", msg, cause };
	}

	if (root === null) {
		return failBoot(
			new Error(
				`The document has no element with the id ${ELEMENT_IDS.root}.`,
			),
			"The document has no root element.",
		);
	}
	if (dataElement === null) {
		return failBoot(
			new Error(
				`The document has no element with the id ${ELEMENT_IDS.data}.`,
			),
			"The document has no bootstrap data.",
		);
	}
	const parsed = callWithResult(
		() => JSON.parse(dataElement.textContent ?? "") as unknown,
	);
	if (parsed.kind === "error") {
		return failBoot(parsed.error, "The bootstrap data is not JSON.");
	}
	const payload = readBootstrapPayload(parsed.value);
	if (payload.kind === "error") {
		return failBoot(payload.error, "The bootstrap data is not Vorma's.");
	}
	recordBootMetadata(ctx, {
		clientBuildId: payload.value.clientBuildId,
		contractVersion: payload.value.contractVersion,
		deployment: payload.value.deployment,
		devMode: payload.value.devMode,
	});
	// `vorma-build` production builds set `import.meta.env.MODE` to `"production"` so that development controls are excluded regardless of `NODE_ENV`.
	if (import.meta.env.MODE !== "production" && payload.value.devMode) {
		const dev = await callWithResultAsync(() => import("./dev.js"));
		if (dev.kind === "error") {
			reportFailure(ctx, "hmr", dev.error);
		} else {
			dev.value.installDevUpdates(ctx);
		}
	}
	const head = readDocumentHead();
	if (head.kind === "error") {
		return failBoot(head.error, head.error.msg);
	}
	const initialStylesheets = readDocumentStylesheets();
	const bootstrapDestinationKey = payload.value.destinationKey;

	function readCurrentEntry(): BrowserHistoryEntry | undefined {
		const current = readBrowserHistoryEntry();
		if (current.kind === "error") {
			reportFailure(ctx, "boot", current.error);
			return undefined;
		}
		return current.value;
	}

	let prepared: PreparedPage | undefined;
	let preparedScope:
		| ReturnType<ClientCtx["scope"]["createChild"]>
		| undefined;
	let documentUpdate: "skip" | "apply" = "skip";
	let committedUrl = url;
	let committedEntry = entry;

	for (let attempt = 0; attempt <= MAX_BOOT_TRAVERSAL_RETRIES; attempt += 1) {
		const targetUrl = new URL(window.location.href);
		const targetEntry = readCurrentEntry();
		const canUseBootstrapPayload =
			attempt === 0 &&
			checkBootstrapDestinationMatches({
				bootstrapDestinationKey,
				url: targetUrl,
			});
		let candidateScope: ReturnType<ClientCtx["scope"]["createChild"]>;
		let outcome: Awaited<ReturnType<typeof startPreparation>["outcome"]>;
		let candidateDocumentUpdate: "skip" | "apply";

		if (canUseBootstrapPayload) {
			candidateScope = ctx.scope.createChild();
			candidateDocumentUpdate = "skip";
			outcome = await prepareBootPage(ctx, {
				records: payload.value.routes,
				serverFailure: payload.value.failure,
				url: targetUrl,
				historyState: targetEntry?.userState,
				head: head.value,
				documentAttrs: payload.value.documentAttrs,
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
			outcome = await preparation.outcome;
		}

		if (ctx.state.getValue().lifecycle === "disposed") {
			candidateScope.dispose();
			return {
				kind: "failure",
				msg: "The client was disposed during boot.",
				cause: new Error("The client was disposed during boot."),
			};
		}
		if (outcome.kind === "redirect") {
			candidateScope.dispose();
			const redirected = resolveRedirectUrl({
				location: outcome.location,
				requestUrl: outcome.baseUrl,
			});
			const loaded =
				redirected.kind === "ok"
					? loadDocument({
							kind: "replace",
							href: redirected.value.href,
						})
					: loadDocument({ kind: "reload" });
			hooks.teardownFn({ unmount: false });
			return {
				kind: "failure",
				msg: "The page redirected during boot.",
				cause:
					loaded.kind === "error"
						? loaded.error
						: new Error("The page redirected during boot."),
			};
		}
		if (outcome.kind === "build-skew" || outcome.kind === "document") {
			candidateScope.dispose();
			const loaded = loadDocument({ kind: "reload" });
			hooks.teardownFn({ unmount: false });
			return {
				kind: "failure",
				msg: "The document reloaded during boot.",
				cause:
					loaded.kind === "error"
						? loaded.error
						: new Error("The document reloaded during boot."),
			};
		}
		if (outcome.kind !== "prepared") {
			candidateScope.dispose();
			const cause = outcome.kind === "failure" ? outcome.cause : outcome;
			return failBoot(
				cause,
				getErrorMsg(cause) ?? "The first page could not be prepared.",
			);
		}
		// A same-document history traversal during async boot preparation changes
		// window.location.href before popstate listeners attach. Re-prepare the
		// arrived destination instead of committing stale route data under it.
		const latestUrl = new URL(window.location.href);
		if (readDestination(latestUrl) !== readDestination(targetUrl)) {
			candidateScope.dispose();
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
		const loaded = loadDocument({ kind: "reload" });
		hooks.teardownFn({ unmount: false });
		return {
			kind: "failure",
			msg: "The browser URL changed repeatedly during boot.",
			cause:
				loaded.kind === "error"
					? loaded.error
					: new Error(
							"The browser URL changed repeatedly during boot.",
						),
		};
	}

	const revalidationOptions = checkRevalidationOptions(ctx);
	if (revalidationOptions.kind === "error") {
		preparedScope.dispose();
		return failBoot(
			revalidationOptions.error,
			revalidationOptions.error.message,
		);
	}
	const indicator = startWorkIndicator(ctx);
	if (indicator.kind === "error") {
		preparedScope.dispose();
		return failBoot(
			indicator.error,
			`The work indicator's ${indicator.error.delay} delay must be between 0 and 2,147,483,647 milliseconds.`,
		);
	}
	ctx.scope.addCleanup(indicator.value);
	const committed = commitFrame(ctx, {
		prepared,
		href: committedUrl.href,
		historyState: committedEntry?.userState,
		reason: "boot",
		documentUpdate,
		previousDocumentAttrs: payload.value.documentAttrs,
		historyEntry: { kind: "boot" },
		scrollIntent: selectFirstScroll(committedEntry?.entryKey, committedUrl),
		stateFields: { lifecycle: "ready" },
	});
	if (committed.kind === "error") {
		preparedScope.dispose();
		return failBoot(
			committed.error.cause,
			"The first page could not be committed.",
		);
	}
	const mounted = mountRenderer(ctx, root);
	if (mounted.kind === "error") {
		preparedScope.dispose();
		return failBoot(
			mounted.error,
			"The renderer could not mount the application.",
		);
	}
	const bootLeafStaleMillis =
		committed.value.entries.at(-1)?.view?.staleTimeMillis;
	if (
		committed.value.error === undefined &&
		bootLeafStaleMillis !== undefined &&
		ctx.state.getValue().lifecycle === "ready" &&
		ctx.state.getValue().frame === committed.value &&
		prepared.generation === ctx.generation
	) {
		retainOutputs(ctx, {
			prepared,
			ttlMillis: bootLeafStaleMillis,
		});
	}
	preparedScope.dispose();
	attachBrowserListeners(ctx);
	void callWithResultAsync(() => import("./learned-matching.js")).then(
		(matching) => {
			if (matching.kind === "ok") {
				ctx.loaders.installMatching(matching.value);
			} else {
				reportFailure(ctx, "pattern-matching", matching.error);
			}
		},
	);
	dataElement.remove();
	return { kind: "booted" };
}

/** Attaches the listeners that a booted client owns; the application's scope removes them. */
function attachBrowserListeners(ctx: ClientCtx): void {
	function rememberCommittedScroll(): void {
		const frame = ctx.state.getValue().frame;
		if (frame?.entryKey !== undefined) {
			rememberScroll(frame.entryKey, readScrollPosition());
		}
	}
	function handleBrowserPopstate(): void {
		handlePopstate(ctx);
	}
	const previousScrollRestoration = history.scrollRestoration;
	history.scrollRestoration = "manual";
	window.addEventListener("popstate", handleBrowserPopstate);
	window.addEventListener("pagehide", rememberCommittedScroll);
	const detachModality = attachPointerModalityTracking(ctx);
	const detachTriggers = attachRevalidationTriggers(ctx);
	ctx.scope.addCleanup(() => {
		window.removeEventListener("popstate", handleBrowserPopstate);
		window.removeEventListener("pagehide", rememberCommittedScroll);
		detachModality();
		detachTriggers();
		history.scrollRestoration = previousScrollRestoration;
	});
}
