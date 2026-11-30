import { readFileSync, writeFileSync } from "node:fs";
import { isAbsolute, relative } from "node:path";
import { callWithResult } from "primitives-ts/results";
import {
	isArrayBindingPattern,
	isAsExpression,
	isBindingElement,
	isComputedPropertyName,
	isElementAccessExpression,
	isExportAssignment,
	isExportSpecifier,
	isIdentifier,
	isImportClause,
	isImportSpecifier,
	isNamespaceImport,
	isNoSubstitutionTemplateLiteral,
	isNonNullExpression,
	isNumericLiteral,
	isObjectBindingPattern,
	isParenthesizedExpression,
	isPropertyAccessExpression,
	isSatisfiesExpression,
	isShorthandPropertyAssignment,
	isStringLiteral,
	isTypeAssertion,
	isTypeNode,
	isVariableDeclaration,
	isVariableDeclarationList,
	NodeFlags,
	SyntaxKind,
	type BindingElement,
	type ElementAccessExpression,
	type Expression,
	type Identifier,
	type Node,
	type ObjectBindingPattern,
	type PropertyAccessExpression,
	type ShorthandPropertyAssignment,
	type SourceFile,
	type VariableDeclaration,
} from "typescript/unstable/ast";
import {
	API,
	DiagnosticCategory,
	SymbolFlags,
	type APIOptions,
	type Checker,
	type NodeHandle,
	type Project,
	type Symbol as TypeSymbol,
	type Type,
} from "typescript/unstable/sync";
import { createFilter, normalizePath } from "vite";
import type {
	InspectedClientView,
	InspectionIssue,
	StaticPublicAssetLookup,
} from "./inspect-projects.js";

/*
Disposable worker process that runs `typescript/unstable/sync` for one client
inspection or root-file query. Running synchronously inside a supervised child
process keeps the parent event loop unblocked, terminates the worker and `tsgo`
together on parent cancellation, and reports unexpected `tsgo` exit immediately
without private monkey-patching or unhandled promise rejections.
*/

export type TsWorkerRequest =
	| {
			readonly kind: "read-roots";
			readonly configDir: string;
			readonly clientTsConfigFilePath: string;
	  }
	| {
			readonly kind: "inspect-client";
			readonly configDir: string;
			readonly clientTsConfigFilePath: string;
			readonly clientTypesFilePath: string;
			readonly viewFilePattern: string;
			readonly fileOverrides: Readonly<Record<string, string>>;
			readonly recordFsInputs: boolean;
	  };

export type TsWorkerResponse =
	| {
			readonly kind: "roots";
			readonly fileNames: ReadonlyArray<string>;
	  }
	| {
			readonly kind: "client-inspection";
			readonly views: ReadonlyArray<InspectedClientView>;
			readonly staticPublicAssetLookups: ReadonlyArray<StaticPublicAssetLookup>;
			readonly sourceTexts: ReadonlyArray<readonly [string, string]>;
			readonly inspectedClientFiles: ReadonlyArray<string>;
			readonly sourceFileNames: ReadonlyArray<string>;
			readonly rootFiles: ReadonlyArray<string>;
			readonly fsFiles: ReadonlyArray<string>;
			readonly fsDirs: ReadonlyArray<string>;
	  }
	| {
			readonly kind: "inspection-issues";
			readonly issues: ReadonlyArray<InspectionIssue>;
	  }
	| {
			readonly kind: "ts-project-issue";
			readonly msg: string;
	  };

function describeError(cause: unknown): string {
	return cause instanceof Error ? cause.message : String(cause);
}

