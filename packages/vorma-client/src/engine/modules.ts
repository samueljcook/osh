import * as Effect from "effect/Effect";
import * as Result from "effect/Result";
import type { RendererNeutralViewDef } from "./views.ts";
import { checkRendererNeutralView } from "./views.ts";

/*
View modules load through native dynamic `import`. A view file's default
export is one view or an array of views, and a position's pattern selects the
member. The browser caches modules by URL.
*/

export type ModuleLoadError = {
	readonly kind: "module-load-error";
	readonly url: string;
	readonly cause: unknown;
};

type ModuleNamespace = Readonly<Record<string, unknown>>;

/** The views of a view file's default export. */
function listViews(exported: unknown): ReadonlyArray<RendererNeutralViewDef> {
	if (exported === undefined) {
		return [];
	}
	return (Array.isArray(exported) ? exported : [exported]).filter(
		checkRendererNeutralView,
	);
}

/** Validates optional `staleTimeMillis` and `retainTimeMillis` on a loaded view definition. */
export function validateViewTimingOptions(input: {
	readonly view: RendererNeutralViewDef;
	readonly pattern: string;
}): Result.Result<RendererNeutralViewDef, string> {
	const { staleTimeMillis, retainTimeMillis } = input.view;
	if (
		staleTimeMillis !== undefined &&
		!(Number.isFinite(staleTimeMillis) && staleTimeMillis > 0)
	) {
		return Result.fail(
			`The view for ${input.pattern} has a staleTimeMillis of ${String(staleTimeMillis)}, which is not a finite positive number of milliseconds`,
		);
	}
	if (
		retainTimeMillis !== undefined &&
		!(Number.isFinite(retainTimeMillis) && retainTimeMillis > 0)
	) {
		return Result.fail(
			`The view for ${input.pattern} has a retainTimeMillis of ${String(retainTimeMillis)}, which is not a finite positive number of milliseconds`,
		);
	}
	return Result.succeed(input.view);
}

/**
 * Selects the view that has the pattern among a module's views. A module
 * without that view, and a view with an invalid `staleTimeMillis` or
 * `retainTimeMillis`, are errors of the module.
 */
function selectView(input: {
	readonly views: ReadonlyArray<RendererNeutralViewDef>;
	readonly pattern: string;
}): Result.Result<RendererNeutralViewDef, string> {
	const view = input.views.find(
		(candidate) => candidate.pattern === input.pattern,
	);
	if (view === undefined) {
		return Result.fail(
			`The view module's default export has no view for ${input.pattern}`,
		);
	}
	return validateViewTimingOptions({ view, pattern: input.pattern });
}

/** Imports an ES module dynamically by URL. */
export function importDynamicModule(url: string): Promise<unknown> {
	return import(/* @vite-ignore */ url);
}

/** Loads a position's module and selects the view that has the position's pattern. */
export function loadView(input: {
	readonly url: string;
	readonly pattern: string;
	readonly loadModuleFn?: (url: string) => Promise<unknown>;
}): Effect.Effect<RendererNeutralViewDef, ModuleLoadError> {
	const loadModule = input.loadModuleFn ?? importDynamicModule;
	return Effect.gen(function* () {
		const imported = yield* Effect.tryPromise({
			try: () => {
				return loadModule(input.url) as Promise<ModuleNamespace>;
			},
			catch: (cause): ModuleLoadError => {
				return {
					kind: "module-load-error",
					url: input.url,
					cause,
				};
			},
		});
		const view = selectView({
			views: listViews(imported["default"]),
			pattern: input.pattern,
		});
		if (Result.isFailure(view)) {
			return yield* Effect.fail<ModuleLoadError>({
				kind: "module-load-error",
				url: input.url,
				cause: view.failure,
			});
		}
		return view.success;
	});
}
