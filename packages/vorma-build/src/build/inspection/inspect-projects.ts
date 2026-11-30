import type { Effect } from "effect";
import type { ApplicationSourceLayout } from "../config/source-layout.js";
import type { HttpMethod } from "./http-method.js";
import type { TypeDeclarations } from "./type-declarations.js";
import {
	inspectClientProjectInWorker,
	type ClientInspectionOutput,
	type TsProjectIssue,
} from "./typescript-projects.js";

/*
What the build reads about the application without running the client:

- From the Rust server's declaration contract, each view loader's and API
  endpoint's kind, pattern, method, and the TypeScript text of its types.
- From the client project, through the checker: the views of the view files
  that `client.viewFilePattern` matches, each with its pattern; and every use
  of `staticPublicAssets`: a lookup with a string literal key, which the
  client bundle replaces with the hashed URL, and, as an issue, any other value
  use. Imports, re-exports, and constant aliases preserve the binding identity.

Inspection reports every issue that it finds. Each issue's message names its
place: a path with a line and a column, and for a declaration, the app's list,
the pattern, and an endpoint's method.
*/

export type InspectedViewLoader = {
	readonly kind: "ViewLoader";
	readonly pattern: string;
	/** Where the app lists the loader, as issue messages name it. */
	readonly location: string;
	/** The input type as TypeScript text; absent when the loader takes no input. */
	readonly input: string | undefined;
	/** The output type as TypeScript text; absent when the loader has no output. */
	readonly output: string | undefined;
	readonly errors: ReadonlyArray<InspectedDeclaredError>;
};

/** One declared error of a view loader or an endpoint. */
export type InspectedDeclaredError = {
	/** The declared error type as TypeScript text. */
	readonly typeText: string;
};

/** How an endpoint receives its input. */
export type InputTransportKind = "none" | "search" | "json" | "formData";

export type InspectedEndpoint = {
	readonly kind: "Endpoint";
	readonly operation: "query" | "mutation";
	readonly method: HttpMethod;
	readonly pattern: string;
	/** Where the app lists the endpoint, as issue messages name it. */
	readonly location: string;
	/** The input type as TypeScript text; absent when the endpoint takes no input. For form data it is the form's fields. */
	readonly input: string | undefined;
	readonly inputTransport: InputTransportKind;
	/** The output type as TypeScript text; absent when the endpoint has no output. */
	readonly output: string | undefined;
	readonly errors: ReadonlyArray<InspectedDeclaredError>;
};

export type InspectedServerDeclaration =
	| InspectedViewLoader
	| InspectedEndpoint;

export type InspectedClientView = {
	/** The view file. */
	readonly filePath: string;
	readonly pattern: string;
	/** Whether the file's default export is the view itself or an array that contains it. */
	readonly defaultExportShape: "View" | "ViewArray";
	/** Where the file exports the view, as issue messages name it. */
	readonly location: string;
};

/** A `staticPublicAssets` lookup: the span to replace and the asset key that it names. */
export type StaticPublicAssetLookup = {
	/** Where the call is, as issue messages name it. */
	readonly location: string;
	readonly filePath: string;
	readonly start: number;
	readonly end: number;
	readonly key: string;
};

export type InspectedProjects = {
	/** Every view loader and endpoint of the application, in the order of their contract identities. */
	readonly serverDeclarations: ReadonlyArray<InspectedServerDeclaration>;
	readonly clientViews: ReadonlyArray<InspectedClientView>;
	readonly staticPublicAssetLookups: ReadonlyArray<StaticPublicAssetLookup>;
	/** The text of every client file that has a static public asset lookup, as the checker read it. */
	readonly clientSourceTexts: ReadonlyMap<string, string>;
	/** Every client source file that the inspection read, as Vite's `normalizePath` spells it. */
	readonly inspectedClientFiles: ReadonlySet<string>;
	/** The named type declarations that the declarations' type texts reference. */
	readonly typeDeclarations: TypeDeclarations;
	/** The server binary's hash of its declarations, which the build directory records. */
	readonly declarationsHash: string;
};

export type InspectionIssue = {
	readonly msg: string;
};

export type InspectionIssues = {
	readonly _tag: "InspectionIssues";
	readonly issues: ReadonlyArray<InspectionIssue>;
};

/** A server's declarations and the named type declarations that their type texts reference. */
export type ServerInspection = Pick<
	InspectedProjects,
	"serverDeclarations" | "typeDeclarations" | "declarationsHash"
>;

/** What the client project contributes to an inspection. */
export type ClientInspection = Omit<InspectedProjects, keyof ServerInspection>;

/** Reads the client project's views and every lookup of a static public asset in a TypeScript sync worker. */
export function inspectClientProject(input: {
	readonly layout: ApplicationSourceLayout;
	readonly fileOverrides?: Readonly<Record<string, string>>;
	readonly recordFsInputs?: boolean;
}): Effect.Effect<ClientInspectionOutput, InspectionIssues | TsProjectIssue> {
	const { layout } = input;
	return inspectClientProjectInWorker({
		configDir: layout.configDir,
		clientTsConfigFilePath: layout.clientTsConfigFilePath,
		clientTypesFilePath: layout.clientTypesFilePath,
		viewFilePattern: layout.viewFilePattern,
		fileOverrides: {
			...input.fileOverrides,
			// Inspection reads the generated file as empty, so it reads every
			// build as the first build does.
			[layout.clientTypesFilePath]: "",
		},
		recordFsInputs: input.recordFsInputs ?? false,
	});
}