function executeRequest(request: TsWorkerRequest): TsWorkerResponse {
	if (request.kind === "read-roots") {
		const apiResult = callWithResult(
			() => new API({ cwd: request.configDir }),
		);
		if (apiResult.kind === "error") {
			return {
				kind: "ts-project-issue",
				msg: `Vorma could not read the application's client TypeScript project: ${describeError(apiResult.error)}`,
			};
		}
		const api = apiResult.value;
		const parsed = callWithResult(
			() => api.parseConfigFile(request.clientTsConfigFilePath).fileNames,
		);
		callWithResult(() => api.close());
		if (parsed.kind === "error") {
			return {
				kind: "ts-project-issue",
				msg: `Vorma could not read the application's client TypeScript project: ${describeError(parsed.error)}`,
			};
		}
		return { kind: "roots", fileNames: parsed.value };
	}

	const overrides = new Map<string, string>();
	for (const [filePath, content] of Object.entries(request.fileOverrides)) {
		overrides.set(normalizePath(filePath), content);
	}
	const recordedFiles = new Set<string>();
	const recordedDirs = new Set<string>();
	const fileSystem: APIOptions["fs"] | undefined =
		overrides.size > 0 || request.recordFsInputs
			? {
					readFile(filePath) {
						const normalized = normalizePath(filePath);
						if (request.recordFsInputs) {
							recordedFiles.add(normalized);
						}
						return overrides.get(normalized);
					},
					...(request.recordFsInputs
						? {
								getAccessibleEntries(dir) {
									recordedDirs.add(normalizePath(dir));
									return undefined;
								},
							}
						: {}),
				}
			: undefined;

	const apiResult = callWithResult(() => {
		return new API({
			cwd: request.configDir,
			...(fileSystem === undefined ? {} : { fs: fileSystem }),
		});
	});
	if (apiResult.kind === "error") {
		return {
			kind: "ts-project-issue",
			msg: `Vorma could not read the application's client TypeScript project: ${describeError(apiResult.error)}`,
		};
	}
	const api = apiResult.value;
	const inspectionResult = callWithResult<TsWorkerResponse>(() => {
		const snapshot = api.updateSnapshot({
			openProjects: [request.clientTsConfigFilePath],
		});
		const client = snapshot.getProject(request.clientTsConfigFilePath);
		if (client === undefined) {
			return {
				kind: "ts-project-issue",
				msg: `TypeScript did not load ${request.clientTsConfigFilePath}`,
			};
		}
		const diagnostics = client.program.getConfigFileParsingDiagnostics();
		const errors = diagnostics.filter((diagnostic) => {
			return diagnostic.category === DiagnosticCategory.Error;
		});
		if (errors.length > 0) {
			return {
				kind: "ts-project-issue",
				msg: errors
					.map(
						(error) =>
							`${error.fileName}: TS${error.code}: ${error.text}`,
					)
					.join("\n"),
			};
		}
		const sourceFileNames = client.program.getSourceFileNames();
		const clientFiles = listOwnSourceFiles({
			project: client,
			sourceFileNames,
			excludedFiles: new Set([
				normalizePath(request.clientTypesFilePath),
			]),
		});
		const inspected = inspectClientFiles({
			checker: client.checker,
			files: clientFiles,
			viewFilePattern: request.viewFilePattern,
			configDir: request.configDir,
			clientTsConfigFilePath: request.clientTsConfigFilePath,
		});
		if (inspected.kind === "error") {
			return {
				kind: "inspection-issues",
				issues: inspected.issues,
			};
		}
		return {
			kind: "client-inspection",
			views: inspected.views,
			staticPublicAssetLookups: inspected.staticPublicAssetLookups,
			sourceTexts: [...inspected.sourceTexts.entries()],
			inspectedClientFiles: clientFiles.map((file) =>
				normalizePath(file.fileName),
			),
			sourceFileNames,
			rootFiles: client.rootFiles,
			fsFiles: [...recordedFiles],
			fsDirs: [...recordedDirs],
		};
	});
	callWithResult(() => api.close());
	if (inspectionResult.kind === "error") {
		return {
			kind: "ts-project-issue",
			msg: `Vorma could not read the application's client TypeScript project: ${describeError(inspectionResult.error)}`,
		};
	}
	return inspectionResult.value;
}

