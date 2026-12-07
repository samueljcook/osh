import * as Result from "effect/Result";
import type { ClientCtx, RendererOwnership } from "./ctx.ts";

function getRendererOwnership(ctx: ClientCtx): RendererOwnership {
	return ctx.rendererOwnership;
}

function unmount(unmountFn: () => void): void {
	const result = Result.try(unmountFn);
	if (Result.isFailure(result)) {
		console.error("The renderer could not unmount.", result.failure);
	}
}

/** Mounting owns a returned root even when disposal reenters the mount callback. */
export function mountRenderer(
	ctx: ClientCtx,
	root: HTMLElement,
): Result.Result<void, unknown> {
	if (ctx.rendererOwnership.kind !== "unmounted") {
		return Result.fail(
			new Error("The renderer cannot mount in its ownership state."),
		);
	}
	const mounting = { kind: "mounting" } as const;
	ctx.rendererOwnership = mounting;
	const mounted = Result.try(() => ctx.renderer.mountRoot(root));
	const ownership = getRendererOwnership(ctx);
	if (ownership.kind === "closing") {
		ctx.rendererOwnership = { kind: "closed" };
		if (Result.isSuccess(mounted)) {
			unmount(mounted.success);
		}
		ownership.finishFn();
		return Result.fail(
			new Error("The client was disposed while its renderer mounted."),
		);
	}
	if (Result.isFailure(mounted)) {
		ctx.rendererOwnership = { kind: "unmounted" };
		return Result.fail(mounted.failure);
	}
	ctx.rendererOwnership = { kind: "mounted", unmountFn: mounted.success };
	return Result.succeed(undefined);
}

/** Output resources remain owned until a pending mount returns and its root unmounts. */
export function closeRenderer(ctx: ClientCtx, finishFn: () => void): void {
	const ownership = ctx.rendererOwnership;
	if (ownership.kind === "mounting") {
		ctx.rendererOwnership = { kind: "closing", finishFn };
		return;
	}
	if (ownership.kind === "closing") {
		return;
	}
	ctx.rendererOwnership = { kind: "closed" };
	if (ownership.kind === "mounted") {
		unmount(ownership.unmountFn);
	}
	finishFn();
}
