import type { ClientCtx } from "./ctx.js";
import { reportFailure } from "./events.js";
import { retireDemand } from "./freshness.js";
import { applyFreshness } from "./revalidation.js";

/** Loads the browser's current URL as a document after client navigation cannot complete. */
export function reloadDocument(ctx: ClientCtx, cause: unknown): void {
	applyFreshness(
		ctx,
		retireDemand(ctx.freshness, { kind: "failure", reason: "page", cause }),
	);
	reportFailure(ctx, "nav", cause);
	window.location.reload();
}