/** A file position as issue messages name it: the path relative to the configuration directory, the line, and the column. */
function formatSourcePosition(input: {
	readonly configDir: string;
	readonly sourceFile: SourceFile;
	readonly node: Node;
}): string {
	const { line, character } = input.sourceFile.getLineAndCharacterOfPosition(
		input.node.getStart(input.sourceFile),
	);
	return `${relative(input.configDir, input.sourceFile.fileName)}:${line + 1}:${character + 1}`;
}

/**
 * The program's own modules: every file of the program that is not a
 * declaration file, not a default library, not a file that the build
 * generates, and not in `node_modules`.
 */
function listOwnSourceFiles(input: {
	readonly project: Project;
	readonly sourceFileNames: ReadonlyArray<string>;
	readonly excludedFiles: ReadonlySet<string>;
}): ReadonlyArray<SourceFile> {
	const { program } = input.project;
	const files: Array<SourceFile> = [];
	for (const fileName of input.sourceFileNames) {
		if (
			fileName.includes("/node_modules/") ||
			input.excludedFiles.has(normalizePath(fileName))
		) {
			continue;
		}
		const metadata = program.getSourceFileMetadata(fileName);
		if (metadata?.isDefaultLibrary) {
			continue;
		}
		const sourceFile = program.getSourceFile(fileName);
		if (sourceFile === undefined || sourceFile.isDeclarationFile) {
			continue;
		}
		files.push(sourceFile);
	}
	return files.sort((left, right) => {
		if (left.fileName < right.fileName) {
			return -1;
		}
		if (left.fileName > right.fileName) {
			return 1;
		}
		return 0;
	});
}

type ModuleExport = {
	readonly exportName: string;
	readonly symbol: TypeSymbol;
	readonly type: Type;
	readonly declaration: NodeHandle | undefined;
};

function listModuleExports(input: {
	readonly checker: Checker;
	readonly sourceFile: SourceFile;
}): ReadonlyArray<ModuleExport> {
	const { checker, sourceFile } = input;
	const moduleSymbol = checker.getSymbolAtLocation(sourceFile);
	if (moduleSymbol === undefined) {
		return [];
	}
	const exports: Array<ModuleExport> = [];
	for (const exported of checker.getExportsOfModule(moduleSymbol)) {
		const symbol =
			(exported.flags & SymbolFlags.Alias) !== 0
				? checker.getAliasedSymbol(exported)
				: exported;
		if (checker.isUnknownSymbol(symbol)) {
			continue;
		}
		const type = checker.getTypeOfSymbol(symbol);
		if (type === undefined) {
			continue;
		}
		const [declaration] = exported.declarations;
		exports.push({
			exportName: exported.name,
			symbol,
			type,
			declaration:
				declaration?.path === sourceFile.path ? declaration : undefined,
		});
	}
	return exports;
}

function readPropertyType(input: {
	readonly checker: Checker;
	readonly type: Type;
	readonly name: string;
}): Type | undefined {
	const property = input.checker.getPropertyOfType(input.type, input.name);
	return property === undefined
		? undefined
		: input.checker.getTypeOfSymbol(property);
}

type LiteralPropertyResult =
	| { readonly kind: "ok"; readonly value: string }
	| { readonly kind: "error"; readonly msg: string };

function readLiteralProperty(input: {
	readonly checker: Checker;
	readonly type: Type;
	readonly name: string;
}): LiteralPropertyResult {
	const propertyType = readPropertyType(input);
	if (propertyType === undefined) {
		return {
			kind: "error",
			msg: `the declaration has no ${input.name} property`,
		};
	}
	if (!propertyType.isStringLiteralType()) {
		return {
			kind: "error",
			msg: `${input.name} must have a literal type; its type is ${input.checker.typeToString(propertyType)}`,
		};
	}
	return { kind: "ok", value: propertyType.value };
}

function listUnionMembers(type: Type): ReadonlyArray<Type> {
	if (type.isIntrinsicType() && type.intrinsicName === "never") {
		return [];
	}
	return type.isUnionType() ? (type.getTypes() ?? []) : [type];
}

