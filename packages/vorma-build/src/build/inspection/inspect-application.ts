import { Effect, Fiber, Result } from "effect";
import type { ApplicationSourceLayout } from "../config/source-layout.js";
import {
	inspectClientProject,
	type InspectedProjects,
	type InspectionIssues,
	type ServerInspection,
} from "./inspect-projects.js";
import type { ClientInspectionOutput } from "./typescript-projects.js";

function testInspectionIssues(failure: {
	readonly _tag: string;
}): failure is InspectionIssues {
	return failure._tag === "InspectionIssues";
}

/** A failure's issues: the issues of inspection issues, and the message of any other failure. */
function listFailureIssues(
	failure: InspectionIssues | { readonly _tag: string; readonly msg: string },
): ReadonlyArray<{ readonly msg: string }> {
	return testInspectionIssues(failure)
		? failure.issues
		: [{ msg: failure.msg }];
}

/**
 * Inspects the application in parallel: `readServer` reads the Rust server's
 * declarations while the client TypeScript worker inspects the client project.
 * When one side fails, the failure is that side's failure; when both sides
 * fail, the failure is one set of inspection issues that holds the issues of
 * both, with the message of a failure that is not an inspection issue as one
 * issue. `onClientInspectedFn` receives the client's inspection as soon as it
 * exists, while the server's declarations can still be read, so that work that
 * needs only the client's inspection does not wait for the server.
 */
export function withApplicationInspection<
	Server extends { readonly inspection: ServerInspection },
	A,
	E,
	R,
	ServerR,
	ClientE extends { readonly _tag: string; readonly msg: string },
	ClientR,
>(input: {
	readonly layout: ApplicationSourceLayout;
	readonly readServer: Effect.Effect<Server, InspectionIssues, ServerR>;
	readonly fileOverrides?: Readonly<Record<string, string>>;
	readonly recordFsInputs?: boolean;
	readonly onClientInspectedFn: (
		inspected: ClientInspectionOutput,
	) => Effect.Effect<void, ClientE, ClientR>;
	readonly useFn: (inspected: {
		readonly inspection: InspectedProjects;
		readonly client: ClientInspectionOutput;
		readonly server: Server;
	}) => Effect.Effect<A, E, R>;
}) {
	const { layout } = input;
	return Effect.scoped(
		Effect.gen(function* () {
			const serverFiber = yield* Effect.forkScoped(input.readServer);
			const [clientResult, server] = yield* Effect.all(
				[
					inspectClientProject({
						layout,
						...(input.fileOverrides === undefined
							? {}
							: { fileOverrides: input.fileOverrides }),
						...(input.recordFsInputs === undefined
							? {}
							: { recordFsInputs: input.recordFsInputs }),
					}).pipe(
						Effect.tap((client) => {
							return input.onClientInspectedFn(client);
						}),
					),
					Fiber.join(serverFiber),
				],
				{ mode: "result" },
			);
			if (Result.isFailure(clientResult) && Result.isFailure(server)) {
				return yield* Effect.fail({
					_tag: "InspectionIssues",
					issues: [
						...listFailureIssues(clientResult.failure),
						...listFailureIssues(server.failure),
					],
				} satisfies InspectionIssues);
			}
			if (Result.isFailure(clientResult)) {
				return yield* Effect.fail(clientResult.failure);
			}
			if (Result.isFailure(server)) {
				return yield* Effect.fail(server.failure);
			}
			const inspection: InspectedProjects = {
				...server.success.inspection,
				...clientResult.success.inspection,
			};
			return yield* input.useFn({
				inspection,
				client: clientResult.success,
				server: server.success,
			});
		}),
	);
}
