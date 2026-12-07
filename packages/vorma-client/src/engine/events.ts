import * as PubSub from "effect/PubSub";
import * as Result from "effect/Result";
import type { ClientCtx } from "./ctx.ts";
import type { NavError } from "./errors.ts";
import { getCoreState } from "./state.ts";
import type {
	ClientEvent,
	FailureSource,
	VormaClientService,
} from "./types.ts";

const reportedNavErrors = new WeakSet<NavError>();
const navFailureReporters = new WeakMap<
	VormaClientService,
	(error: NavError) => void
>();

/** Delivers an event to `eventsPubSub` and every listener; a throwing listener is reported and never reaches the others. */
export function publishEvent(ctx: ClientCtx, event: ClientEvent): void {
	if (getCoreState(ctx).lifecycle === "disposed") {
		return;
	}
	PubSub.publishUnsafe(ctx.eventsPubSub, event);
	for (const listener of Array.from(ctx.eventListeners)) {
		const delivered = Result.try(() => listener(event));
		if (Result.isSuccess(delivered)) {
			continue;
		}
		if (event.kind === "failure-reported") {
			console.error(
				"A Vorma failure listener failed while handling a reported failure.",
				delivered.failure,
			);
		} else {
			reportFailure(ctx, "listener", delivered.failure);
		}
	}
}

/**
 * Reports a failure that Vorma handled itself. The report goes to
 * `console.error` and to the event subscribers, which can forward it to error
 * tracking without knowing its source.
 */
export function reportFailure(
	ctx: ClientCtx,
	source: FailureSource,
	cause: unknown,
): void {
	console.error(`Vorma reported a failure (${source}).`, cause);
	publishEvent(ctx, { kind: "failure-reported", source, cause });
}

/** Associates a client instance with its `"nav"` failure reporting callback. */
export function registerNavFailureReporter(
	client: VormaClientService,
	reporterFn: (error: NavError) => void,
): void {
	navFailureReporters.set(client, reporterFn);
}

/** Records that `error` was already reported through the client's `"nav"` failure channel. */
export function markNavErrorReported(error: NavError): NavError {
	reportedNavErrors.add(error);
	return error;
}

/**
 * Reports an unhandled `NavError` through `client`'s `"nav"` failure channel
 * unless the navigation engine already reported that exact error.
 */
export function reportUnhandledNavError(
	client: VormaClientService,
	error: NavError,
): void {
	if (reportedNavErrors.has(error)) {
		return;
	}
	reportedNavErrors.add(error);
	const reporterFn = navFailureReporters.get(client);
	if (reporterFn !== undefined) {
		reporterFn(error);
	} else {
		console.error("Vorma reported a failure (nav).", error);
	}
}

export function subscribeToEvents(
	ctx: ClientCtx,
	listener: (event: ClientEvent) => void,
): () => void {
	ctx.eventListeners.add(listener);
	return () => {
		ctx.eventListeners.delete(listener);
	};
}