type IssueLocation = {
	readonly text: string;
};

function createIssue(location: IssueLocation, msg: string): InspectionIssue {
	return { msg: `${location.text}: ${msg}` };
}

type ClientFilesInspectionResult =
	| {
			readonly kind: "ok";
			readonly views: ReadonlyArray<InspectedClientView>;
			readonly staticPublicAssetLookups: ReadonlyArray<StaticPublicAssetLookup>;
			readonly sourceTexts: ReadonlyMap<string, string>;
	  }
	| {
			readonly kind: "error";
			readonly issues: ReadonlyArray<InspectionIssue>;
	  };

function inspectClientFiles(input: {
	readonly checker: Checker;
	readonly files: ReadonlyArray<SourceFile>;
	readonly viewFilePattern: string;
	readonly configDir: string;
	readonly clientTsConfigFilePath: string;
}): ClientFilesInspectionResult {
	const { checker, configDir } = input;
	const views = inspectClientViews(input);
	const issues: Array<InspectionIssue> = [...views.issues];
	const staticPublicAssetLookups: Array<StaticPublicAssetLookup> = [];
	const sourceTexts = new Map<string, string>();
	for (const sourceFile of input.files) {
		const collection = collectStaticPublicAssetLookups({
			checker,
			sourceFile,
			configDir,
		});
		issues.push(...collection.issues);
		if (collection.lookups.length > 0) {
			staticPublicAssetLookups.push(...collection.lookups);
			sourceTexts.set(sourceFile.fileName, sourceFile.text);
		}
	}
	if (issues.length > 0) {
		return { kind: "error", issues };
	}
	return {
		kind: "ok",
		views: views.views,
		staticPublicAssetLookups,
		sourceTexts,
	};
}

type ExportedViews =
	| { readonly _tag: "None" }
	| {
			readonly _tag: "Views";
			readonly defaultExportShape: "View" | "ViewArray";
			readonly types: ReadonlyArray<Type>;
	  }
	| { readonly _tag: "Mixed" };

function testViewDefSymbol(input: {
	readonly checker: Checker;
	readonly symbol: TypeSymbol;
}): boolean {
	let symbol = input.symbol;
	const visited = new Set<number>();
	while (!visited.has(symbol.id)) {
		visited.add(symbol.id);
		if ((symbol.flags & SymbolFlags.Alias) !== 0) {
			symbol = input.checker.getAliasedSymbol(symbol);
			continue;
		}
		return symbol
			.getJsDocTags(input.checker)
			.some((tag) => tag.name === "vormaViewDef");
	}
	return false;
}

function testViewType(input: {
	readonly checker: Checker;
	readonly type: Type;
}): boolean {
	const aliasSymbol = input.type.getAliasSymbol();
	if (
		aliasSymbol !== undefined &&
		testViewDefSymbol({ checker: input.checker, symbol: aliasSymbol })
	) {
		return true;
	}
	const symbol = input.type.getSymbol();
	return (
		symbol !== undefined &&
		testViewDefSymbol({ checker: input.checker, symbol })
	);
}

function readExportedViews(input: {
	readonly checker: Checker;
	readonly type: Type;
}): ExportedViews {
	const { checker, type } = input;
	if (testViewType(input)) {
		return { _tag: "Views", defaultExportShape: "View", types: [type] };
	}
	const isArray = checker.isArrayType(type);
	const isTuple = checker.isTupleType(type);
	if ((!isArray && !isTuple) || !type.isTypeReference()) {
		return { _tag: "None" };
	}
	const elements = checker
		.getTypeArguments(type)
		.flatMap((arg) => listUnionMembers(arg));
	const matches = elements.map((element) =>
		testViewType({ checker, type: element }),
	);
	if (!matches.includes(true)) {
		return { _tag: "None" };
	}
	return matches.includes(false)
		? { _tag: "Mixed" }
		: { _tag: "Views", defaultExportShape: "ViewArray", types: elements };
}

function inspectClientViews(input: {
	readonly checker: Checker;
	readonly files: ReadonlyArray<SourceFile>;
	readonly viewFilePattern: string;
	readonly configDir: string;
	readonly clientTsConfigFilePath: string;
}): {
	readonly views: ReadonlyArray<InspectedClientView>;
	readonly issues: ReadonlyArray<InspectionIssue>;
} {
	const { checker, configDir } = input;
	const testViewFile = createFilter(
		isAbsolute(input.viewFilePattern)
			? input.viewFilePattern
			: `./${input.viewFilePattern}`,
		undefined,
		{ resolve: configDir },
	);
	const viewFiles = input.files.filter((sourceFile) => {
		return testViewFile(normalizePath(sourceFile.fileName));
	});
	const views: Array<InspectedClientView> = [];
	const issues: Array<InspectionIssue> =
		viewFiles.length === 0
			? [
					{
						msg: `client.viewFilePattern ${JSON.stringify(input.viewFilePattern)} matches no source file of the client project ${relative(configDir, input.clientTsConfigFilePath)}. Correct the pattern.`,
					},
				]
			: [];
	for (const sourceFile of viewFiles) {
		for (const moduleExport of listModuleExports({
			checker,
			sourceFile,
		})) {
			const exported = readExportedViews({
				checker,
				type: moduleExport.type,
			});
			if (exported._tag === "None") {
				continue;
			}
			const declaration = moduleExport.declaration?.resolve();
			const location: IssueLocation = {
				text: `${
					declaration === undefined
						? relative(configDir, sourceFile.fileName)
						: formatSourcePosition({
								configDir,
								sourceFile,
								node: declaration,
							})
				} (export ${moduleExport.exportName})`,
			};
			if (moduleExport.exportName !== "default") {
				issues.push(
					createIssue(
						location,
						"a view file exports its views only as its default export, which is a view or an array of views",
					),
				);
				continue;
			}
			if (exported._tag === "Mixed") {
				issues.push(
					createIssue(
						location,
						"a view file's default-exported array must contain only views",
					),
				);
				continue;
			}
			for (const type of exported.types) {
				const pattern = readLiteralProperty({
					checker,
					type,
					name: "pattern",
				});
				if (pattern.kind === "error") {
					issues.push(createIssue(location, pattern.msg));
					continue;
				}
				views.push({
					filePath: sourceFile.fileName,
					pattern: pattern.value,
					defaultExportShape: exported.defaultExportShape,
					location: `${location.text} ${JSON.stringify(pattern.value)}`,
				});
			}
		}
	}
	return { views, issues };
}

function testStaticPublicAssetsSymbol(input: {
	readonly checker: Checker;
	readonly symbol: TypeSymbol;
}): boolean {
	let symbol = input.symbol;
	const visited = new Set<number>();
	while (!visited.has(symbol.id)) {
		visited.add(symbol.id);
		if ((symbol.flags & SymbolFlags.Alias) !== 0) {
			symbol = input.checker.getAliasedSymbol(symbol);
			continue;
		}
		if (
			symbol.name === "staticPublicAssets" &&
			symbol
				.getJsDocTags(input.checker)
				.some((tag) => tag.name === "vormaStaticPublicAsset")
		) {
			return true;
		}
		const aliased = findStaticPublicAssetsConstant({
			checker: input.checker,
			symbol,
		});
		if (aliased === undefined) {
			return false;
		}
		symbol = aliased;
	}
	return false;
}

function findStaticPublicAssetsConstant(input: {
	readonly checker: Checker;
	readonly symbol: TypeSymbol;
}): TypeSymbol | undefined {
	const declaration = input.symbol.valueDeclaration;
	if (
		declaration?.kind !== SyntaxKind.VariableDeclaration &&
		declaration?.kind !== SyntaxKind.ExportAssignment &&
		declaration?.kind !== SyntaxKind.BindingElement
	) {
		return undefined;
	}
	const node = declaration.resolve();
	if (
		node !== undefined &&
		testObjectBindingElement(node) &&
		testConstantBindingElement(node)
	) {
		const propertySymbol = resolveUseSymbols({
			checker: input.checker,
			uses: [node],
		})[0];
		if (
			propertySymbol !== undefined &&
			propertySymbol.id !== input.symbol.id
		) {
			return propertySymbol;
		}
		if (node.initializer === undefined) {
			return undefined;
		}
	}
	const initializer =
		node !== undefined && isExportAssignment(node)
			? node.expression
			: node !== undefined && testConstantDeclaration(node)
				? node.initializer
				: node !== undefined &&
					  testObjectBindingElement(node) &&
					  testConstantBindingElement(node)
					? node.initializer
					: undefined;
	if (initializer === undefined) {
		return undefined;
	}
	const use = unwrapExpression(initializer);
	if (
		!isIdentifier(use) &&
		!isPropertyAccessExpression(use) &&
		!isElementAccessExpression(use)
	) {
		return undefined;
	}
	return resolveUseSymbols({
		checker: input.checker,
		uses: [use],
	})[0];
}

function testConstantDeclaration(
	node: Node,
): node is VariableDeclaration & { readonly initializer: Expression } {
	return (
		isVariableDeclaration(node) &&
		node.initializer !== undefined &&
		isVariableDeclarationList(node.parent) &&
		(node.parent.flags & NodeFlags.Const) !== 0
	);
}

type ObjectBindingElement = BindingElement & {
	readonly parent: ObjectBindingPattern;
};

function testObjectBindingElement(node: Node): node is ObjectBindingElement {
	return isBindingElement(node) && isObjectBindingPattern(node.parent);
}

function testConstantBindingElement(node: ObjectBindingElement): boolean {
	let current: Node = node.parent;
	while (
		isBindingElement(current.parent) ||
		isObjectBindingPattern(current.parent) ||
		isArrayBindingPattern(current.parent)
	) {
		current = current.parent;
	}
	return (
		testConstantDeclaration(current.parent) &&
		current.parent.name === current
	);
}

type StaticPublicAssetsUse =
	| Identifier
	| PropertyAccessExpression
	| ElementAccessExpression
	| ObjectBindingElement;

function collectStaticPublicAssetLookups(input: {
	readonly checker: Checker;
	readonly sourceFile: SourceFile;
	readonly configDir: string;
}): {
	readonly lookups: ReadonlyArray<StaticPublicAssetLookup>;
	readonly issues: ReadonlyArray<InspectionIssue>;
} {
	const { checker, sourceFile, configDir } = input;
	const uses: Array<StaticPublicAssetsUse> = [];
	function collect(node: Node): void {
		if (isTypeNode(node)) {
			return;
		}
		if (testObjectBindingElement(node)) {
			uses.push(node);
		} else if (
			isIdentifier(node) ||
			isPropertyAccessExpression(node) ||
			isElementAccessExpression(node)
		) {
			const parent = node.parent;
			if (
				isImportSpecifier(parent) ||
				isImportClause(parent) ||
				isNamespaceImport(parent) ||
				isExportSpecifier(parent) ||
				(isVariableDeclaration(parent) && parent.name === node) ||
				(isBindingElement(parent) &&
					(parent.name === node || parent.propertyName === node))
			) {
				return;
			}
			uses.push(node);
		}
		node.forEachChild((child) => {
			collect(child);
		});
	}
	collect(sourceFile);
	const symbols = resolveUseSymbols({ checker, uses });
	const matchesBySymbol = new Map<number, boolean>();
	function testUseOfStaticPublicAssets(symbol: TypeSymbol): boolean {
		let matches = matchesBySymbol.get(symbol.id);
		if (matches === undefined) {
			matches = testStaticPublicAssetsSymbol({ checker, symbol });
			matchesBySymbol.set(symbol.id, matches);
		}
		return matches;
	}
	function toLocation(node: Node): IssueLocation {
		return {
			text: formatSourcePosition({
				configDir,
				sourceFile,
				node,
			}),
		};
	}
	const lookups: Array<StaticPublicAssetLookup> = [];
	const issues: Array<{
		readonly position: number;
		readonly issue: InspectionIssue;
	}> = [];
	function reportIssue(node: Node, msg: string): void {
		issues.push({
			position: node.getStart(sourceFile),
			issue: createIssue(toLocation(node), msg),
		});
	}
	let matchedEnd = -1;
	for (const [index, node] of uses.entries()) {
		const symbol = symbols[index];
		if (
			node.pos < matchedEnd ||
			symbol === undefined ||
			!testUseOfStaticPublicAssets(symbol)
		) {
			continue;
		}
		matchedEnd = node.end;
		let callee: Node = node;
		while (
			testTransparentExpression(callee.parent) &&
			callee.parent.expression === callee
		) {
			callee = callee.parent;
		}
		if (
			testConstantDeclaration(callee.parent) &&
			callee.parent.initializer === callee &&
			isIdentifier(callee.parent.name)
		) {
			continue;
		}
		if (isExportAssignment(callee.parent)) {
			continue;
		}
		const lookup = callee.parent;
		if (
			!(
				isElementAccessExpression(lookup) ||
				isPropertyAccessExpression(lookup)
			) ||
			lookup.expression !== callee
		) {
			reportIssue(
				node,
				"staticPublicAssets must be read directly with a string literal key so the build can replace the lookup",
			);
			continue;
		}
		const key = readLookupKey(lookup);
		if (key === undefined) {
			reportIssue(
				lookup,
				"a staticPublicAssets lookup requires a string literal key, so the build can replace the lookup with the hashed URL",
			);
			continue;
		}
		lookups.push({
			location: toLocation(lookup).text,
			filePath: sourceFile.fileName,
			start: lookup.getStart(sourceFile),
			end: lookup.getEnd(),
			key,
		});
	}
	return {
		lookups,
		issues: issues
			.toSorted((first, second) => first.position - second.position)
			.map((entry) => entry.issue),
	};
}

function readLookupKey(
	lookup: ElementAccessExpression | PropertyAccessExpression,
): string | undefined {
	if (isPropertyAccessExpression(lookup)) {
		return isIdentifier(lookup.name) ? lookup.name.text : undefined;
	}
	const argument = unwrapExpression(lookup.argumentExpression);
	return isStringLiteral(argument) ||
		isNoSubstitutionTemplateLiteral(argument)
		? argument.text
		: undefined;
}

function resolveUseSymbols(input: {
	readonly checker: Checker;
	readonly uses: ReadonlyArray<StaticPublicAssetsUse>;
}): ReadonlyArray<TypeSymbol | undefined> {
	const { checker, uses } = input;
	const named = uses.filter((node) => {
		return (
			!isElementAccessExpression(node) &&
			!testObjectBindingElement(node) &&
			!testShorthandPropertyName(node)
		);
	});
	const elementAccesses = uses.filter(isElementAccessExpression);
	const bindingElements = uses.filter(testObjectBindingElement);
	const namedSymbols =
		named.length === 0 ? [] : checker.getSymbolAtLocation(named);
	const elementSymbols = getElementAccessSymbols({
		checker,
		nodes: elementAccesses,
	});
	const bindingSymbols = getObjectBindingElementSymbols({
		checker,
		nodes: bindingElements,
	});
	const shorthandSymbols = uses.map((node) => {
		if (testShorthandPropertyName(node)) {
			return checker.getShorthandAssignmentValueSymbol(node.parent);
		}
		return undefined;
	});
	let namedIndex = 0;
	let elementIndex = 0;
	let bindingIndex = 0;
	return uses.map((node, index) => {
		if (isElementAccessExpression(node)) {
			return elementSymbols[elementIndex++];
		}
		if (testObjectBindingElement(node)) {
			return bindingSymbols[bindingIndex++];
		}
		if (testShorthandPropertyName(node)) {
			return shorthandSymbols[index];
		}
		return namedSymbols[namedIndex++];
	});
}

function testShorthandPropertyName(
	node: Node,
): node is Identifier & { readonly parent: ShorthandPropertyAssignment } {
	return (
		isIdentifier(node) &&
		isShorthandPropertyAssignment(node.parent) &&
		node.parent.name === node
	);
}

function readBindingElementKey(node: BindingElement): string | undefined {
	if (node.dotDotDotToken !== undefined) {
		return undefined;
	}
	const property = node.propertyName;
	if (property === undefined) {
		return node.name !== undefined && isIdentifier(node.name)
			? node.name.text
			: undefined;
	}
	if (
		isIdentifier(property) ||
		isStringLiteral(property) ||
		isNumericLiteral(property)
	) {
		return property.text;
	}
	if (isComputedPropertyName(property)) {
		const expression = unwrapExpression(property.expression);
		return isStringLiteral(expression) ||
			isNoSubstitutionTemplateLiteral(expression) ||
			isNumericLiteral(expression)
			? expression.text
			: undefined;
	}
	return undefined;
}

function getObjectBindingElementSymbols(input: {
	readonly checker: Checker;
	readonly nodes: ReadonlyArray<ObjectBindingElement>;
}): ReadonlyArray<TypeSymbol | undefined> {
	const { checker, nodes } = input;
	if (nodes.length === 0) {
		return [];
	}
	const keys = nodes.map(readBindingElementKey);
	const types = checker.getTypeAtLocation(nodes.map((node) => node.parent));
	return nodes.map((_node, index) => {
		const patternType = types[index];
		const key = keys[index];
		return patternType !== undefined && key !== undefined
			? checker.getPropertyOfType(patternType, key)
			: undefined;
	});
}

function testTransparentExpression(node: Node) {
	return (
		isParenthesizedExpression(node) ||
		isAsExpression(node) ||
		isTypeAssertion(node) ||
		isSatisfiesExpression(node) ||
		isNonNullExpression(node)
	);
}

function unwrapExpression(node: Node): Node {
	while (testTransparentExpression(node)) {
		node = node.expression;
	}
	return node;
}

function getElementAccessSymbols(input: {
	readonly checker: Checker;
	readonly nodes: ReadonlyArray<ElementAccessExpression>;
}): ReadonlyArray<TypeSymbol | undefined> {
	const { checker, nodes } = input;
	if (nodes.length === 0) {
		return [];
	}
	const types = checker.getTypeAtLocation(
		nodes.flatMap((node) => [node.expression, node.argumentExpression]),
	);
	return nodes.map((_node, index) => {
		const objectType = types[index * 2];
		const keyType = types[index * 2 + 1];
		return objectType !== undefined && keyType?.isStringLiteralType()
			? checker.getPropertyOfType(objectType, keyType.value)
			: undefined;
	});
}

function runWorker(): void {
	const inputResult = callWithResult(() => readFileSync(0, "utf8"));
	if (inputResult.kind === "error") {
		const response: TsWorkerResponse = {
			kind: "ts-project-issue",
			msg: `Vorma could not read the TypeScript worker request: ${describeError(inputResult.error)}`,
		};
		writeFileSync(1, JSON.stringify(response));
		return;
	}
	const parsed = callWithResult(
		() => JSON.parse(inputResult.value) as TsWorkerRequest,
	);
	if (parsed.kind === "error") {
		const response: TsWorkerResponse = {
			kind: "ts-project-issue",
			msg: `Vorma could not parse the TypeScript worker request: ${describeError(parsed.error)}`,
		};
		writeFileSync(1, JSON.stringify(response));
		return;
	}
	const response = executeRequest(parsed.value);
	writeFileSync(1, JSON.stringify(response));
}

runWorker();
